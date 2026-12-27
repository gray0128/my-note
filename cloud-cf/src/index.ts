import { DurableObject } from "cloudflare:workers";
import { buildRecoverMessage, cmpSemver, extractBearerToken, hexToBytes, LEGACY_PAIR_ID_RE, PAIR_ID_RE, parseSemver, r2ClipBlobKey, r2HistoryKeysKey, r2LatestKeysKey, r2OpsKey, r2SnapshotKey, routeBearerToken, routePairId, verifyEd25519RecoverSignature, verifyInviteCode, verifySpaceIdMac } from "./space";
import { b64ToBytes, bytesEqual, bytesToB64, computeKeysDigest, encodeMna1, encodeMnks, hexEncode, KeyMaterialEntry, KeyRecordWire, randomDeviceId, randomPairId, sha256Hex, ShredMarkState, ShredMarkWire, timingSafeEqualStr, toU8 } from "./wire";

export interface Env {
  SYNC_DO: DurableObjectNamespace<SyncJournalDO>; ARCHIVE_BUCKET: R2Bucket; BOOTSTRAP_TOKEN: string; SPACE_MASTER_SECRET?: string;
  ALLOW_LEGACY_PRIMARY?: string; ASSETS?: Fetcher; DAILY_ARCHIVE_INTERVAL_MS?: string; PAIRING_TTL_MS?: string; T_GRACE_MIN_MS?: string;
  SHRED_BATCH_LIMIT_24H?: string; ALLOW_TEST_HOOKS?: string; CLIP_MAX_ITEMS?: string; CLIP_TTL_MS?: string; CLIP_QUOTA_BYTES?: string;
  MIN_CLIENT_VERSION?: string; LATEST_CLIENT_VERSION?: string;
}
type Scope = "read" | "read+clip" | "clip-write" | "read-write";
type ClipKind = "text" | "image";
type ClipClearScope = "cloud" | "all";
interface ClipQuotaOut { used_bytes: number; limit_bytes: number; item_count: number; item_limit: number; }
interface WsMeta { deviceId: string; scope: Scope; }
interface KeyRecIn { key_id: string; wrap_gen: number; key_record_b64: string; }
interface ShredMarkIn { mark_id: string; key_id: string; grace_ms: number; requested_by?: string; }
interface ShredResultOut { key_id: string; state: ShredMarkState; not_before_ms: number | null; }
export interface DoInspectSnapshot { initialized: boolean; spaceId: string; epoch: string; dbSize: number; userTables: number; alarmAtMs: number | null; challengeMapSize: number; headSeq: number; lastArchiveSeq: number; currentKeysDigest: string; lastArchivedKeysDigest: string; }
class RelayError extends Error { constructor(public status: number, public code: string, message: string, public retryable = false, public details?: Record<string, unknown>) { super(message); } }
const jsonRes = (body: unknown, status = 200, extra?: Record<string, string>): Response => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store", ...extra } });
const errRes = (status: number, code: string, message: string, retryable = false, details?: Record<string, unknown>, extra?: Record<string, string>): Response => jsonRes({ ok: false, error: { code, message, retryable, ...(details ? { details } : {}) } }, status, extra);
const cancelBody = async (req: Request): Promise<void> => { if (req.body && !req.bodyUsed) { try { await req.body.cancel(); } catch { /* ignore */ } } };
const LEGACY_HEADERLESS_MAX = parseSemver("0.6.0")!;
const VALID_SCOPES = new Set<string>(["read", "read+clip", "clip-write", "read-write"]);
const isScope = (v: unknown): v is Scope => typeof v === "string" && VALID_SCOPES.has(v);
const isClipKind = (v: unknown): v is ClipKind => v === "text" || v === "image";
const isClearScope = (v: unknown): v is ClipClearScope => v === "cloud" || v === "all";
const MAX_PUSH_OPS = 500, MAX_PUSH_BYTES = 4 * 1024 * 1024, MAX_ARCHIVE_BYTES = 8 * 1024 * 1024, MAX_SNAP_BYTES = 16 * 1024 * 1024;
const CLIP_MAX_ITEMS_DEFAULT = 1000, CLIP_LIST_PAGE_MAX = 100, CLIP_QUOTA_BYTES_DEFAULT = 5 * 1024 * 1024 * 1024;
const CLIP_MAX_META_BYTES = 96 * 1024, CLIP_MAX_BLOB_META_BYTES = 32 * 1024, CLIP_MAX_BLOB_BYTES = 11_010_048, CLIP_MAX_EPHEMERAL_BYTES = 256 * 1024, MAX_CLIP_JSON_BYTES = 512 * 1024;
const HEX64 = /^[0-9a-f]{64}$/i, DEV_ID_RE = /^dev_[a-z0-9_]{4,44}$/, SNAP_ID_RE = /^[0-9A-Za-z_-]{1,64}$/, ULID_RE = /^[0-9A-HJKMNP-TV-Z]{26}$/, INT_RE = /^\d+$/;
const DAY_MS = 86_400_000, WEEK_MS = 7 * DAY_MS, CLIP_TTL_MS_DEFAULT = 30 * DAY_MS, CHALLENGE_MAX = 3, CHALLENGE_TTL_MS = 300_000;
const posInt = (raw: string | undefined, def: number): number => { const n = Number(raw); return Number.isSafeInteger(n) && n > 0 ? n : def; };
const checkDevName = (v: unknown): string => { const s = typeof v === "string" ? v.trim() : "", n = [...s].length; if (n < 1 || n > 64) throw new RelayError(400, "INVALID_ARGUMENT", "device_name must be 1..=64 characters"); return s; };
const buildPwaCsp = (u: URL): string => `default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data: blob:; font-src 'self'; manifest-src 'self'; worker-src 'self'; connect-src 'self' ${u.protocol === "http:" ? "ws:" : "wss:"}//${u.host}; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`;

let edgeDoDispatches = 0;
export const getEdgeDoDispatchCount = (): number => edgeDoDispatches;
export const resetEdgeDoDispatchCount = (): void => { edgeDoDispatches = 0; };

