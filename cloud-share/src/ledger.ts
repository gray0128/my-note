// Plane 2: Share link & lifecycle persistence via Cloudflare SQLite Durable Object (`ShareLedgerDO`).
// Invariant: zero note plaintext or ciphertext blobs ever enter DO SQLite.

import { DurableObject } from "cloudflare:workers";
import { StorageRegistry } from "./storage";
import {
  Env,
  MAX_FAILED_AUTH,
  ShareHttpError,
  ShareLedgerRow,
  ShareMode,
  ShareRowPointer,
  StorageBackendId,
  ctEq,
  sha256Hex,
} from "./types";

const CREATE_LEDGER_DDL = `
CREATE TABLE IF NOT EXISTS shares (
  share_id                TEXT PRIMARY KEY,
  mode                    TEXT NOT NULL CHECK (mode IN ('secret_link', 'password', 'public')),
  has_password            INTEGER NOT NULL CHECK (has_password IN (0, 1)),
  kdf_salt_b64            TEXT,
  kdf_iterations          INTEGER NOT NULL DEFAULT 0,
  iv_b64                  TEXT,
  aad_json                TEXT,
  fetch_auth_sha256_hex   TEXT,
  storage_backend         TEXT NOT NULL CHECK (storage_backend IN ('cf_r2', 's3')),
  object_key              TEXT NOT NULL,
  content_sha256          TEXT NOT NULL,
  byte_length             INTEGER NOT NULL,
  revision                INTEGER NOT NULL DEFAULT 1,
  created_at_ms           INTEGER NOT NULL,
  updated_at_ms           INTEGER NOT NULL,
  expires_at_ms           INTEGER,
  max_views               INTEGER,
  views                   INTEGER NOT NULL DEFAULT 0,
  failed_auth_count       INTEGER NOT NULL DEFAULT 0,
  manage_token_sha256_hex TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_shares_expiry ON shares (expires_at_ms) WHERE expires_at_ms IS NOT NULL;
`;

export interface CreateShareRowInput {
  share_id: string;
  mode: ShareMode;
  has_password: boolean;
  kdf_salt_b64: string | null;
  kdf_iterations: number;
  iv_b64: string | null;
  aad_json: string | null;
  fetch_auth_sha256_hex: string | null;
  storage_backend: StorageBackendId;
  object_key: string;
  content_sha256: string;
  byte_length: number;
  revision: number;
  created_at_ms: number;
  updated_at_ms: number;
  expires_at_ms: number | null;
  max_views: number | null;
  manage_token_sha256_hex: string;
}

export interface UpdateShareRowInput {
  mode: ShareMode;
  has_password: boolean;
  kdf_salt_b64: string | null;
  kdf_iterations: number;
  iv_b64: string | null;
  aad_json: string | null;
  fetch_auth_sha256_hex: string | null;
  storage_backend: StorageBackendId;
  object_key: string;
  content_sha256: string;
  byte_length: number;
  revision?: number;
  updated_at_ms: number;
  expires_at_ms?: number | null;
  max_views?: number | null;
}

export type AuthorizeConsumeResult =
  | { ok: true; row: ShareLedgerRow; exhaustedAfter: boolean }
  | { ok: false; status: 403 | 410 | 429; code: string; expiredPointer?: ShareRowPointer };

export interface LedgerInspectSnapshot {
  rowCount: number;
  alarmAtMs: number | null;
  columns: string[];
  nowMs: number;
}

function rowToLedger(r: Record<string, SqlStorageValue>): ShareLedgerRow {
  return {
    share_id: String(r.share_id),
    mode: String(r.mode) as ShareMode,
    has_password: Number(r.has_password) === 1,
    kdf_salt_b64: r.kdf_salt_b64 === null ? null : String(r.kdf_salt_b64),
    kdf_iterations: Number(r.kdf_iterations),
    iv_b64: r.iv_b64 === null ? null : String(r.iv_b64),
    aad_json: r.aad_json === null ? null : String(r.aad_json),
    fetch_auth_sha256_hex: r.fetch_auth_sha256_hex === null ? null : String(r.fetch_auth_sha256_hex),
    storage_backend: String(r.storage_backend) as StorageBackendId,
    object_key: String(r.object_key),
    content_sha256: String(r.content_sha256),
    byte_length: Number(r.byte_length),
    revision: Number(r.revision),
    created_at_ms: Number(r.created_at_ms),
    updated_at_ms: Number(r.updated_at_ms),
    expires_at_ms: r.expires_at_ms === null ? null : Number(r.expires_at_ms),
    max_views: r.max_views === null ? null : Number(r.max_views),
    views: Number(r.views),
    failed_auth_count: Number(r.failed_auth_count),
    manage_token_sha256_hex: String(r.manage_token_sha256_hex),
  };
}

