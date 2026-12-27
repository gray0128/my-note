export type ShareMode = "secret_link" | "password" | "public";
export type StorageBackendId = "cf_r2" | "s3";

export interface Env {
  SHARE_LEDGER: DurableObjectNamespace<import("./ledger").ShareLedgerDO>;
  SHARE_BUCKET?: R2Bucket;
  SHARE_PUBLISH_TOKEN: string;
  SHARE_STORAGE_BACKEND?: string;
  S3_ENDPOINT?: string;
  S3_BUCKET?: string;
  S3_REGION?: string;
  S3_ACCESS_KEY_ID?: string;
  S3_SECRET_ACCESS_KEY?: string;
  S3_PATH_STYLE?: string;
  S3_KEY_PREFIX?: string;
  ALLOW_TEST_HOOKS?: string;
}

export interface ShareLedgerRow {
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
  views: number;
  failed_auth_count: number;
  manage_token_sha256_hex: string;
}

export interface ShareRowPointer {
  share_id: string;
  storage_backend: StorageBackendId;
  object_key: string;
  expires_at_ms: number | null;
}

export interface SharePublishPayload {
  share_id: string;
  mode: ShareMode;
  has_password: boolean;
  kdf_salt_b64: string | null;
  kdf_iterations: number;
  iv_b64: string | null;
  aad_json: string | null;
  ct_b64: string | null;
  fetch_auth_sha256_hex: string | null;
  public_html: string | null;
  storage_backend?: StorageBackendId;
  content_sha256: string;
  revision: number;
  created_at_ms: number;
  expires_at_ms: number | null;
  max_views: number | null;
}

export interface ShareSyncPayload {
  mode: ShareMode;
  has_password: boolean;
  kdf_salt_b64: string | null;
  kdf_iterations: number;
  iv_b64: string | null;
  aad_json: string | null;
  ct_b64: string | null;
  fetch_auth_sha256_hex: string | null;
  public_html: string | null;
  storage_backend?: StorageBackendId;
  content_sha256: string;
  revision?: number;
  expires_at_ms?: number | null;
  max_views?: number | null;
}

export interface SharePublicMeta {
  share_id: string;
  mode: ShareMode;
  has_password: boolean;
  kdf_salt_b64: string | null;
  kdf_iterations: number;
  iv_b64: string | null;
  aad_json: string | null;
  revision: number;
  created_at_ms?: number | null;
  updated_at_ms?: number | null;
  expires_at_ms: number | null;
  max_views: number | null;
  views: number;
  consume_endpoint: string;
}

export interface ShareHealthOut {
  ok: true;
  default_backend: StorageBackendId;
  available_backends: StorageBackendId[];
  active_shares: number;
}

export const ID_RE = /^[A-Za-z0-9_-]{6,64}$/;
export const HEX64_RE = /^[0-9a-f]{64}$/i;
export const MAX_BLOB_BYTES = 4 * 1024 * 1024;
export const MAX_FAILED_AUTH = 10;

export const SEC_HEADERS: Record<string, string> = {
  "cache-control": "no-store, no-cache, max-age=0, must-revalidate",
  "referrer-policy": "no-referrer",
  "x-robots-tag": "noindex, nofollow, noarchive, nosnippet",
  "x-content-type-options": "nosniff",
  "x-frame-options": "DENY",
  "cross-origin-opener-policy": "same-origin",
};

export class ShareHttpError extends Error {
  constructor(
    public readonly status: number,
    public readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

export const isShareMode = (v: unknown): v is ShareMode =>
  v === "secret_link" || v === "password" || v === "public";

export const isStorageBackendId = (v: unknown): v is StorageBackendId =>
  v === "cf_r2" || v === "s3";

export function jsonRes(body: unknown, status = 200, extra?: Record<string, string>): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8", ...SEC_HEADERS, ...extra },
  });
}

export function errRes(status: number, code: string, message: string): Response {
  return jsonRes({ ok: false, error: { code, message } }, status);
}

export async function sha256Hex(input: string | Uint8Array): Promise<string> {
  const bytes = typeof input === "string" ? new TextEncoder().encode(input) : input;
  const buf = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(buf), (b) => b.toString(16).padStart(2, "0")).join("");
}

export function ctEq(a: string, b: string): boolean {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}

export function randomTokenHex(byteCount = 24): string {
  const arr = crypto.getRandomValues(new Uint8Array(byteCount));
  return Array.from(arr, (b) => b.toString(16).padStart(2, "0")).join("");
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

export async function parseJsonBody(req: Request): Promise<Record<string, unknown>> {
  let parsed: unknown;
  try {
    parsed = await req.json();
  } catch {
    throw new ShareHttpError(400, "INVALID_JSON", "request body must be valid JSON");
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    throw new ShareHttpError(400, "INVALID_JSON", "request body must be a JSON object");
  }
  return parsed as Record<string, unknown>;
}