export class SyncJournalDO extends DurableObject<Env> {
  private sql: SqlStorage;
  private initialized = false;
  private spaceId = "";
  private epoch = "";
  private clockOffsetMs = 0;
  private failNextClipBlobRegister = false;
  private clipMaxItemsOverride: number | null = null;
  private clipTtlMsOverride: number | null = null;
  private clipQuotaBytesOverride: number | null = null;
  private challenges = new Map<string, { challengeId: string; nonceHex: string; expiresAtMs: number }>();
  private challengeHourWindow: number[] = [];
  private challengeHourlyLimit = 5;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
    this.ctx.blockConcurrencyWhile(() => this.bootProbe());
  }

  private async bootProbe(): Promise<void> {
    if (!this.sql.exec(`SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'journal_meta' LIMIT 1`).toArray().length) return;
    const spaceInit = this.metaGet("space_initialized"), legacyEpoch = this.metaGet("journal_epoch");
    if (spaceInit !== "1" && !legacyEpoch) return;
    const kmSql = String(this.sql.exec(`SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'key_material'`).toArray()[0]?.sql ?? "");
    if (spaceInit === "1" && legacyEpoch && kmSql.includes("'share_config'")) { this.initialized = true; this.spaceId = this.metaGet("space_id") || "primary"; this.epoch = legacyEpoch; }
    else this.initSchema(this.metaGet("space_id") || "primary");
    await this.rescheduleAlarm(this.nowMs());
  }

  private assertTestHook(): void { if (this.env.ALLOW_TEST_HOOKS !== "1") throw new Error("test hooks disabled"); }
  private archiveIntervalMs(): number { return posInt(this.env.DAILY_ARCHIVE_INTERVAL_MS, DAY_MS); }
  private tGraceMinMs(): number { return posInt(this.env.T_GRACE_MIN_MS, DAY_MS); }
  private shredBatchLimit24h(): number { return posInt(this.env.SHRED_BATCH_LIMIT_24H, 20); }
  private pairingTtlMs(): number { return posInt(this.env.PAIRING_TTL_MS, 600_000); }
  private metaGet(key: string): string | null { const r = this.sql.exec(`SELECT value FROM journal_meta WHERE key = ?`, key).toArray()[0]; return r ? String(r.value) : null; }
  private metaSet(key: string, val: string): void { this.sql.exec(`INSERT OR REPLACE INTO journal_meta (key, value) VALUES (?, ?)`, key, val); }
  private metaPosInt(key: string): number | null { const v = this.metaGet(key); return v && INT_RE.test(v) && Number.isSafeInteger(Number(v)) && Number(v) > 0 ? Number(v) : null; }
  private maxDevices(): number | null { return this.metaPosInt("max_devices"); }
  private opsQuotaBytes(): number | null { return this.metaPosInt("ops_quota_bytes"); }
  private opsBytesUsed(): number { return Number(this.sql.exec(`SELECT COALESCE(SUM(LENGTH(envelope)), 0) AS b FROM ops`).toArray()[0]?.b ?? 0); }
  private clipMaxItems(): number { return this.clipMaxItemsOverride ?? this.metaPosInt("clip_max_items") ?? posInt(this.env.CLIP_MAX_ITEMS, CLIP_MAX_ITEMS_DEFAULT); }
  private clipTtlMs(): number { return this.clipTtlMsOverride ?? this.metaPosInt("clip_ttl_ms") ?? posInt(this.env.CLIP_TTL_MS, CLIP_TTL_MS_DEFAULT); }
  private clipQuotaBytes(): number { return this.clipQuotaBytesOverride ?? this.metaPosInt("clip_quota_bytes") ?? posInt(this.env.CLIP_QUOTA_BYTES, CLIP_QUOTA_BYTES_DEFAULT); }
  private nowMs(): number { return Date.now() + this.clockOffsetMs; }
  private headSeq(): number { return Number(this.sql.exec(`SELECT COALESCE(MAX(seq), 0) AS h FROM ops`).toArray()[0]?.h ?? 0); }
  private isArchiveClean(): boolean { return this.headSeq() === Number(this.metaGet("last_archive_seq") ?? 0) && this.loadKeyState().digest === (this.metaGet("last_archived_keys_digest") ?? ""); }
  private ensureNextArchiveWindow(now: number, wasClean: boolean): void {
    const cur = Number(this.metaGet("next_archive_at_ms") ?? 0);
    if (!cur || (wasClean && cur <= now)) this.metaSet("next_archive_at_ms", String(now + this.archiveIntervalMs()));
  }
  private clipQuota(now: number): ClipQuotaOut {
    const r = this.sql.exec(`SELECT COUNT(*) AS cnt, COALESCE(SUM(CASE WHEN r2_key IS NOT NULL THEN COALESCE(blob_bytes, 0) ELSE 0 END), 0) AS bytes FROM clip_items WHERE expires_at_ms > ?`, now).toArray()[0];
    return { used_bytes: Number(r?.bytes ?? 0), limit_bytes: this.clipQuotaBytes(), item_count: Number(r?.cnt ?? 0), item_limit: this.clipMaxItems() };
  }
  private spaceQuota(now: number, activeDevices?: number) {
    const cq = this.clipQuota(now), active = activeDevices ?? Number(this.sql.exec(`SELECT COUNT(*) AS c FROM devices WHERE revoked_at_ms IS NULL`).toArray()[0]?.c ?? 0);
    return { active_devices: active, max_devices: this.maxDevices(), ops_bytes_used: this.opsBytesUsed(), ops_bytes_limit: this.opsQuotaBytes(), clip_bytes_used: cq.used_bytes, clip_bytes_limit: cq.limit_bytes };
  }
  private resolvePairId(raw: unknown): string {
    if (raw === undefined) return this.spaceId === "primary" ? randomPairId() : `pr_${this.spaceId}_${randomPairId()}`;
    if (typeof raw !== "string") throw new RelayError(400, "INVALID_ARGUMENT", "invalid pair_id");
    const ok = this.spaceId === "primary" ? LEGACY_PAIR_ID_RE.test(raw) : PAIR_ID_RE.test(raw) && raw.startsWith(`pr_${this.spaceId}_`);
    if (!ok) throw new RelayError(400, "INVALID_ARGUMENT", `pair_id does not match space ${this.spaceId}`);
    return raw;
  }
  private checkDeviceQuota(excludeId?: string): void {
    const maxDev = this.maxDevices();
    if (maxDev === null) return;
    const used = Number((excludeId ? this.sql.exec(`SELECT COUNT(*) AS c FROM devices WHERE revoked_at_ms IS NULL AND device_id != ?`, excludeId) : this.sql.exec(`SELECT COUNT(*) AS c FROM devices WHERE revoked_at_ms IS NULL`)).toArray()[0]?.c ?? 0);
    if (used >= maxDev) throw new RelayError(507, "SPACE_QUOTA_EXCEEDED", `max_devices (${maxDev}) reached`, false, { resource: "devices", used, limit: maxDev });
  }
  private activateAdminDevice(deviceId: string, name: string, tokenHex: string, revokeExisting: boolean, checkQuota: boolean, now: number): string[] {
    const revoked: string[] = [];
    if (revokeExisting) {
      for (const d of this.sql.exec(`SELECT device_id FROM devices WHERE revoked_at_ms IS NULL AND device_id != ?`, deviceId).toArray()) revoked.push(String(d.device_id));
      this.sql.exec(`UPDATE devices SET revoked_at_ms = ? WHERE revoked_at_ms IS NULL AND device_id != ?`, now, deviceId);
      this.sql.exec(`DELETE FROM pairing_tickets`);
    } else {
      if (checkQuota) this.checkDeviceQuota(deviceId);
      this.sql.exec(`DELETE FROM pairing_tickets WHERE device_id = ?`, deviceId);
    }
    this.sql.exec(`INSERT INTO devices (device_id, device_name, token_sha256_hex, scope, last_pulled_seq, last_seen_at_ms, created_at_ms, claimed_at_ms, revoked_at_ms) VALUES (?, ?, ?, 'read-write', 0, ?, ?, ?, NULL) ON CONFLICT(device_id) DO UPDATE SET device_name=excluded.device_name, token_sha256_hex=excluded.token_sha256_hex, scope='read-write', last_seen_at_ms=excluded.last_seen_at_ms, claimed_at_ms=excluded.claimed_at_ms, revoked_at_ms=NULL`, deviceId, name, tokenHex.toLowerCase(), now, now, now);
    return revoked;
  }

  setClockOffsetMs(offsetMs: number): number { this.assertTestHook(); this.clockOffsetMs = offsetMs; return this.nowMs(); }
  setFailNextClipBlobRegister(fail: boolean): void { this.assertTestHook(); this.failNextClipBlobRegister = fail; }
  setChallengeHourlyLimitForTest(limit: number): void { this.assertTestHook(); this.challengeHourlyLimit = limit; }
  setClipLimitsForTest(opts: { maxItems?: number | null; ttlMs?: number | null; quotaBytes?: number | null }): void {
    this.assertTestHook();
    if (opts.maxItems !== undefined) this.clipMaxItemsOverride = opts.maxItems;
    if (opts.ttlMs !== undefined) this.clipTtlMsOverride = opts.ttlMs;
    if (opts.quotaBytes !== undefined) this.clipQuotaBytesOverride = opts.quotaBytes;
  }
  runInitSchemaForTest(): void { this.assertTestHook(); this.initSchema("primary"); }
  async simulateColdRestartForTest(): Promise<DoInspectSnapshot> { this.assertTestHook(); this.initialized = false; this.spaceId = ""; this.epoch = ""; await this.bootProbe(); return this.inspectDoStateForTest(); }
  async simulateWakeupReschedule(): Promise<number | null> { this.assertTestHook(); await this.rescheduleAlarm(this.nowMs()); return this.ctx.storage.getAlarm(); }
  simulatePitrRollback(keepSeq: number, newEpoch?: string): string {
    this.assertTestHook(); if (!this.initialized) this.initSchema("primary");
    this.ctx.storage.transactionSync(() => { this.sql.exec(`DELETE FROM ops WHERE seq > ?`, keepSeq); this.epoch = newEpoch ?? crypto.randomUUID(); this.metaSet("journal_epoch", this.epoch); this.metaSet("last_archive_seq", "0"); });
    return this.epoch;
  }
  async inspectDoStateForTest(): Promise<DoInspectSnapshot> {
    this.assertTestHook();
    const userTables = Number(this.sql.exec(`SELECT COUNT(*) AS c FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_cf_%'`).toArray()[0]?.c ?? 0);
    return { initialized: this.initialized, spaceId: this.spaceId, epoch: this.epoch, dbSize: this.sql.databaseSize, userTables, alarmAtMs: await this.ctx.storage.getAlarm(), challengeMapSize: this.challenges.size, headSeq: this.initialized ? this.headSeq() : 0, lastArchiveSeq: this.initialized ? Number(this.metaGet("last_archive_seq") ?? 0) : 0, currentKeysDigest: this.initialized ? this.loadKeyState().digest : "", lastArchivedKeysDigest: this.initialized ? (this.metaGet("last_archived_keys_digest") ?? "") : "" };
  }

  private createTables(): void {
    this.sql.exec(`CREATE TABLE IF NOT EXISTS journal_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS devices (device_id TEXT PRIMARY KEY, device_name TEXT NOT NULL, token_sha256_hex TEXT NOT NULL UNIQUE, scope TEXT NOT NULL CHECK (scope IN ('read', 'read+clip', 'clip-write', 'read-write')), last_pulled_seq INTEGER NOT NULL DEFAULT 0, last_seen_at_ms INTEGER NOT NULL, created_at_ms INTEGER NOT NULL, claimed_at_ms INTEGER, revoked_at_ms INTEGER);
      CREATE TABLE IF NOT EXISTS pairing_tickets (pair_id TEXT PRIMARY KEY, kind TEXT NOT NULL DEFAULT 'pair' CHECK (kind IN ('pair', 'refresh')), device_id TEXT NOT NULL REFERENCES devices(device_id), scope TEXT NOT NULL CHECK (scope IN ('read', 'read+clip', 'clip-write', 'read-write')), ciphertext BLOB NOT NULL, created_by TEXT NOT NULL, expires_at_ms INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS ops (seq INTEGER PRIMARY KEY, op_id TEXT NOT NULL UNIQUE, device_id TEXT NOT NULL, created_at INTEGER NOT NULL, key_id TEXT, envelope BLOB NOT NULL);
      CREATE INDEX IF NOT EXISTS idx_ops_key ON ops (key_id, seq) WHERE key_id IS NOT NULL;
      CREATE TABLE IF NOT EXISTS block_keys (key_id TEXT PRIMARY KEY, wrap_gen INTEGER NOT NULL, key_record BLOB, created_by_device TEXT NOT NULL, created_at_ms INTEGER NOT NULL, shredded_at_ms INTEGER);
      CREATE TABLE IF NOT EXISTS shred_marks (mark_id TEXT PRIMARY KEY, key_id TEXT NOT NULL REFERENCES block_keys(key_id), seen_seq INTEGER NOT NULL, requested_by TEXT NOT NULL, requested_at_ms INTEGER NOT NULL, grace_ms INTEGER NOT NULL, not_before_ms INTEGER, state TEXT NOT NULL CHECK (state IN ('pending_confirm', 'scheduled', 'cancelled', 'executed')), confirmed_at_ms INTEGER, cancelled_by TEXT, executed_at_ms INTEGER);
      CREATE INDEX IF NOT EXISTS idx_shred_marks_due ON shred_marks (not_before_ms) WHERE state = 'scheduled';
      CREATE INDEX IF NOT EXISTS idx_shred_marks_key ON shred_marks (key_id);
      CREATE TABLE IF NOT EXISTS key_material (kind TEXT PRIMARY KEY CHECK (kind IN ('keyring', 'vault_header', 'clip_key', 'share_config')), gen INTEGER NOT NULL, blob BLOB NOT NULL, updated_at_ms INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS phone_snapshots (snapshot_id TEXT PRIMARY KEY, journal_epoch TEXT NOT NULL, covers_seq INTEGER NOT NULL, r2_key TEXT NOT NULL, created_by TEXT NOT NULL, created_at_ms INTEGER NOT NULL, UNIQUE (journal_epoch, covers_seq));
      CREATE TABLE IF NOT EXISTS clip_items (clip_id TEXT PRIMARY KEY, clip_kid TEXT NOT NULL, device_id TEXT NOT NULL, kind TEXT NOT NULL CHECK (kind IN ('text', 'image')), created_at_ms INTEGER NOT NULL, expires_at_ms INTEGER NOT NULL, meta_envelope BLOB NOT NULL, r2_key TEXT, blob_bytes INTEGER);
      CREATE INDEX IF NOT EXISTS idx_clip_items_expires ON clip_items (expires_at_ms);`);
  }

  private initSchema(targetSpaceId: string): void {
    this.createTables();
    const tableSql = (name: string): string => String(this.sql.exec(`SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?`, name).toArray()[0]?.sql ?? "");
    const needsScopeMig = !tableSql("devices").includes("'read+clip'") || !tableSql("pairing_tickets").includes("'read+clip'");
    const needsKmMig = !tableSql("key_material").includes("'share_config'");
    if (needsScopeMig || needsKmMig) {
      this.ctx.storage.transactionSync(() => {
        if (needsScopeMig) {
          this.sql.exec(`CREATE TABLE devices_m4 (device_id TEXT PRIMARY KEY, device_name TEXT NOT NULL, token_sha256_hex TEXT NOT NULL UNIQUE, scope TEXT NOT NULL CHECK (scope IN ('read', 'read+clip', 'clip-write', 'read-write')), last_pulled_seq INTEGER NOT NULL DEFAULT 0, last_seen_at_ms INTEGER NOT NULL, created_at_ms INTEGER NOT NULL, claimed_at_ms INTEGER, revoked_at_ms INTEGER);
            INSERT INTO devices_m4 SELECT device_id, device_name, token_sha256_hex, scope, last_pulled_seq, last_seen_at_ms, created_at_ms, claimed_at_ms, revoked_at_ms FROM devices;
            CREATE TABLE pairing_tickets_tmp (pair_id TEXT PRIMARY KEY, kind TEXT NOT NULL, device_id TEXT NOT NULL, scope TEXT NOT NULL, ciphertext BLOB NOT NULL, created_by TEXT NOT NULL, expires_at_ms INTEGER NOT NULL);
            INSERT INTO pairing_tickets_tmp SELECT pair_id, kind, device_id, scope, ciphertext, created_by, expires_at_ms FROM pairing_tickets;
            DROP TABLE pairing_tickets; DROP TABLE devices; ALTER TABLE devices_m4 RENAME TO devices;
            CREATE TABLE pairing_tickets (pair_id TEXT PRIMARY KEY, kind TEXT NOT NULL DEFAULT 'pair' CHECK (kind IN ('pair', 'refresh')), device_id TEXT NOT NULL REFERENCES devices(device_id), scope TEXT NOT NULL CHECK (scope IN ('read', 'read+clip', 'clip-write', 'read-write')), ciphertext BLOB NOT NULL, created_by TEXT NOT NULL, expires_at_ms INTEGER NOT NULL);
            INSERT INTO pairing_tickets SELECT pair_id, kind, device_id, scope, ciphertext, created_by, expires_at_ms FROM pairing_tickets_tmp; DROP TABLE pairing_tickets_tmp;`);
        }
        if (needsKmMig) {
          this.sql.exec(`CREATE TABLE key_material_m4 (kind TEXT PRIMARY KEY CHECK (kind IN ('keyring', 'vault_header', 'clip_key', 'share_config')), gen INTEGER NOT NULL, blob BLOB NOT NULL, updated_at_ms INTEGER NOT NULL);
            INSERT INTO key_material_m4 SELECT kind, gen, blob, updated_at_ms FROM key_material; DROP TABLE key_material; ALTER TABLE key_material_m4 RENAME TO key_material;`);
        }
      });
    }
    this.initialized = true;
    this.spaceId = this.metaGet("space_id") || targetSpaceId;
    this.metaSet("space_id", this.spaceId);
    this.metaSet("space_initialized", "1");
    const existing = this.metaGet("journal_epoch");
    if (existing) this.epoch = existing;
    else {
      this.epoch = crypto.randomUUID();
      this.metaSet("journal_epoch", this.epoch);
      this.metaSet("last_archive_seq", "0");
      this.metaSet("m2_migration_exempt_used", "1");
      this.metaSet("last_archived_keys_digest", this.loadKeyState().digest);
    }
    this.sql.exec(`INSERT OR IGNORE INTO journal_meta (key, value) VALUES ('next_archive_at_ms', ?)`, String(this.nowMs() + this.archiveIntervalMs()));
  }

  private loadKeyState() {
    const records: KeyRecordWire[] = this.sql.exec(`SELECT key_id, wrap_gen, key_record, created_at_ms FROM block_keys ORDER BY key_id ASC`).toArray().map((r) => ({ key_id: String(r.key_id), wrap_gen: Number(r.wrap_gen), key_record: r.key_record === null ? null : toU8(r.key_record), created_at_ms: Number(r.created_at_ms) }));
    const marks: ShredMarkWire[] = this.sql.exec(`SELECT mark_id, key_id, seen_seq, requested_by, requested_at_ms, grace_ms, not_before_ms, state, confirmed_at_ms, cancelled_by, executed_at_ms FROM shred_marks ORDER BY mark_id ASC`).toArray().map((m) => ({
      mark_id: String(m.mark_id), key_id: String(m.key_id), seen_seq: Number(m.seen_seq), requested_by: String(m.requested_by), requested_at_ms: Number(m.requested_at_ms), grace_ms: Number(m.grace_ms),
      not_before_ms: m.not_before_ms === null ? null : Number(m.not_before_ms), state: String(m.state) as ShredMarkState, confirmed_at_ms: m.confirmed_at_ms === null ? null : Number(m.confirmed_at_ms), cancelled_by: m.cancelled_by === null ? null : String(m.cancelled_by), executed_at_ms: m.executed_at_ms === null ? null : Number(m.executed_at_ms),
    }));
    let keyring: KeyMaterialEntry | null = null, vaultHeader: KeyMaterialEntry | null = null, clipKey: KeyMaterialEntry | null = null, shareConfig: KeyMaterialEntry | null = null;
    for (const m of this.sql.exec(`SELECT kind, gen, blob FROM key_material`).toArray()) {
      const entry = { gen: Number(m.gen), blob: toU8(m.blob) };
      if (m.kind === "keyring") keyring = entry; else if (m.kind === "vault_header") vaultHeader = entry; else if (m.kind === "clip_key") clipKey = entry; else if (m.kind === "share_config") shareConfig = entry;
    }
    return { records, marks, keyring, vaultHeader, clipKey, shareConfig, digest: computeKeysDigest(records, marks, keyring, vaultHeader) };
  }

  private upsertKeyRecord(rec: KeyRecIn, deviceId: string, now: number): void {
    if (!rec.key_id || !Number.isSafeInteger(rec.wrap_gen) || rec.wrap_gen < 1) throw new RelayError(400, "INVALID_ARGUMENT", "invalid key record");
    const raw = b64ToBytes(rec.key_record_b64), cur = this.sql.exec(`SELECT wrap_gen, key_record FROM block_keys WHERE key_id = ?`, rec.key_id).toArray()[0];
    if (!cur) { this.sql.exec(`INSERT INTO block_keys (key_id, wrap_gen, key_record, created_by_device, created_at_ms) VALUES (?, ?, ?, ?, ?)`, rec.key_id, rec.wrap_gen, raw, deviceId, now); return; }
    if (cur.key_record === null) throw new RelayError(410, "KEY_SHREDDED", `key ${rec.key_id} shredded`, false, { key_id: rec.key_id });
    const curGen = Number(cur.wrap_gen);
    if (rec.wrap_gen > curGen) this.sql.exec(`UPDATE block_keys SET wrap_gen = ?, key_record = ? WHERE key_id = ?`, rec.wrap_gen, raw, rec.key_id);
    else if (rec.wrap_gen === curGen && !bytesEqual(toU8(cur.key_record), raw)) throw new RelayError(409, "INTEGRITY_ERROR", `conflicting key_record at wrap_gen=${curGen}`, false, { key_id: rec.key_id });
  }

  private upsertKeyMaterial(kind: "keyring" | "vault_header" | "clip_key" | "share_config", gen: number, blobB64: string, now: number): number {
    if (!Number.isSafeInteger(gen) || gen < 0) throw new RelayError(400, "INVALID_ARGUMENT", `invalid ${kind} gen`);
    const raw = b64ToBytes(blobB64), cur = this.sql.exec(`SELECT gen, blob FROM key_material WHERE kind = ?`, kind).toArray()[0];
    if (!cur) { this.sql.exec(`INSERT INTO key_material (kind, gen, blob, updated_at_ms) VALUES (?, ?, ?, ?)`, kind, gen, raw, now); return gen; }
    const curGen = Number(cur.gen);
    if (gen < curGen) throw new RelayError(409, "CAS_MISMATCH", `${kind} gen ${gen} < ${curGen}`, true, { kind, current_gen: curGen });
    if (gen === curGen) {
      if (!bytesEqual(toU8(cur.blob), raw)) throw new RelayError(409, "INTEGRITY_ERROR", `conflicting ${kind} at gen=${curGen}`, false, { kind, gen });
      return curGen;
    }
    this.sql.exec(`UPDATE key_material SET gen = ?, blob = ?, updated_at_ms = ? WHERE kind = ?`, gen, raw, now, kind);
    return gen;
  }

  private cancelKeyMarks(keyIds: string[], deviceId: string): string[] {
    const cancelled: string[] = [];
    for (const kid of keyIds) {
      const kr = this.sql.exec(`SELECT key_record FROM block_keys WHERE key_id = ?`, kid).toArray()[0];
      const execMark = this.sql.exec(`SELECT 1 FROM shred_marks WHERE key_id = ? AND state = 'executed' LIMIT 1`, kid).toArray()[0];
      if ((kr && kr.key_record === null) || execMark) throw new RelayError(410, "KEY_SHREDDED", `key ${kid} already shredded`, false, { key_id: kid });
      if (this.sql.exec(`SELECT mark_id FROM shred_marks WHERE key_id = ? AND state IN ('pending_confirm', 'scheduled')`, kid).toArray().length > 0) {
        this.sql.exec(`UPDATE shred_marks SET state = 'cancelled', cancelled_by = ? WHERE key_id = ? AND state IN ('pending_confirm', 'scheduled')`, deviceId, kid);
        cancelled.push(kid);
      }
    }
    return cancelled;
  }

  private applyShredMarks(marks: ShredMarkIn[], seenSeq: number, preBatchHeadSeq: number, expedite: boolean, migrationExempt: boolean, deviceId: string, now: number, rejectExecuted: boolean): ShredResultOut[] {
    if (!Number.isSafeInteger(seenSeq) || seenSeq < 0) throw new RelayError(400, "INVALID_ARGUMENT", "seen_seq must be a non-negative safe integer");
    const minGrace = this.tGraceMinMs(), limit24h = this.shredBatchLimit24h();
    const allowExempt = migrationExempt && !expedite && this.metaGet("m2_migration_exempt_used") !== "1";
    const rolling = new Set(this.sql.exec(`SELECT DISTINCT key_id FROM shred_marks WHERE requested_at_ms > ? AND state IN ('scheduled', 'executed')`, now - DAY_MS).toArray().map((r) => String(r.key_id)));
    const results: ShredResultOut[] = [];
    for (const m of marks) {
      if (typeof m.mark_id !== "string" || !m.mark_id || typeof m.key_id !== "string" || !m.key_id || !Number.isSafeInteger(m.grace_ms) || m.grace_ms < 0 || now + m.grace_ms > Number.MAX_SAFE_INTEGER) throw new RelayError(400, "INVALID_ARGUMENT", "invalid shred mark payload");
      if (m.grace_ms < minGrace || (allowExempt && m.grace_ms < WEEK_MS)) throw new RelayError(422, "GRACE_TOO_SHORT", `grace_ms ${m.grace_ms} < ${allowExempt ? WEEK_MS : minGrace}`, false, { key_id: m.key_id, min_grace_ms: allowExempt ? WEEK_MS : minGrace });
      const kr = this.sql.exec(`SELECT key_record FROM block_keys WHERE key_id = ?`, m.key_id).toArray()[0];
      if (!kr) throw new RelayError(409, "KEY_UNKNOWN", `unknown key_id ${m.key_id}`, false, { key_id: m.key_id });
      if (kr.key_record === null) {
        if (rejectExecuted) throw new RelayError(410, "KEY_SHREDDED", `key ${m.key_id} already shredded`, false, { key_id: m.key_id });
        results.push({ key_id: m.key_id, state: "executed", not_before_ms: null }); continue;
      }
      if (!expedite) {
        const dup = this.sql.exec(`SELECT key_id, state, not_before_ms FROM shred_marks WHERE mark_id = ?`, m.mark_id).toArray()[0];
        if (dup) {
          if (String(dup.key_id) !== m.key_id) throw new RelayError(409, "INTEGRITY_ERROR", `mark_id ${m.mark_id} belongs to another key`, false, { key_id: m.key_id });
          results.push({ key_id: m.key_id, state: String(dup.state) as ShredMarkState, not_before_ms: dup.not_before_ms === null ? null : Number(dup.not_before_ms) }); continue;
        }
      }
      if (this.sql.exec(`SELECT 1 FROM ops WHERE key_id = ? AND seq > ? AND seq <= ? LIMIT 1`, m.key_id, seenSeq, preBatchHeadSeq).toArray()[0]) {
        throw new RelayError(409, "SHRED_STALE", `newer ops exist for key ${m.key_id} after seen_seq=${seenSeq}`, true, { key_id: m.key_id, head_seq: preBatchHeadSeq });
      }
      if (expedite) {
        const cur = this.sql.exec(`SELECT mark_id, state, requested_at_ms, not_before_ms FROM shred_marks WHERE key_id = ? AND state IN ('scheduled', 'pending_confirm') ORDER BY CASE state WHEN 'scheduled' THEN 0 ELSE 1 END, not_before_ms ASC LIMIT 1`, m.key_id).toArray()[0];
        if (cur) {
          if (cur.state === "pending_confirm") throw new RelayError(409, "INVALID_ARGUMENT", `key ${m.key_id} requires confirm before expedite`, false, { key_id: m.key_id });
          const candidate = Math.max(now + Math.max(m.grace_ms, minGrace), Number(cur.requested_at_ms) + minGrace);
          const nextNb = cur.not_before_ms === null ? candidate : Math.min(Number(cur.not_before_ms), candidate);
          this.sql.exec(`UPDATE shred_marks SET not_before_ms = ? WHERE key_id = ? AND state = 'scheduled'`, nextNb, m.key_id);
          results.push({ key_id: m.key_id, state: "scheduled", not_before_ms: nextNb }); continue;
        }
      } else {
        const active = this.sql.exec(`SELECT mark_id, state, not_before_ms FROM shred_marks WHERE key_id = ? AND state IN ('scheduled', 'pending_confirm') LIMIT 1`, m.key_id).toArray()[0];
        if (active) {
          let nb = active.not_before_ms === null ? null : Number(active.not_before_ms);
          if (active.state === "scheduled" && nb !== null && now + m.grace_ms < nb) { nb = now + m.grace_ms; this.sql.exec(`UPDATE shred_marks SET not_before_ms = ? WHERE mark_id = ?`, nb, active.mark_id); }
          results.push({ key_id: m.key_id, state: String(active.state) as ShredMarkState, not_before_ms: nb }); continue;
        }
      }
      let state: ShredMarkState = "scheduled", notBefore: number | null = now + m.grace_ms;
      if (!allowExempt && !rolling.has(m.key_id) && rolling.size >= limit24h) { state = "pending_confirm"; notBefore = null; } else if (!allowExempt) rolling.add(m.key_id);
      const reqBy = typeof m.requested_by === "string" && DEV_ID_RE.test(m.requested_by) ? m.requested_by : deviceId;
      this.sql.exec(`INSERT INTO shred_marks (mark_id, key_id, seen_seq, requested_by, requested_at_ms, grace_ms, not_before_ms, state) VALUES (?, ?, ?, ?, ?, ?, ?, ?)`, m.mark_id, m.key_id, seenSeq, reqBy, now, m.grace_ms, notBefore, state);
      results.push({ key_id: m.key_id, state, not_before_ms: notBefore });
    }
    if (allowExempt && marks.length > 0) this.metaSet("m2_migration_exempt_used", "1");
    return results;
  }

  private broadcastWake(excludeDeviceId: string | null, headSeq: number): void {
    const wake = JSON.stringify({ type: "wake", epoch: this.epoch, head_seq: headSeq });
    for (const ws of this.ctx.getWebSockets()) {
      const meta = ws.deserializeAttachment() as WsMeta | null;
      if (!excludeDeviceId || meta?.deviceId !== excludeDeviceId) { try { ws.send(wake); } catch { /* ignore */ } }
    }
  }
  private broadcastClip(excludeDeviceId: string | null, payload: Record<string, unknown>): void {
    const msg = JSON.stringify(payload);
    for (const ws of this.ctx.getWebSockets()) {
      const meta = ws.deserializeAttachment() as WsMeta | null;
      if (meta && meta.scope !== "clip-write" && (!excludeDeviceId || meta.deviceId !== excludeDeviceId)) { try { ws.send(msg); } catch { /* ignore */ } }
    }
  }
  private async deleteR2Keys(keys: string[]): Promise<void> {
    for (let i = 0; i < keys.length; i += 1000) { try { await this.env.ARCHIVE_BUCKET.delete(keys.slice(i, i + 1000)); } catch { /* ignore */ } }
  }
  private pruneClipOverflow(): string[] {
    const evicted: string[] = [];
    for (const r of this.sql.exec(`SELECT clip_id, r2_key FROM clip_items ORDER BY clip_id DESC LIMIT -1 OFFSET ?`, this.clipMaxItems()).toArray()) {
      this.sql.exec(`DELETE FROM clip_items WHERE clip_id = ?`, r.clip_id);
      if (r.r2_key !== null) evicted.push(String(r.r2_key));
    }
    return evicted;
  }
  private disconnectDeviceWs(deviceId: string): void {
    const msg = JSON.stringify({ type: "device_revoked" });
    for (const ws of this.ctx.getWebSockets()) {
      if ((ws.deserializeAttachment() as WsMeta | null)?.deviceId === deviceId) { try { ws.send(msg); ws.close(4401, "device_revoked"); } catch { /* ignore */ } }
    }
  }

  private async authenticate(req: Request, now: number, touchLastSeen = true): Promise<WsMeta> {
    const token = extractBearerToken(req);
    if (!token || (this.spaceId !== "primary" && token.startsWith("mnt_sp_") && !token.startsWith(`mnt_${this.spaceId}_`))) throw new RelayError(401, "AUTH_REQUIRED", "missing or mismatched bearer token");
    const row = this.sql.exec(`SELECT device_id, scope, claimed_at_ms, revoked_at_ms FROM devices WHERE token_sha256_hex = ?`, await sha256Hex(token)).toArray()[0];
    if (!row || row.claimed_at_ms === null) throw new RelayError(401, "AUTH_REQUIRED", "unknown or unclaimed device token");
    if (row.revoked_at_ms !== null) throw new RelayError(401, "DEVICE_REVOKED", "device token revoked");
    if (!isScope(row.scope)) throw new RelayError(500, "INTEGRITY_ERROR", "invalid stored device scope");
    if (touchLastSeen) this.sql.exec(`UPDATE devices SET last_seen_at_ms = ? WHERE device_id = ?`, now, row.device_id);
    return { deviceId: String(row.device_id), scope: row.scope };
  }

  private async rescheduleAlarm(now: number): Promise<void> {
    if (!this.initialized) return;
    const dirtyArch = !this.isArchiveClean();
    const duePair = this.sql.exec(`SELECT MIN(expires_at_ms) AS t FROM pairing_tickets`).toArray()[0]?.t;
    const dueShred = this.sql.exec(`SELECT MIN(not_before_ms) AS t FROM shred_marks WHERE state = 'scheduled' AND not_before_ms IS NOT NULL`).toArray()[0]?.t;
    const dueClip = this.sql.exec(`SELECT MIN(expires_at_ms) AS t FROM clip_items`).toArray()[0]?.t;
    if (!dirtyArch && duePair == null && dueShred == null && dueClip == null) { await this.ctx.storage.deleteAlarm(); return; }
    let nextAt = Number.POSITIVE_INFINITY;
    if (dirtyArch) {
      const meta = this.metaGet("next_archive_at_ms"), archAt = meta && Number(meta) > 0 ? Number(meta) : now + this.archiveIntervalMs();
      if (!meta) this.metaSet("next_archive_at_ms", String(archAt));
      nextAt = Math.min(nextAt, archAt);
    }
    if (duePair != null) nextAt = Math.min(nextAt, Number(duePair));
    if (dueShred != null) nextAt = Math.min(nextAt, Number(dueShred));
    if (dueClip != null) nextAt = Math.min(nextAt, Number(dueClip));
    await this.ctx.storage.setAlarm(Math.max(Date.now() + 1_000, nextAt - this.clockOffsetMs));
  }

  private async handleClipPost(req: Request, auth: WsMeta, now: number): Promise<Response> {
    const raw = await req.text();
    if (raw.length > MAX_CLIP_JSON_BYTES) throw new RelayError(413, "PAYLOAD_TOO_LARGE", "clip request body too large");
    const b = JSON.parse(raw) as { clip_id?: unknown; clip_kid?: unknown; kind?: unknown; ephemeral?: unknown; meta_envelope_b64?: unknown };
    if (typeof b.clip_id !== "string" || !ULID_RE.test(b.clip_id) || typeof b.clip_kid !== "string" || !ULID_RE.test(b.clip_kid) || b.kind !== "text") throw new RelayError(400, "INVALID_ARGUMENT", "invalid clip_id, clip_kid, or kind");
    if (b.ephemeral !== undefined && typeof b.ephemeral !== "boolean") throw new RelayError(400, "INVALID_ARGUMENT", "ephemeral must be boolean");
    const envBytes = b64ToBytes(b.meta_envelope_b64);
    if (envBytes.byteLength === 0) throw new RelayError(400, "INVALID_ARGUMENT", "empty meta_envelope_b64");
    if (b.ephemeral === true) {
      if (envBytes.byteLength > CLIP_MAX_EPHEMERAL_BYTES) throw new RelayError(413, "PAYLOAD_TOO_LARGE", "ephemeral clip exceeds 256 KiB");
      const frame = JSON.stringify({ type: "clip_ephemeral", clip_id: b.clip_id, clip_kid: b.clip_kid, device_id: auth.deviceId, envelope_b64: b.meta_envelope_b64 });
      let deliveredTo = 0;
      for (const ws of this.ctx.getWebSockets()) {
        const meta = ws.deserializeAttachment() as WsMeta | null;
        if (meta?.scope === "read-write" && meta.deviceId !== auth.deviceId) { try { ws.send(frame); deliveredTo++; } catch { /* ignore */ } }
      }
      if (deliveredTo === 0) throw new RelayError(409, "NO_ONLINE_DESKTOP", "no online desktop daemon to receive ephemeral clip", true);
      return jsonRes({ ok: true, clip_id: b.clip_id, delivered_to: deliveredTo });
    }
    if (envBytes.byteLength > CLIP_MAX_META_BYTES) throw new RelayError(413, "PAYLOAD_TOO_LARGE", "clip meta envelope exceeds 96 KiB");
    let createdAtMs = now, expiresAtMs = now + this.clipTtlMs(), inserted = false, evictedR2Keys: string[] = [];
    this.ctx.storage.transactionSync(() => {
      this.sql.exec(`UPDATE devices SET last_seen_at_ms = ? WHERE device_id = ?`, now, auth.deviceId);
      const existing = this.sql.exec(`SELECT created_at_ms, expires_at_ms FROM clip_items WHERE clip_id = ?`, b.clip_id as string).toArray()[0];
      if (existing) { createdAtMs = Number(existing.created_at_ms); expiresAtMs = Number(existing.expires_at_ms); return; }
      this.sql.exec(`INSERT INTO clip_items (clip_id, clip_kid, device_id, kind, created_at_ms, expires_at_ms, meta_envelope, r2_key, blob_bytes) VALUES (?, ?, ?, 'text', ?, ?, ?, NULL, NULL)`, b.clip_id as string, b.clip_kid as string, auth.deviceId, createdAtMs, expiresAtMs, envBytes);
      evictedR2Keys = this.pruneClipOverflow(); inserted = true;
    });
    if (evictedR2Keys.length > 0) await this.deleteR2Keys(evictedR2Keys);
    if (inserted) { await this.rescheduleAlarm(now); this.broadcastClip(auth.deviceId, { type: "clip_wake", clip_id: b.clip_id, kind: "text", created_at_ms: createdAtMs }); }
    return jsonRes({ ok: true, clip_id: b.clip_id, created_at_ms: createdAtMs, expires_at_ms: expiresAtMs, quota: this.clipQuota(now) });
  }

  private async handleClipBlobPut(req: Request, auth: WsMeta, now: number): Promise<Response> {
    const clipId = req.headers.get("x-clip-id")?.trim() ?? "", clipKid = req.headers.get("x-clip-kid")?.trim() ?? "", kind = req.headers.get("x-clip-kind")?.trim() ?? "", metaB64 = req.headers.get("x-clip-meta-b64")?.trim() ?? "", clRaw = req.headers.get("content-length")?.trim() ?? "";
    if (!ULID_RE.test(clipId) || !ULID_RE.test(clipKid) || !isClipKind(kind) || !metaB64) throw new RelayError(400, "INVALID_ARGUMENT", "invalid X-Clip-* headers");
    const metaBytes = b64ToBytes(metaB64);
    if (metaBytes.byteLength === 0 || metaBytes.byteLength > CLIP_MAX_BLOB_META_BYTES) throw new RelayError(400, "INVALID_ARGUMENT", "X-Clip-Meta-B64 must decode to 1..32768 bytes");
    if (!INT_RE.test(clRaw)) throw new RelayError(400, "INVALID_ARGUMENT", "missing or invalid Content-Length");
    const contentLength = Number(clRaw);
    if (!Number.isSafeInteger(contentLength) || contentLength <= 0) throw new RelayError(400, "INVALID_ARGUMENT", "Content-Length must be positive");
    if (contentLength > CLIP_MAX_BLOB_BYTES) throw new RelayError(413, "PAYLOAD_TOO_LARGE", `clip blob exceeds ${CLIP_MAX_BLOB_BYTES} bytes`);
    if (!req.body) throw new RelayError(400, "INVALID_ARGUMENT", "request body required");
    const existing0 = this.sql.exec(`SELECT created_at_ms, expires_at_ms, blob_bytes FROM clip_items WHERE clip_id = ?`, clipId).toArray()[0];
    if (existing0) { await cancelBody(req); return jsonRes({ ok: true, clip_id: clipId, blob_bytes: Number(existing0.blob_bytes ?? contentLength), created_at_ms: Number(existing0.created_at_ms), expires_at_ms: Number(existing0.expires_at_ms), quota: this.clipQuota(now) }); }
    const preQuota = this.clipQuota(now);
    if (preQuota.used_bytes + contentLength > preQuota.limit_bytes) {
      await cancelBody(req);
      throw new RelayError(507, "CLIP_QUOTA_EXCEEDED", `cloud clip storage quota exceeded (${preQuota.used_bytes} + ${contentLength} > ${preQuota.limit_bytes} bytes)`, false, { used_bytes: preQuota.used_bytes, limit_bytes: preQuota.limit_bytes, incoming_bytes: contentLength });
    }
    const r2Key = r2ClipBlobKey(this.spaceId, clipId), fixed = new FixedLengthStream(contentLength);
    const [pipeRes, putRes] = await Promise.allSettled([req.body.pipeTo(fixed.writable), this.env.ARCHIVE_BUCKET.put(r2Key, fixed.readable, { httpMetadata: { contentType: "application/octet-stream" }, customMetadata: { clip_id: clipId, clip_kid: clipKid, device_id: auth.deviceId } })]);
    if (pipeRes.status === "rejected" || putRes.status === "rejected" || !putRes.value) {
      await this.deleteR2Keys([r2Key]);
      throw new RelayError(400, "INVALID_ARGUMENT", `CONTENT_LENGTH_MISMATCH: ${pipeRes.status === "rejected" ? String(pipeRes.reason) : putRes.status === "rejected" ? String(putRes.reason) : "R2 put returned null"}`);
    }
    let createdAtMs = now, expiresAtMs = now + this.clipTtlMs(), blobBytes = contentLength, inserted = false, evictedR2Keys: string[] = [];
    try {
      this.ctx.storage.transactionSync(() => {
        if (this.failNextClipBlobRegister) { this.failNextClipBlobRegister = false; throw new RelayError(503, "SYNC_OFFLINE", "injected DO clip registration failure", true); }
        const existing = this.sql.exec(`SELECT created_at_ms, expires_at_ms, blob_bytes FROM clip_items WHERE clip_id = ?`, clipId).toArray()[0];
        if (existing) { createdAtMs = Number(existing.created_at_ms); expiresAtMs = Number(existing.expires_at_ms); blobBytes = Number(existing.blob_bytes ?? contentLength); return; }
        const txQuota = this.clipQuota(now);
        if (txQuota.used_bytes + contentLength > txQuota.limit_bytes) throw new RelayError(507, "CLIP_QUOTA_EXCEEDED", `cloud clip storage quota exceeded`, false, { used_bytes: txQuota.used_bytes, limit_bytes: txQuota.limit_bytes, incoming_bytes: contentLength });
        this.sql.exec(`INSERT INTO clip_items (clip_id, clip_kid, device_id, kind, created_at_ms, expires_at_ms, meta_envelope, r2_key, blob_bytes) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`, clipId, clipKid, auth.deviceId, kind, createdAtMs, expiresAtMs, metaBytes, r2Key, contentLength);
        evictedR2Keys = this.pruneClipOverflow(); inserted = true;
      });
    } catch (err) { await this.deleteR2Keys([r2Key]); throw err; }
    if (evictedR2Keys.length > 0) await this.deleteR2Keys(evictedR2Keys);
    if (inserted) { await this.rescheduleAlarm(now); this.broadcastClip(auth.deviceId, { type: "clip_wake", clip_id: clipId, kind, created_at_ms: createdAtMs }); }
    return jsonRes({ ok: true, clip_id: clipId, blob_bytes: blobBytes, created_at_ms: createdAtMs, expires_at_ms: expiresAtMs, quota: this.clipQuota(now) });
  }

  async fetch(req: Request): Promise<Response> {
    try { return await this.route(req); } catch (e) {
      await cancelBody(req);
      if (e instanceof RelayError) return errRes(e.status, e.code, e.message, e.retryable, e.details, e.code === "RATE_LIMITED" ? { "retry-after": "3600" } : undefined);
      const badInput = e instanceof SyntaxError || e instanceof TypeError || (e instanceof Error && e.name === "InvalidCharacterError");
      return errRes(badInput ? 400 : 503, badInput ? "INVALID_ARGUMENT" : "SYNC_OFFLINE", e instanceof Error ? e.message : "relay error", !badInput);
    }
  }

  private async route(req: Request): Promise<Response> {
    const url = new URL(req.url), path = url.pathname, now = this.nowMs();

    if (req.method === "POST" && path === "/v1/spaces/create") {
      const b = (await req.json()) as { invite_code?: unknown; device_id?: unknown; device_name?: unknown; token_sha256_hex?: unknown; owner_pk_hex?: unknown };
      const verified = await verifyInviteCode(b.invite_code, this.env.SPACE_MASTER_SECRET, now);
      if (!verified.ok) throw new RelayError(verified.status, verified.code, verified.message);
      if (this.initialized) throw new RelayError(409, "SPACE_ALREADY_INITIALIZED", "space already initialized");
      const name = checkDevName(b.device_name);
      if (typeof b.device_id !== "string" || !DEV_ID_RE.test(b.device_id) || typeof b.token_sha256_hex !== "string" || !HEX64.test(b.token_sha256_hex) || typeof b.owner_pk_hex !== "string" || !HEX64.test(b.owner_pk_hex)) throw new RelayError(400, "INVALID_ARGUMENT", "invalid space create payload");
      const p = verified.payload, devId = b.device_id, tokHex = b.token_sha256_hex, ownerPk = b.owner_pk_hex.toLowerCase();
      this.ctx.storage.transactionSync(() => {
        this.createTables(); this.initialized = true; this.spaceId = p.space_id; this.epoch = crypto.randomUUID();
        for (const [k, v] of [["space_id", p.space_id], ["space_initialized", "1"], ["space_owner_pk", ownerPk], ["journal_epoch", this.epoch], ["last_archive_seq", "0"], ["m2_migration_exempt_used", "1"], ["max_devices", String(p.max_devices)], ["ops_quota_bytes", String(p.ops_quota_bytes)], ["clip_quota_bytes", String(p.clip_quota_bytes)], ["clip_max_items", String(p.clip_max_items)], ["clip_ttl_ms", String(p.clip_ttl_ms)], ["next_archive_at_ms", String(now + this.archiveIntervalMs())]] as const) this.metaSet(k, v);
        this.activateAdminDevice(devId, name, tokHex, false, false, now);
        this.metaSet("last_archived_keys_digest", this.loadKeyState().digest);
      });
      await this.rescheduleAlarm(now);
      return jsonRes({ ok: true, space_id: p.space_id, device_id: devId, scope: "read-write", epoch: this.epoch, space_quota: this.spaceQuota(now, 1) });
    }

    if (req.method === "POST" && path === "/v1/devices/bootstrap") {
      const presented = extractBearerToken(req);
      if (!this.env.BOOTSTRAP_TOKEN || !timingSafeEqualStr(presented, this.env.BOOTSTRAP_TOKEN)) throw new RelayError(401, "AUTH_REQUIRED", "invalid BOOTSTRAP_TOKEN");
      if (this.initialized && this.spaceId !== "primary") throw new RelayError(403, "TOKEN_SCOPE_FORBIDDEN", "bootstrap token only valid on primary space");
      const b = (await req.json()) as { device_name: string; token_sha256_hex: string; revoke_existing?: boolean; device_id?: string };
      if (!b.device_name || !HEX64.test(b.token_sha256_hex ?? "") || (b.device_id !== undefined && !DEV_ID_RE.test(b.device_id))) throw new RelayError(400, "INVALID_ARGUMENT", "invalid bootstrap payload");
      const deviceId = b.device_id ?? randomDeviceId();
      let revoked: string[] = [];
      this.ctx.storage.transactionSync(() => {
        if (!this.initialized) this.initSchema("primary");
        revoked = this.activateAdminDevice(deviceId, b.device_name, b.token_sha256_hex, Boolean(b.revoke_existing), false, now);
      });
      for (const rid of revoked) this.disconnectDeviceWs(rid);
      await this.rescheduleAlarm(now);
      return jsonRes({ ok: true, device_id: deviceId, scope: "read-write", epoch: this.epoch });
    }

    if (!this.initialized) throw new RelayError(path === "/v1/devices/pair-claim" || path.startsWith("/v1/spaces/recover/") ? 404 : 401, path === "/v1/devices/pair-claim" || path.startsWith("/v1/spaces/recover/") ? "NOT_FOUND" : "AUTH_REQUIRED", "space not initialized");

    if (req.method === "POST" && path === "/v1/spaces/recover/challenge") {
      const b = (await req.json()) as { space_id?: unknown };
      if (b.space_id !== this.spaceId) throw new RelayError(401, "AUTH_REQUIRED", "space_id mismatch");
      if (!this.metaGet("space_owner_pk")) throw new RelayError(404, "NOT_FOUND", "space has no owner_pk");
      for (const [cid, ent] of this.challenges) if (ent.expiresAtMs <= now) this.challenges.delete(cid);
      this.challengeHourWindow = this.challengeHourWindow.filter((ts) => now - ts < 3_600_000);
      if (this.challengeHourWindow.length >= this.challengeHourlyLimit) throw new RelayError(429, "RATE_LIMITED", "too many recovery challenges", true);
      this.challengeHourWindow.push(now);
      while (this.challenges.size >= CHALLENGE_MAX) { const oldest = this.challenges.keys().next().value; if (oldest === undefined) break; this.challenges.delete(oldest); }
      const challengeId = `chal_${hexEncode(crypto.getRandomValues(new Uint8Array(12)))}`, nonceHex = hexEncode(crypto.getRandomValues(new Uint8Array(32))), expiresAtMs = now + CHALLENGE_TTL_MS;
      this.challenges.set(challengeId, { challengeId, nonceHex, expiresAtMs });
      return jsonRes({ ok: true, challenge_id: challengeId, challenge_nonce_hex: nonceHex, expires_at_ms: expiresAtMs });
    }

    if (req.method === "POST" && path === "/v1/spaces/recover/bootstrap") {
      const b = (await req.json()) as { space_id?: unknown; challenge_id?: unknown; device_id?: unknown; device_name?: unknown; token_sha256_hex?: unknown; revoke_existing?: unknown; signature_b64?: unknown };
      if (b.space_id !== this.spaceId) throw new RelayError(401, "AUTH_REQUIRED", "space_id mismatch");
      const challengeId = typeof b.challenge_id === "string" ? b.challenge_id : "", entry = this.challenges.get(challengeId);
      this.challenges.delete(challengeId);
      if (!entry || entry.expiresAtMs <= now) throw new RelayError(401, "AUTH_REQUIRED", "challenge missing, expired, or already used");
      const name = checkDevName(b.device_name);
      if (typeof b.device_id !== "string" || !DEV_ID_RE.test(b.device_id) || typeof b.token_sha256_hex !== "string" || !HEX64.test(b.token_sha256_hex) || typeof b.revoke_existing !== "boolean" || typeof b.signature_b64 !== "string") throw new RelayError(400, "INVALID_ARGUMENT", "invalid recovery bootstrap payload");
      const devId = b.device_id, tokHex = b.token_sha256_hex, revokeEx = b.revoke_existing, ownerPkHex = this.metaGet("space_owner_pk");
      if (!ownerPkHex) throw new RelayError(404, "NOT_FOUND", "space has no owner_pk");
      let sigBytes: Uint8Array;
      try { sigBytes = b64ToBytes(b.signature_b64); } catch { throw new RelayError(401, "AUTH_REQUIRED", "invalid signature encoding"); }
      if (!(await verifyEd25519RecoverSignature(hexToBytes(ownerPkHex), buildRecoverMessage(this.spaceId, entry.challengeId, entry.nonceHex, devId, tokHex.toLowerCase(), revokeEx), sigBytes))) {
        throw new RelayError(401, "AUTH_REQUIRED", "invalid Ed25519 recovery signature");
      }
      const revoked = this.ctx.storage.transactionSync(() => this.activateAdminDevice(devId, name, tokHex, revokeEx, true, now));
      for (const rid of revoked) this.disconnectDeviceWs(rid);
      await this.rescheduleAlarm(now);
      return jsonRes({ ok: true, space_id: this.spaceId, device_id: devId, scope: "read-write", epoch: this.epoch });
    }

    if (req.method === "POST" && path === "/v1/devices/pair-claim") {
      const { pair_id } = (await req.json()) as { pair_id?: string };
      if (!pair_id) throw new RelayError(400, "INVALID_ARGUMENT", "pair_id required");
      let deleted = false;
      const claimed = this.ctx.storage.transactionSync(() => {
        const t = this.sql.exec(`SELECT kind, device_id, scope, ciphertext, expires_at_ms FROM pairing_tickets WHERE pair_id = ?`, pair_id).toArray()[0];
        if (!t) return null;
        deleted = true; this.sql.exec(`DELETE FROM pairing_tickets WHERE pair_id = ?`, pair_id);
        if (Number(t.expires_at_ms) <= now) { if (t.kind === "pair") this.sql.exec(`DELETE FROM devices WHERE device_id = ? AND claimed_at_ms IS NULL`, t.device_id); return null; }
        if (t.kind === "pair") this.sql.exec(`UPDATE devices SET claimed_at_ms = ?, last_seen_at_ms = ? WHERE device_id = ?`, now, now, t.device_id);
        return { kind: t.kind === "pair" ? "add" : "refresh", device_id: String(t.device_id), scope: String(t.scope), ciphertext_b64: bytesToB64(toU8(t.ciphertext)) };
      });
      if (deleted) await this.rescheduleAlarm(now);
      if (!claimed) throw new RelayError(404, "NOT_FOUND", "ticket missing, expired, or already claimed");
      return jsonRes({ ok: true, ...claimed });
    }

    const isClipPost = req.method === "POST" && path === "/v1/clip";
    const auth = await this.authenticate(req, now, !isClipPost);
    if (isClipPost) { if (auth.scope === "read") throw new RelayError(403, "TOKEN_SCOPE_FORBIDDEN", "read-only token cannot write clip items"); return await this.handleClipPost(req, auth, now); }
    if (req.method === "PUT" && path === "/v1/clip/blob") { if (auth.scope === "read") throw new RelayError(403, "TOKEN_SCOPE_FORBIDDEN", "read-only token cannot upload clip blobs"); return await this.handleClipBlobPut(req, auth, now); }
    if (auth.scope === "clip-write") throw new RelayError(403, "TOKEN_SCOPE_FORBIDDEN", "clip-write token may only invoke POST /v1/clip and PUT /v1/clip/blob");

    if (req.method === "GET" && path === "/v1/clip") {
      const sinceId = url.searchParams.get("since_id") ?? "";
      if (sinceId && !ULID_RE.test(sinceId)) throw new RelayError(400, "INVALID_ARGUMENT", "invalid since_id");
      const limit = Math.min(CLIP_LIST_PAGE_MAX, Math.max(1, Number.parseInt(url.searchParams.get("limit") ?? String(CLIP_LIST_PAGE_MAX), 10) || CLIP_LIST_PAGE_MAX));
      const rows = this.sql.exec(`SELECT clip_id, clip_kid, device_id, kind, created_at_ms, expires_at_ms, meta_envelope, r2_key, blob_bytes FROM clip_items WHERE expires_at_ms > ? AND clip_id > ? ORDER BY clip_id ASC LIMIT ?`, now, sinceId, limit + 1).toArray();
      const hasMore = rows.length > limit, page = rows.slice(0, limit), nextSinceId = page.length > 0 ? String(page[page.length - 1].clip_id) : (sinceId || null);
      return jsonRes({ ok: true, items: page.map((r) => ({ clip_id: String(r.clip_id), clip_kid: String(r.clip_kid), device_id: String(r.device_id), kind: String(r.kind), created_at_ms: Number(r.created_at_ms), expires_at_ms: Number(r.expires_at_ms), meta_envelope_b64: bytesToB64(toU8(r.meta_envelope)), has_blob: r.r2_key !== null, blob_bytes: r.blob_bytes === null ? null : Number(r.blob_bytes) })), has_more: hasMore, next_since_id: nextSinceId, quota: this.clipQuota(now) });
    }

    if (req.method === "POST" && path === "/v1/clip/prune") {
      if (auth.scope === "read") throw new RelayError(403, "TOKEN_SCOPE_FORBIDDEN", "read-only token cannot prune clip items");
      const b = (await req.json()) as { before_ms?: unknown; keep_latest?: unknown; kind?: unknown; dry_run?: unknown };
      const beforeMs = b.before_ms === undefined || b.before_ms === null ? null : Number(b.before_ms);
      const keepLatest = b.keep_latest === undefined || b.keep_latest === null ? null : Number(b.keep_latest);
      const kind = b.kind === undefined || b.kind === null ? null : b.kind, dryRun = Boolean(b.dry_run);
      if ((beforeMs !== null && (!Number.isSafeInteger(beforeMs) || beforeMs < 0)) || (keepLatest !== null && (!Number.isSafeInteger(keepLatest) || keepLatest < 0)) || (kind !== null && !isClipKind(kind)) || (beforeMs === null && keepLatest === null && kind === null)) {
        throw new RelayError(400, "INVALID_ARGUMENT", "invalid clip prune filter");
      }
      let matchedCount = 0, freedBytes = 0;
      const r2Keys: string[] = [];
      this.ctx.storage.transactionSync(() => {
        const rows = kind !== null ? this.sql.exec(`SELECT clip_id, created_at_ms, r2_key, blob_bytes FROM clip_items WHERE kind = ? ORDER BY created_at_ms DESC, clip_id DESC`, kind).toArray() : this.sql.exec(`SELECT clip_id, created_at_ms, r2_key, blob_bytes FROM clip_items ORDER BY created_at_ms DESC, clip_id DESC`).toArray();
        const toDelete: string[] = [];
        for (let idx = 0; idx < rows.length; idx++) {
          const r = rows[idx];
          if ((keepLatest !== null && idx < keepLatest) || (beforeMs !== null && Number(r.created_at_ms) >= beforeMs)) continue;
          toDelete.push(String(r.clip_id));
          if (r.r2_key !== null) { r2Keys.push(String(r.r2_key)); freedBytes += Number(r.blob_bytes ?? 0); }
        }
        matchedCount = toDelete.length;
        if (!dryRun) for (const cid of toDelete) this.sql.exec(`DELETE FROM clip_items WHERE clip_id = ?`, cid);
      });
      if (!dryRun && matchedCount > 0) { if (r2Keys.length > 0) await this.deleteR2Keys(r2Keys); await this.rescheduleAlarm(now); this.broadcastClip(auth.deviceId, { type: "clip_cleared", clip_id: null, scope: "cloud", pruned: true }); }
      return jsonRes({ ok: true, dry_run: dryRun, matched_count: matchedCount, deleted_count: dryRun ? 0 : matchedCount, freed_bytes: freedBytes, quota: this.clipQuota(now) });
    }

    const clipBlobMatch = path.match(/^\/v1\/clip\/([^/]+)\/blob$/);
    if (req.method === "GET" && clipBlobMatch) {
      const clipId = decodeURIComponent(clipBlobMatch[1]);
      if (!ULID_RE.test(clipId)) throw new RelayError(400, "INVALID_ARGUMENT", "invalid clip_id");
      const row = this.sql.exec(`SELECT clip_id, clip_kid, device_id, expires_at_ms, r2_key FROM clip_items WHERE clip_id = ?`, clipId).toArray()[0];
      if (!row || Number(row.expires_at_ms) <= now || row.r2_key === null) throw new RelayError(404, "NOT_FOUND", "clip blob not found or expired");
      const obj = await this.env.ARCHIVE_BUCKET.get(String(row.r2_key));
      if (!obj) throw new RelayError(404, "NOT_FOUND", "clip blob missing from R2");
      return new Response(obj.body, { status: 200, headers: { "content-type": "application/octet-stream", "content-length": String(obj.size), "cache-control": "no-store", "x-clip-id": String(row.clip_id), "x-clip-kid": String(row.clip_kid), "x-clip-device-id": String(row.device_id) } });
    }

    const clipDelMatch = path === "/v1/clip" ? ["", ""] : path.match(/^\/v1\/clip\/([^/]+)$/);
    if (req.method === "DELETE" && clipDelMatch) {
      if (auth.scope === "read") throw new RelayError(403, "TOKEN_SCOPE_FORBIDDEN", "read-only token cannot delete clip items");
      const targetId = clipDelMatch[1] ? decodeURIComponent(clipDelMatch[1]) : null;
      if (targetId !== null && !ULID_RE.test(targetId)) throw new RelayError(400, "INVALID_ARGUMENT", "invalid clip_id");
      const rawScope = url.searchParams.get("scope");
      const clearScope: ClipClearScope = targetId !== null ? "all" : (rawScope === null ? "cloud" : (isClearScope(rawScope) ? rawScope : (() => { throw new RelayError(400, "INVALID_ARGUMENT", "scope must be 'cloud' or 'all'"); })()));
      let deletedCount = 0, freedBytes = 0;
      const r2Keys: string[] = [];
      this.ctx.storage.transactionSync(() => {
        const rows = targetId !== null ? this.sql.exec(`SELECT clip_id, r2_key, blob_bytes FROM clip_items WHERE clip_id = ?`, targetId).toArray() : this.sql.exec(`SELECT clip_id, r2_key, blob_bytes FROM clip_items`).toArray();
        deletedCount = rows.length;
        for (const r of rows) if (r.r2_key !== null) { r2Keys.push(String(r.r2_key)); freedBytes += Number(r.blob_bytes ?? 0); }
        if (deletedCount > 0) { if (targetId !== null) this.sql.exec(`DELETE FROM clip_items WHERE clip_id = ?`, targetId); else this.sql.exec(`DELETE FROM clip_items`); }
      });
      if (r2Keys.length > 0) await this.deleteR2Keys(r2Keys);
      await this.rescheduleAlarm(now);
      this.broadcastClip(auth.deviceId, { type: "clip_cleared", clip_id: targetId, scope: clearScope });
      return jsonRes({ ok: true, deleted_count: deletedCount, freed_bytes: freedBytes, ...(targetId === null ? { scope: clearScope } : {}), quota: this.clipQuota(now) });
    }

    if (req.method === "GET" && path === "/v1/sync/ws" && req.headers.get("upgrade")?.toLowerCase() === "websocket") {
      const [client, server] = Object.values(new WebSocketPair());
      this.ctx.acceptWebSocket(server); server.serializeAttachment(auth);
      const headers = new Headers();
      if ((req.headers.get("sec-websocket-protocol") ?? "").split(",").map((s) => s.trim()).includes("mynote-v1")) headers.set("Sec-WebSocket-Protocol", "mynote-v1");
      return new Response(null, { status: 101, webSocket: client, headers });
    }

    if (req.method === "GET" && path === "/v1/sync/pull") {
      const since = Math.max(0, Number.parseInt(url.searchParams.get("since") ?? "0", 10) || 0);
      const limit = Math.min(MAX_PUSH_OPS, Math.max(1, Number.parseInt(url.searchParams.get("limit") ?? "500", 10) || 500));
      const rows = this.sql.exec(`SELECT seq, op_id, key_id, device_id, created_at, envelope FROM ops WHERE seq > ? ORDER BY seq ASC LIMIT ?`, since, limit + 1).toArray();
      const hasMore = rows.length > limit, ops = rows.slice(0, limit).map((r) => ({ seq: Number(r.seq), op_id: String(r.op_id), key_id: r.key_id === null ? null : String(r.key_id), device_id: String(r.device_id), created_at: Number(r.created_at), envelope_b64: bytesToB64(toU8(r.envelope)) }));
      if (ops.length > 0) this.sql.exec(`UPDATE devices SET last_pulled_seq = MAX(last_pulled_seq, ?) WHERE device_id = ?`, ops[ops.length - 1].seq, auth.deviceId);
      return jsonRes({ ok: true, epoch: this.epoch, ops, keys_digest: this.loadKeyState().digest, head_seq: this.headSeq(), has_more: hasMore });
    }

    if (req.method === "GET" && path === "/v1/keys") {
      const { records, marks, keyring, vaultHeader, clipKey, shareConfig, digest } = this.loadKeyState();
      return jsonRes({
        ok: true,
        key_material: { keyring: keyring ? { gen: keyring.gen, blob_b64: bytesToB64(keyring.blob) } : null, vault_header: vaultHeader ? { gen: vaultHeader.gen, blob_b64: bytesToB64(vaultHeader.blob) } : null, clip_key: clipKey ? { gen: clipKey.gen, blob_b64: bytesToB64(clipKey.blob) } : null, ...(auth.scope === "read-write" ? { share_config: shareConfig ? { gen: shareConfig.gen, blob_b64: bytesToB64(shareConfig.blob) } : null } : {}) },
        key_records: records.map((r) => ({ key_id: r.key_id, wrap_gen: r.wrap_gen, key_record_b64: r.key_record ? bytesToB64(r.key_record) : null, created_at_ms: r.created_at_ms })),
        shred_marks: marks, digest,
      });
    }

    if (req.method === "GET" && path === "/v1/snapshots/state") {
      const row = this.sql.exec(`SELECT snapshot_id, journal_epoch, covers_seq, r2_key FROM phone_snapshots WHERE journal_epoch = ? ORDER BY covers_seq DESC LIMIT 1`, this.epoch).toArray()[0];
      if (!row) throw new RelayError(404, "NOT_FOUND", "no mobile state snapshot for current epoch");
      const obj = await this.env.ARCHIVE_BUCKET.get(String(row.r2_key));
      if (!obj) throw new RelayError(404, "NOT_FOUND", "snapshot blob missing from R2");
      return new Response(await obj.arrayBuffer(), { status: 200, headers: { "content-type": "application/octet-stream", "cache-control": "no-store", "x-journal-epoch": String(row.journal_epoch), "x-covers-seq": String(row.covers_seq), "x-snapshot-id": String(row.snapshot_id) } });
    }

    if (auth.scope !== "read-write") throw new RelayError(403, "TOKEN_SCOPE_FORBIDDEN", "token scope cannot invoke note write, key, shred, snapshot, or device routes");

    if (req.method === "POST" && path === "/v1/sync/push") {
      const raw = await req.text();
      if (raw.length > MAX_PUSH_BYTES) throw new RelayError(400, "INVALID_ARGUMENT", "push body exceeds 4 MiB");
      const b = JSON.parse(raw) as { expected_epoch?: string; seen_seq?: number; key_records?: KeyRecIn[]; cancel_key_ids?: string[]; ops?: { op_id: string; key_id: string | null; device_id?: string; envelope_b64: string }[]; shred_marks?: ShredMarkIn[] };
      if (b.expected_epoch !== this.epoch) throw new RelayError(409, "CAS_MISMATCH", "Journal epoch changed; reconcile before pushing", true, { remote_epoch: this.epoch, head_seq: this.headSeq() });
      const ops = b.ops ?? [], marksIn = b.shred_marks ?? [], cancels = b.cancel_key_ids ?? [], keyRecs = b.key_records ?? [];
      if (ops.length > MAX_PUSH_OPS) throw new RelayError(400, "INVALID_ARGUMENT", `batch exceeds ${MAX_PUSH_OPS} ops`);
      const wasClean = this.isArchiveClean(), acked: { op_id: string; seq: number }[] = [];
      let shredResults: ShredResultOut[] = [], cancelledKeys: string[] = [], headSeq = 0;
      this.ctx.storage.transactionSync(() => {
        const preBatchHeadSeq = this.headSeq(), opsLim = this.opsQuotaBytes();
        let opsUsed = opsLim !== null ? this.opsBytesUsed() : 0;
        for (const rec of keyRecs) this.upsertKeyRecord(rec, auth.deviceId, now);
        if (cancels.length > 0) cancelledKeys = this.cancelKeyMarks(cancels, auth.deviceId);
        for (const op of ops) {
          const dup = this.sql.exec(`SELECT seq FROM ops WHERE op_id = ?`, op.op_id).toArray()[0];
          if (dup) { acked.push({ op_id: op.op_id, seq: Number(dup.seq) }); continue; }
          if (op.key_id !== null && op.key_id !== undefined) {
            const k = this.sql.exec(`SELECT key_record FROM block_keys WHERE key_id = ?`, op.key_id).toArray()[0];
            if (!k) throw new RelayError(409, "KEY_UNKNOWN", `unknown key_id ${op.key_id}`, false, { key_id: op.key_id });
            if (k.key_record === null) throw new RelayError(410, "KEY_SHREDDED", `shredded key_id ${op.key_id}`, false, { key_id: op.key_id });
            if (this.sql.exec(`SELECT 1 FROM shred_marks WHERE key_id = ? AND state IN ('pending_confirm', 'scheduled') LIMIT 1`, op.key_id).toArray()[0]) throw new RelayError(409, "KEY_PENDING_SHRED", `key_id ${op.key_id} has pending/scheduled shred mark`, true, { key_id: op.key_id });
          }
          const envBytes = b64ToBytes(op.envelope_b64);
          if (opsLim !== null && opsUsed + envBytes.byteLength > opsLim) throw new RelayError(507, "SPACE_QUOTA_EXCEEDED", `ops storage quota exceeded (${opsUsed} + ${envBytes.byteLength} > ${opsLim})`, false, { resource: "ops_bytes", used: opsUsed, limit: opsLim });
          opsUsed += envBytes.byteLength;
          const row = this.sql.exec(`INSERT INTO ops (op_id, device_id, created_at, key_id, envelope) VALUES (?, ?, ?, ?, ?) RETURNING seq`, op.op_id, op.device_id || auth.deviceId, now, op.key_id ?? null, envBytes).toArray()[0];
          acked.push({ op_id: op.op_id, seq: Number(row.seq) });
        }
        if (marksIn.length > 0) shredResults = this.applyShredMarks(marksIn, b.seen_seq ?? 0, preBatchHeadSeq, false, false, auth.deviceId, now, false);
        headSeq = this.headSeq();
      });
      if (acked.length > 0 || keyRecs.length > 0 || shredResults.length > 0 || cancelledKeys.length > 0) { this.ensureNextArchiveWindow(now, wasClean); await this.rescheduleAlarm(now); }
      if (acked.length > 0 || shredResults.length > 0 || cancelledKeys.length > 0) this.broadcastWake(auth.deviceId, headSeq);
      return jsonRes({ ok: true, epoch: this.epoch, acked, ...(shredResults.length > 0 ? { shred_results: shredResults } : {}), head_seq: headSeq });
    }

    if (req.method === "POST" && path === "/v1/keys") {
      const b = (await req.json()) as { key_records?: KeyRecIn[]; key_material?: { keyring?: { gen: number; blob_b64: string }; vault_header?: { gen: number; blob_b64: string }; clip_key?: { gen: number; blob_b64: string }; share_config?: { gen: number; blob_b64: string } }; clear_clips?: boolean; clear_clips_scope?: unknown };
      const clearClipsScope: ClipClearScope = b.clear_clips_scope === undefined ? "cloud" : (isClearScope(b.clear_clips_scope) ? b.clear_clips_scope : (() => { throw new RelayError(400, "INVALID_ARGUMENT", "clear_clips_scope must be 'cloud' or 'all'"); })());
      const wasClean = this.isArchiveClean(), ackedKeyIds: string[] = [], matGens: { keyring?: number; vault_header?: number; clip_key?: number; share_config?: number } = {}, clearedR2Keys: string[] = [];
      this.ctx.storage.transactionSync(() => {
        for (const rec of b.key_records ?? []) { this.upsertKeyRecord(rec, auth.deviceId, now); ackedKeyIds.push(rec.key_id); }
        if (b.key_material?.keyring) matGens.keyring = this.upsertKeyMaterial("keyring", b.key_material.keyring.gen, b.key_material.keyring.blob_b64, now);
        if (b.key_material?.vault_header) matGens.vault_header = this.upsertKeyMaterial("vault_header", b.key_material.vault_header.gen, b.key_material.vault_header.blob_b64, now);
        if (b.key_material?.clip_key) matGens.clip_key = this.upsertKeyMaterial("clip_key", b.key_material.clip_key.gen, b.key_material.clip_key.blob_b64, now);
        if (b.key_material?.share_config) matGens.share_config = this.upsertKeyMaterial("share_config", b.key_material.share_config.gen, b.key_material.share_config.blob_b64, now);
        if (b.clear_clips === true) {
          for (const r of this.sql.exec(`SELECT r2_key FROM clip_items WHERE r2_key IS NOT NULL`).toArray()) clearedR2Keys.push(String(r.r2_key));
          this.sql.exec(`DELETE FROM clip_items`);
        }
      });
      if (b.clear_clips === true) { if (clearedR2Keys.length > 0) await this.deleteR2Keys(clearedR2Keys); this.broadcastClip(auth.deviceId, { type: "clip_cleared", clip_id: null, scope: clearClipsScope, key_rotated: true }); }
      if (ackedKeyIds.length > 0 || Object.keys(matGens).length > 0 || b.clear_clips === true) { this.ensureNextArchiveWindow(now, wasClean); await this.rescheduleAlarm(now); }
      if (ackedKeyIds.length > 0 || Object.keys(matGens).length > 0) this.broadcastWake(auth.deviceId, this.headSeq());
      return jsonRes({ ok: true, acked_key_ids: ackedKeyIds, key_material_gens: matGens });
    }

    if (req.method === "POST" && path === "/v1/keys/shred") {
      const b = (await req.json()) as { seen_seq?: number; expedite?: boolean; migration_exempt?: boolean; marks?: ShredMarkIn[] };
      const results = this.ctx.storage.transactionSync(() => this.applyShredMarks(b.marks ?? [], b.seen_seq ?? 0, this.headSeq(), Boolean(b.expedite), Boolean(b.migration_exempt), auth.deviceId, now, true));
      await this.rescheduleAlarm(now);
      if (results.length > 0) this.broadcastWake(auth.deviceId, this.headSeq());
      return jsonRes({ ok: true, results });
    }

    if (req.method === "POST" && path === "/v1/keys/cancel") {
      const b = (await req.json()) as { key_ids?: string[] };
      const cancelled = this.ctx.storage.transactionSync(() => this.cancelKeyMarks(b.key_ids ?? [], auth.deviceId));
      if (cancelled.length > 0) { await this.rescheduleAlarm(now); this.broadcastWake(auth.deviceId, this.headSeq()); }
      return jsonRes({ ok: true, cancelled });
    }

    if (req.method === "POST" && path === "/v1/keys/confirm") {
      const b = (await req.json()) as { key_ids?: string[]; grace_ms?: number };
      const minGrace = this.tGraceMinMs(), hasGrace = b.grace_ms !== undefined && b.grace_ms !== null;
      if (hasGrace) {
        if (!Number.isSafeInteger(b.grace_ms) || (b.grace_ms as number) < 0 || now + (b.grace_ms as number) > Number.MAX_SAFE_INTEGER) throw new RelayError(400, "INVALID_ARGUMENT", "invalid grace_ms");
        if ((b.grace_ms as number) < minGrace) throw new RelayError(422, "GRACE_TOO_SHORT", `grace_ms ${b.grace_ms} < ${minGrace}`, false, { min_grace_ms: minGrace });
      }
      const results: ShredResultOut[] = [];
      this.ctx.storage.transactionSync(() => {
        for (const kid of b.key_ids ?? []) {
          const kr = this.sql.exec(`SELECT key_record FROM block_keys WHERE key_id = ?`, kid).toArray()[0];
          if (!kr) throw new RelayError(409, "KEY_UNKNOWN", `unknown key_id ${kid}`, false, { key_id: kid });
          if (kr.key_record === null) throw new RelayError(410, "KEY_SHREDDED", `key ${kid} already shredded`, false, { key_id: kid });
          const pending = this.sql.exec(`SELECT mark_id, grace_ms FROM shred_marks WHERE key_id = ? AND state = 'pending_confirm'`, kid).toArray();
          if (pending.length > 0) {
            let minNb = Number.MAX_SAFE_INTEGER;
            for (const p of pending) {
              const effGrace = hasGrace ? (b.grace_ms as number) : Math.max(Number(p.grace_ms), minGrace), nb = now + effGrace;
              minNb = Math.min(minNb, nb);
              this.sql.exec(`UPDATE shred_marks SET state = 'scheduled', grace_ms = ?, confirmed_at_ms = ?, not_before_ms = ? WHERE mark_id = ?`, effGrace, now, nb, p.mark_id);
            }
            results.push({ key_id: kid, state: "scheduled", not_before_ms: minNb });
          }
        }
      });
      await this.rescheduleAlarm(now);
      if (results.length > 0) this.broadcastWake(auth.deviceId, this.headSeq());
      return jsonRes({ ok: true, results });
    }

    if (req.method === "PUT" && path === "/v1/snapshots/state") {
      const reqEpoch = req.headers.get("x-journal-epoch") ?? "", coversRaw = req.headers.get("x-covers-seq") ?? "";
      if (reqEpoch !== this.epoch) throw new RelayError(409, "CAS_MISMATCH", "snapshot epoch mismatch", true, { remote_epoch: this.epoch });
      const coversSeq = INT_RE.test(coversRaw) ? Number(coversRaw) : -1;
      if (!Number.isSafeInteger(coversSeq) || coversSeq < 0 || coversSeq > this.headSeq()) throw new RelayError(400, "INVALID_ARGUMENT", "invalid x-covers-seq");
      const snapshotId = req.headers.get("x-snapshot-id") || crypto.randomUUID();
      if (!SNAP_ID_RE.test(snapshotId)) throw new RelayError(400, "INVALID_ARGUMENT", "invalid x-snapshot-id");
      const epochAtStart = this.epoch;
      const latest0 = this.sql.exec(`SELECT covers_seq FROM phone_snapshots WHERE journal_epoch = ? ORDER BY covers_seq DESC LIMIT 1`, epochAtStart).toArray()[0];
      if (latest0 && coversSeq <= Number(latest0.covers_seq)) throw new RelayError(409, "CAS_MISMATCH", `covers_seq ${coversSeq} <= latest ${latest0.covers_seq}`, true, { latest_covers_seq: Number(latest0.covers_seq) });
      const bytes = new Uint8Array(await req.arrayBuffer());
      if (bytes.byteLength === 0 || bytes.byteLength > MAX_SNAP_BYTES) throw new RelayError(400, "INVALID_ARGUMENT", "invalid snapshot body size");
      const r2Key = r2SnapshotKey(this.spaceId, epochAtStart, coversSeq, snapshotId);
      await this.env.ARCHIVE_BUCKET.put(r2Key, bytes);
      const pruneKeys: string[] = [];
      try {
        this.ctx.storage.transactionSync(() => {
          if (this.epoch !== epochAtStart) throw new RelayError(409, "CAS_MISMATCH", "epoch changed during upload", true, { remote_epoch: this.epoch });
          const latest = this.sql.exec(`SELECT covers_seq FROM phone_snapshots WHERE journal_epoch = ? ORDER BY covers_seq DESC LIMIT 1`, epochAtStart).toArray()[0];
          if (latest && coversSeq <= Number(latest.covers_seq)) throw new RelayError(409, "CAS_MISMATCH", `covers_seq ${coversSeq} <= latest ${latest.covers_seq}`, true, { latest_covers_seq: Number(latest.covers_seq) });
          this.sql.exec(`INSERT INTO phone_snapshots (snapshot_id, journal_epoch, covers_seq, r2_key, created_by, created_at_ms) VALUES (?, ?, ?, ?, ?, ?)`, snapshotId, epochAtStart, coversSeq, r2Key, auth.deviceId, now);
          const cur = this.sql.exec(`SELECT snapshot_id, r2_key FROM phone_snapshots WHERE journal_epoch = ? ORDER BY covers_seq DESC`, epochAtStart).toArray();
          const stale = this.sql.exec(`SELECT snapshot_id, r2_key FROM phone_snapshots WHERE journal_epoch != ?`, epochAtStart).toArray();
          for (const old of [...cur.slice(2), ...stale]) { this.sql.exec(`DELETE FROM phone_snapshots WHERE snapshot_id = ?`, old.snapshot_id); pruneKeys.push(String(old.r2_key)); }
        });
      } catch (err) { try { await this.env.ARCHIVE_BUCKET.delete(r2Key); } catch { /* ignore */ } throw err; }
      await this.deleteR2Keys(pruneKeys);
      return jsonRes({ ok: true, snapshot_id: snapshotId, journal_epoch: epochAtStart, covers_seq: coversSeq });
    }

    if (req.method === "POST" && path === "/v1/devices") {
      const b = (await req.json()) as { device_name: string; scope: unknown; token_sha256_hex: string; ciphertext_b64: string; device_id?: string; pair_id?: unknown };
      if (!b.device_name || !isScope(b.scope) || !HEX64.test(b.token_sha256_hex ?? "") || (b.device_id !== undefined && !DEV_ID_RE.test(b.device_id))) throw new RelayError(400, "INVALID_ARGUMENT", "invalid pairing request");
      const deviceId = b.device_id ?? randomDeviceId(), pairId = this.resolvePairId(b.pair_id), expiresAt = now + this.pairingTtlMs(), ctBytes = b64ToBytes(b.ciphertext_b64);
      this.ctx.storage.transactionSync(() => {
        this.checkDeviceQuota();
        this.sql.exec(`INSERT INTO devices (device_id, device_name, token_sha256_hex, scope, last_pulled_seq, last_seen_at_ms, created_at_ms, claimed_at_ms, revoked_at_ms) VALUES (?, ?, ?, ?, 0, ?, ?, NULL, NULL)`, deviceId, b.device_name, b.token_sha256_hex.toLowerCase(), b.scope, now, now);
        this.sql.exec(`INSERT INTO pairing_tickets (pair_id, kind, device_id, scope, ciphertext, created_by, expires_at_ms) VALUES (?, 'pair', ?, ?, ?, ?, ?)`, pairId, deviceId, b.scope, ctBytes, auth.deviceId, expiresAt);
      });
      await this.rescheduleAlarm(now);
      return jsonRes({ ok: true, device_id: deviceId, pair_id: pairId, expires_at_ms: expiresAt });
    }

    const refreshMatch = path.match(/^\/v1\/devices\/([^/]+)\/refresh$/);
    if (req.method === "POST" && refreshMatch) {
      const targetId = decodeURIComponent(refreshMatch[1]), b = (await req.json()) as { ciphertext_b64: string; pair_id?: unknown };
      const pairId = this.resolvePairId(b.pair_id), ctBytes = b64ToBytes(b.ciphertext_b64), expiresAt = now + this.pairingTtlMs();
      const target = this.sql.exec(`SELECT scope, claimed_at_ms, revoked_at_ms FROM devices WHERE device_id = ?`, targetId).toArray()[0];
      if (!target || target.claimed_at_ms === null || target.revoked_at_ms !== null) throw new RelayError(404, "NOT_FOUND", `active device ${targetId} not found`);
      this.sql.exec(`INSERT INTO pairing_tickets (pair_id, kind, device_id, scope, ciphertext, created_by, expires_at_ms) VALUES (?, 'refresh', ?, ?, ?, ?, ?)`, pairId, targetId, String(target.scope), ctBytes, auth.deviceId, expiresAt);
      await this.rescheduleAlarm(now);
      return jsonRes({ ok: true, device_id: targetId, pair_id: pairId, expires_at_ms: expiresAt });
    }

    if (req.method === "GET" && path === "/v1/devices") {
      const onlineIds = new Set<string>();
      for (const ws of this.ctx.getWebSockets()) { const meta = ws.deserializeAttachment() as WsMeta | null; if (meta?.deviceId) onlineIds.add(meta.deviceId); }
      const pendingExp = new Map<string, number>();
      for (const t of this.sql.exec(`SELECT device_id, MAX(expires_at_ms) AS exp FROM pairing_tickets WHERE expires_at_ms > ? GROUP BY device_id`, now).toArray()) {
        if (t.exp !== null && t.exp !== undefined) pendingExp.set(String(t.device_id), Number(t.exp));
      }
      let activeSlots = 0;
      const devices = this.sql.exec(`SELECT device_id, device_name, scope, last_pulled_seq, last_seen_at_ms, created_at_ms, claimed_at_ms, revoked_at_ms FROM devices ORDER BY created_at_ms ASC`).toArray().map((r) => {
        const id = String(r.device_id), claimedAt = r.claimed_at_ms === null ? null : Number(r.claimed_at_ms), revokedAt = r.revoked_at_ms === null ? null : Number(r.revoked_at_ms);
        if (revokedAt === null) activeSlots++;
        const status = revokedAt !== null ? "revoked" : claimedAt === null ? "pending_claim" : "active";
        return { device_id: id, device_name: String(r.device_name), scope: String(r.scope), last_pulled_seq: Number(r.last_pulled_seq), last_seen_at_ms: Number(r.last_seen_at_ms), created_at_ms: Number(r.created_at_ms), claimed_at_ms: claimedAt, revoked_at_ms: revokedAt, status, online: status === "active" && onlineIds.has(id), is_current: id === auth.deviceId, pending_ticket_expires_at_ms: pendingExp.get(id) ?? null };
      });
      return jsonRes({ ok: true, devices, space_quota: this.spaceQuota(now, activeSlots) });
    }

    const devMatch = path.match(/^\/v1\/devices\/([^/]+)$/);
    if (req.method === "PATCH" && devMatch) {
      const targetId = decodeURIComponent(devMatch[1]), b = (await req.json()) as { device_name?: unknown }, name = checkDevName(b.device_name);
      const row = this.sql.exec(`SELECT revoked_at_ms FROM devices WHERE device_id = ?`, targetId).toArray()[0];
      if (!row) throw new RelayError(404, "NOT_FOUND", `device ${targetId} not found`);
      if (row.revoked_at_ms !== null) throw new RelayError(400, "INVALID_ARGUMENT", `cannot rename revoked device ${targetId}`);
      this.sql.exec(`UPDATE devices SET device_name = ? WHERE device_id = ?`, name, targetId);
      return jsonRes({ ok: true, device_id: targetId, device_name: name });
    }

    if (req.method === "DELETE" && devMatch) {
      const targetId = decodeURIComponent(devMatch[1]), confirmSelf = url.searchParams.get("confirm_self") === "true";
      const out = this.ctx.storage.transactionSync(() => {
        const row = this.sql.exec(`SELECT scope, claimed_at_ms, revoked_at_ms FROM devices WHERE device_id = ?`, targetId).toArray()[0];
        if (!row) throw new RelayError(404, "NOT_FOUND", `device ${targetId} not found`);
        if (row.claimed_at_ms === null) {
          this.sql.exec(`DELETE FROM pairing_tickets WHERE device_id = ?`, targetId);
          this.sql.exec(`DELETE FROM devices WHERE device_id = ? AND claimed_at_ms IS NULL`, targetId);
          return { cancelledPending: true, revokedAt: null as number | null, disconnect: false };
        }
        if (row.revoked_at_ms !== null) { this.sql.exec(`DELETE FROM pairing_tickets WHERE device_id = ?`, targetId); return { cancelledPending: false, revokedAt: Number(row.revoked_at_ms), disconnect: false }; }
        const rem = Number(this.sql.exec(`SELECT COUNT(*) AS c FROM devices WHERE scope = 'read-write' AND claimed_at_ms IS NOT NULL AND revoked_at_ms IS NULL AND device_id != ?`, targetId).toArray()[0]?.c ?? 0);
        if (rem === 0) throw new RelayError(409, "LAST_ADMIN_DEVICE_REFUSED", "Cannot revoke the last active read-write desktop device", false);
        if (targetId === auth.deviceId && !confirmSelf) throw new RelayError(400, "INVALID_ARGUMENT", "Revoking the current device requires ?confirm_self=true", false);
        this.sql.exec(`UPDATE devices SET revoked_at_ms = ? WHERE device_id = ?`, now, targetId);
        this.sql.exec(`DELETE FROM pairing_tickets WHERE device_id = ?`, targetId);
        return { cancelledPending: false, revokedAt: now, disconnect: true };
      });
      await this.rescheduleAlarm(now);
      if (out.disconnect) this.disconnectDeviceWs(targetId);
      return jsonRes({ ok: true, device_id: targetId, cancelled_pending_claim: out.cancelledPending, revoked_at_ms: out.revokedAt });
    }

    throw new RelayError(404, "NOT_FOUND", `unknown endpoint ${req.method} ${path}`);
  }

  async webSocketMessage(_ws: WebSocket, _msg: string | ArrayBuffer): Promise<void> {}
  async webSocketClose(ws: WebSocket, code: number, reason: string): Promise<void> { try { ws.close(code === 1005 || code === 1006 || code === 1015 ? 1000 : code, reason); } catch { /* ignore */ } }
  async webSocketError(ws: WebSocket): Promise<void> { try { ws.close(1011, "error"); } catch { /* ignore */ } }

  async alarm(info?: AlarmInvocationInfo): Promise<void> {
    if (!this.initialized) return;
    const now = this.nowMs();
    let expiredTickets = 0, executedShreds = 0, expiredClips = 0;
    const expiredClipR2Keys: string[] = [];
    this.ctx.storage.transactionSync(() => {
      for (const m of this.sql.exec(`SELECT DISTINCT key_id FROM shred_marks WHERE state = 'scheduled' AND not_before_ms IS NOT NULL AND not_before_ms <= ?`, now).toArray()) {
        executedShreds++;
        this.sql.exec(`UPDATE block_keys SET key_record = NULL, shredded_at_ms = COALESCE(shredded_at_ms, ?) WHERE key_id = ?`, now, m.key_id);
        this.sql.exec(`UPDATE shred_marks SET state = 'executed', executed_at_ms = ? WHERE key_id = ? AND state IN ('pending_confirm', 'scheduled')`, now, m.key_id);
      }
      for (const t of this.sql.exec(`SELECT pair_id, kind, device_id FROM pairing_tickets WHERE expires_at_ms <= ?`, now).toArray()) {
        expiredTickets++;
        this.sql.exec(`DELETE FROM pairing_tickets WHERE pair_id = ?`, t.pair_id);
        if (t.kind === "pair") this.sql.exec(`DELETE FROM devices WHERE device_id = ? AND claimed_at_ms IS NULL`, t.device_id);
      }
      for (const c of this.sql.exec(`SELECT clip_id, r2_key FROM clip_items WHERE expires_at_ms <= ?`, now).toArray()) {
        expiredClips++;
        if (c.r2_key !== null) expiredClipR2Keys.push(String(c.r2_key));
        this.sql.exec(`DELETE FROM clip_items WHERE clip_id = ?`, c.clip_id);
      }
    });
    if (expiredClipR2Keys.length > 0) await this.deleteR2Keys(expiredClipR2Keys);
    if (executedShreds > 0) this.broadcastWake(null, this.headSeq());
    const nextArchiveAt = Number(this.metaGet("next_archive_at_ms") ?? 0), runDaily = now >= nextArchiveAt || (expiredTickets === 0 && executedShreds === 0 && expiredClips === 0);
    const ks = this.loadKeyState(), keysChanged = ks.digest !== (this.metaGet("last_archived_keys_digest") ?? "");
    if (runDaily || (executedShreds > 0 && keysChanged)) {
      try {
        if (runDaily) {
          let lastArchived = Number(this.metaGet("last_archive_seq") ?? 0);
          for (;;) {
            const batch = this.sql.exec(`SELECT seq, op_id, key_id, device_id, created_at, envelope FROM ops WHERE seq > ? ORDER BY seq ASC LIMIT ?`, lastArchived, MAX_PUSH_OPS).toArray()
              .map((r) => ({ seq: Number(r.seq), op_id: String(r.op_id), key_id: r.key_id === null ? null : String(r.key_id), device_id: String(r.device_id), created_at: Number(r.created_at), envelope: toU8(r.envelope) }));
            if (batch.length === 0) break;
            const seg: typeof batch = [];
            let bytes = 0;
            for (const op of batch) { if (seg.length > 0 && bytes + op.envelope.byteLength > MAX_ARCHIVE_BYTES) break; seg.push(op); bytes += op.envelope.byteLength; }
            const r2Key = r2OpsKey(this.spaceId, this.epoch, seg[0].seq, seg[seg.length - 1].seq);
            if (!(await this.env.ARCHIVE_BUCKET.head(r2Key))) await this.env.ARCHIVE_BUCKET.put(r2Key, encodeMna1(this.epoch, seg, now));
            lastArchived = seg[seg.length - 1].seq; this.metaSet("last_archive_seq", String(lastArchived));
          }
        }
        if (runDaily || keysChanged) {
          if (ks.keyring) {
            const mnks = encodeMnks(now, ks.keyring, ks.vaultHeader, ks.records.filter((r) => r.key_record !== null), ks.marks);
            await this.env.ARCHIVE_BUCKET.put(r2LatestKeysKey(this.spaceId), mnks);
            await this.env.ARCHIVE_BUCKET.put(r2HistoryKeysKey(this.spaceId, new Date(now).toISOString().slice(0, 10)), mnks);
          }
          this.metaSet("last_archived_keys_digest", ks.digest);
        }
        if (runDaily) this.metaSet("next_archive_at_ms", String(now + this.archiveIntervalMs()));
      } catch (err) {
        if ((info?.retryCount ?? 0) >= 5) { this.metaSet("next_archive_at_ms", String(now + 3_600_000)); await this.rescheduleAlarm(now); return; }
        throw err;
      }
    }
    await this.rescheduleAlarm(now);
  }
}