export class ShareLedgerDO extends DurableObject<Env> {
  private readonly sql: SqlStorage;
  private clockOffsetMs = 0;

  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.ctx.blockConcurrencyWhile(async () => {
      this.sql.exec(CREATE_LEDGER_DDL);
    });
  }

  private nowMs(): number {
    return Date.now() + this.clockOffsetMs;
  }

  private assertTestHook(): void {
    if (this.env.ALLOW_TEST_HOOKS !== "1") {
      throw new ShareHttpError(404, "NOT_FOUND", "not found");
    }
  }

  private async rescheduleAlarm(): Promise<void> {
    const r = this.sql
      .exec(`SELECT MIN(expires_at_ms) AS next_exp FROM shares WHERE expires_at_ms IS NOT NULL`)
      .toArray()[0];
    if (!r || r.next_exp === null) {
      await this.ctx.storage.deleteAlarm();
      return;
    }
    const nextExp = Number(r.next_exp);
    const target = Math.max(nextExp, Date.now() + 100);
    await this.ctx.storage.setAlarm(target);
  }

  async createShare(input: CreateShareRowInput): Promise<ShareLedgerRow> {
    const exists = this.sql
      .exec(`SELECT 1 FROM shares WHERE share_id = ? LIMIT 1`, input.share_id)
      .toArray().length;
    if (exists > 0) {
      throw new ShareHttpError(409, "ALREADY_EXISTS", `share '${input.share_id}' already exists`);
    }
    this.sql.exec(
      `INSERT INTO shares (
         share_id, mode, has_password, kdf_salt_b64, kdf_iterations,
         iv_b64, aad_json, fetch_auth_sha256_hex, storage_backend, object_key,
         content_sha256, byte_length, revision, created_at_ms, updated_at_ms,
         expires_at_ms, max_views, views, failed_auth_count, manage_token_sha256_hex
       ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 0, ?)`,
      input.share_id,
      input.mode,
      input.has_password ? 1 : 0,
      input.kdf_salt_b64,
      input.kdf_iterations,
      input.iv_b64,
      input.aad_json,
      input.fetch_auth_sha256_hex,
      input.storage_backend,
      input.object_key,
      input.content_sha256,
      input.byte_length,
      input.revision,
      input.created_at_ms,
      input.updated_at_ms,
      input.expires_at_ms,
      input.max_views,
      input.manage_token_sha256_hex,
    );
    if (input.expires_at_ms !== null) {
      await this.rescheduleAlarm();
    }
    const created = await this.getRow(input.share_id);
    if (!created) throw new ShareHttpError(500, "LEDGER_WRITE_FAILED", "failed reading inserted share row");
    return created;
  }

  async getRow(shareId: string): Promise<ShareLedgerRow | null> {
    const r = this.sql.exec(`SELECT * FROM shares WHERE share_id = ? LIMIT 1`, shareId).toArray()[0];
    return r ? rowToLedger(r) : null;
  }

  async updateShare(shareId: string, update: UpdateShareRowInput): Promise<{ row: ShareLedgerRow; previousPointer: ShareRowPointer }> {
    const existing = await this.getRow(shareId);
    if (!existing) {
      throw new ShareHttpError(410, "SHARE_GONE", "share does not exist or was revoked");
    }
    if (existing.expires_at_ms !== null && this.nowMs() >= existing.expires_at_ms) {
      throw new ShareHttpError(410, "SHARE_EXPIRED", "share has expired");
    }
    const nextRevision =
      update.revision !== undefined && update.revision > existing.revision
        ? update.revision
        : existing.revision + 1;
    const nextExpires = update.expires_at_ms === undefined ? existing.expires_at_ms : update.expires_at_ms;
    const nextMaxViews = update.max_views === undefined ? existing.max_views : update.max_views;
    this.sql.exec(
      `UPDATE shares SET
         mode = ?,
         has_password = ?,
         kdf_salt_b64 = ?,
         kdf_iterations = ?,
         iv_b64 = ?,
         aad_json = ?,
         fetch_auth_sha256_hex = ?,
         storage_backend = ?,
         object_key = ?,
         content_sha256 = ?,
         byte_length = ?,
         revision = ?,
         updated_at_ms = ?,
         expires_at_ms = ?,
         max_views = ?,
         failed_auth_count = 0
       WHERE share_id = ?`,
      update.mode,
      update.has_password ? 1 : 0,
      update.kdf_salt_b64,
      update.kdf_iterations,
      update.iv_b64,
      update.aad_json,
      update.fetch_auth_sha256_hex,
      update.storage_backend,
      update.object_key,
      update.content_sha256,
      update.byte_length,
      nextRevision,
      update.updated_at_ms,
      nextExpires,
      nextMaxViews,
      shareId,
    );
    await this.rescheduleAlarm();
    const updated = await this.getRow(shareId);
    if (!updated) throw new ShareHttpError(500, "LEDGER_UPDATE_FAILED", "failed reading updated share row");
    return {
      row: updated,
      previousPointer: {
        share_id: existing.share_id,
        storage_backend: existing.storage_backend,
        object_key: existing.object_key,
        expires_at_ms: existing.expires_at_ms,
      },
    };
  }

  async authorizeConsume(shareId: string, fetchAuthB64: string): Promise<AuthorizeConsumeResult> {
    const row = await this.getRow(shareId);
    if (!row) return { ok: false, status: 410, code: "SHARE_GONE" };
    if (row.expires_at_ms !== null && this.nowMs() >= row.expires_at_ms) {
      return {
        ok: false,
        status: 410,
        code: "SHARE_EXPIRED",
        expiredPointer: {
          share_id: row.share_id,
          storage_backend: row.storage_backend,
          object_key: row.object_key,
          expires_at_ms: row.expires_at_ms,
        },
      };
    }
    if (row.max_views !== null && row.views >= row.max_views) {
      return {
        ok: false,
        status: 410,
        code: "SHARE_EXHAUSTED",
        expiredPointer: {
          share_id: row.share_id,
          storage_backend: row.storage_backend,
          object_key: row.object_key,
          expires_at_ms: row.expires_at_ms,
        },
      };
    }
    if (row.failed_auth_count >= MAX_FAILED_AUTH) {
      return { ok: false, status: 429, code: "RATE_LIMITED" };
    }
    if (row.mode !== "public" && row.fetch_auth_sha256_hex) {
      let valid = false;
      if (fetchAuthB64.length > 0 && fetchAuthB64.length <= 256) {
        try {
          const bin = atob(fetchAuthB64);
          const raw = new Uint8Array(bin.length);
          for (let i = 0; i < bin.length; i++) raw[i] = bin.charCodeAt(i);
          const digest = await sha256Hex(raw);
          valid = ctEq(digest.toLowerCase(), row.fetch_auth_sha256_hex.toLowerCase());
        } catch {
          valid = false;
        }
      }
      if (!valid) {
        this.sql.exec(`UPDATE shares SET failed_auth_count = failed_auth_count + 1 WHERE share_id = ?`, shareId);
        return { ok: false, status: 403, code: "INVALID_KEY_OR_PASSWORD" };
      }
    }

    const nextViews = row.views + 1;
    this.sql.exec(`UPDATE shares SET views = ?, failed_auth_count = 0 WHERE share_id = ?`, nextViews, shareId);
    const updated: ShareLedgerRow = { ...row, views: nextViews, failed_auth_count: 0 };
    const exhaustedAfter = updated.max_views !== null && updated.views >= updated.max_views;
    return { ok: true, row: updated, exhaustedAfter };
  }

  async deleteRow(shareId: string): Promise<void> {
    this.sql.exec(`DELETE FROM shares WHERE share_id = ?`, shareId);
    await this.rescheduleAlarm();
  }

  async listAllRows(): Promise<ShareRowPointer[]> {
    return this.sql
      .exec(`SELECT share_id, storage_backend, object_key, expires_at_ms FROM shares ORDER BY created_at_ms ASC`)
      .toArray()
      .map((r) => ({
        share_id: String(r.share_id),
        storage_backend: String(r.storage_backend) as StorageBackendId,
        object_key: String(r.object_key),
        expires_at_ms: r.expires_at_ms === null ? null : Number(r.expires_at_ms),
      }));
  }

  async countRows(): Promise<number> {
    const r = this.sql.exec(`SELECT COUNT(*) AS cnt FROM shares`).toArray()[0];
    return Number(r?.cnt ?? 0);
  }

  async runExpirySweep(): Promise<{ purged: number; failed: string[] }> {
    const now = this.nowMs();
    const expired = this.sql
      .exec(
        `SELECT share_id, storage_backend, object_key FROM shares WHERE expires_at_ms IS NOT NULL AND expires_at_ms <= ? ORDER BY expires_at_ms ASC LIMIT 50`,
        now,
      )
      .toArray();
    if (expired.length === 0) {
      await this.rescheduleAlarm();
      return { purged: 0, failed: [] };
    }
    const registry = new StorageRegistry(this.env);
    let purged = 0;
    const failed: string[] = [];
    for (const r of expired) {
      const id = String(r.share_id);
      const backend = String(r.storage_backend) as StorageBackendId;
      const key = String(r.object_key);
      try {
        await registry.resolve(backend).delete(key);
        this.sql.exec(`DELETE FROM shares WHERE share_id = ?`, id);
        purged += 1;
      } catch {
        failed.push(id);
      }
    }
    await this.rescheduleAlarm();
    return { purged, failed };
  }

  async alarm(): Promise<void> {
    await this.runExpirySweep();
  }

  // Test-only hooks strictly gated by ALLOW_TEST_HOOKS === "1"
  async advanceClock(deltaMs: number): Promise<number> {
    this.assertTestHook();
    this.clockOffsetMs += deltaMs;
    return this.nowMs();
  }

  async inspect(): Promise<LedgerInspectSnapshot> {
    this.assertTestHook();
    const cols = this.sql
      .exec(`PRAGMA table_info(shares)`)
      .toArray()
      .map((r) => String(r.name));
    const alarmAt = await this.ctx.storage.getAlarm();
    return {
      rowCount: await this.countRows(),
      alarmAtMs: alarmAt ?? null,
      columns: cols,
      nowMs: this.nowMs(),
    };
  }

  async isExpiredNow(shareId: string): Promise<boolean> {
    const row = await this.getRow(shareId);
    if (!row) return true;
    return row.expires_at_ms !== null && this.nowMs() >= row.expires_at_ms;
  }
}