const readEdgeJson = async (req: Request, maxBytes = 65_536): Promise<Record<string, unknown> | null> => { try { const raw = await req.clone().text(); return raw.length > maxBytes ? null : (JSON.parse(raw) as Record<string, unknown>); } catch { return null; } };

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    const url = new URL(req.url), path = url.pathname;
    if (!path.startsWith("/v1/")) {
      if (env.ASSETS) {
        const res = await env.ASSETS.fetch(req), h = new Headers(res.headers);
        h.set("content-security-policy", buildPwaCsp(url)); h.set("x-content-type-options", "nosniff"); h.set("referrer-policy", "no-referrer"); h.set("x-frame-options", "DENY");
        return new Response(res.body, { status: res.status, statusText: res.statusText, headers: h });
      }
      await cancelBody(req); return errRes(404, "NOT_FOUND", `unknown endpoint ${req.method} ${path}`);
    }
    const minVer = parseSemver(env.MIN_CLIENT_VERSION), latestVer = parseSemver(env.LATEST_CLIENT_VERSION);
    const verHdrs: Record<string, string> = { ...(minVer ? { "x-mynote-min-version": minVer.version } : {}), ...(latestVer ? { "x-mynote-latest-version": latestVer.version } : {}) };
    const rawHdr = req.headers.get("x-mynote-client-version"), rawClient = rawHdr === null ? null : rawHdr.trim(), clientVer = rawClient === null ? null : parseSemver(rawClient);
    if (rawClient !== null ? (!clientVer || (minVer !== null && cmpSemver(clientVer, minVer) < 0)) : (minVer !== null && cmpSemver(minVer, LEGACY_HEADERLESS_MAX) > 0)) {
      await cancelBody(req);
      const msg = rawClient !== null && !clientVer ? `Invalid X-MyNote-Client-Version header${minVer ? `; minimum supported version is ${minVer.version}` : ""}` : `Client upgrade required: minimum supported version is ${minVer!.version}`;
      return errRes(426, "CLIENT_UPGRADE_REQUIRED", msg, false, { client_version: rawClient, min_version: minVer?.version ?? null, ...(latestVer ? { latest_version: latestVer.version } : {}) }, verHdrs);
    }
    const withVer = (res: Response): Response => {
      if (res.status === 101 || (!minVer && !latestVer)) return res;
      const h = new Headers(res.headers);
      if (minVer) h.set("x-mynote-min-version", minVer.version);
      if (latestVer) h.set("x-mynote-latest-version", latestVer.version);
      return new Response(res.body, { status: res.status, statusText: res.statusText, headers: h });
    };
    const dispatch = async (spaceId: string): Promise<Response> => { edgeDoDispatches++; return withVer(await env.SYNC_DO.get(env.SYNC_DO.idFromName(spaceId)).fetch(req)); };
    const edgeErr = async (status: number, code: string, message: string): Promise<Response> => { await cancelBody(req); return errRes(status, code, message, false, undefined, verHdrs); };
    const allowLegacy = env.ALLOW_LEGACY_PRIMARY === "1";

    if (req.method === "POST" && path === "/v1/spaces/create") {
      const b = await readEdgeJson(req);
      if (!b || typeof b.invite_code !== "string") return edgeErr(400, "INVALID_ARGUMENT", "invite_code required");
      const v = await verifyInviteCode(b.invite_code, env.SPACE_MASTER_SECRET, Date.now());
      return v.ok ? dispatch(v.spaceId) : edgeErr(v.status, v.code, v.message);
    }
    if (req.method === "POST" && path === "/v1/devices/pair-claim") {
      const b = await readEdgeJson(req);
      if (!b) return edgeErr(400, "INVALID_ARGUMENT", "invalid JSON body");
      const r = await routePairId(b.pair_id, env.SPACE_MASTER_SECRET, allowLegacy);
      return r.kind === "reject" ? edgeErr(r.status, r.code, r.message) : dispatch(r.spaceId);
    }
    if (req.method === "POST" && (path === "/v1/spaces/recover/challenge" || path === "/v1/spaces/recover/bootstrap")) {
      const b = await readEdgeJson(req);
      if (!b || typeof b.space_id !== "string" || !b.space_id) return edgeErr(400, "INVALID_ARGUMENT", "space_id required");
      const sid = await verifySpaceIdMac(b.space_id, env.SPACE_MASTER_SECRET);
      return sid ? dispatch(sid) : edgeErr(401, "AUTH_REQUIRED", "invalid space_id MAC");
    }
    if (req.method === "POST" && path === "/v1/devices/bootstrap") {
      const presented = extractBearerToken(req);
      return !env.BOOTSTRAP_TOKEN || !timingSafeEqualStr(presented, env.BOOTSTRAP_TOKEN) ? edgeErr(401, "AUTH_REQUIRED", "invalid BOOTSTRAP_TOKEN") : dispatch("primary");
    }
    const r = await routeBearerToken(extractBearerToken(req), env.SPACE_MASTER_SECRET, allowLegacy);
    return r.kind === "reject" ? edgeErr(r.status, r.code, r.message) : dispatch(r.spaceId);
  },
};
