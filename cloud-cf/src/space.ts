export type InvitedSpaceId = string & { readonly __brand: "InvitedSpaceId" };
export type SpaceId = "primary" | InvitedSpaceId;
export interface Semver { readonly major: number; readonly minor: number; readonly patch: number; readonly prerelease: readonly string[]; readonly version: string; }
export interface SpaceQuotas { max_devices: number; ops_quota_bytes: number; clip_quota_bytes: number; clip_max_items: number; clip_ttl_ms: number; }
export interface InvitePayloadV1 extends SpaceQuotas { v: 1; u: string; space_id: string; exp_ms: number; label?: string; }
export type InviteVerifyResult = { ok: true; payload: InvitePayloadV1; spaceId: InvitedSpaceId } | { ok: false; status: number; code: string; message: string };
export type EdgeRouteResult = { kind: "dispatch"; spaceId: SpaceId } | { kind: "reject"; status: number; code: string; message: string };

export const SEMVER_RE = /^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/;
export const SPACE_ID_RE = /^sp_([0-9a-hjkmnp-tv-z]{16})-([0-9a-f]{16})$/;
export const DEVICE_TOKEN_RE = /^mnt_(sp_[0-9a-hjkmnp-tv-z]{16}-[0-9a-f]{16})_([0-9a-f]{64})$/;
export const LEGACY_DEVICE_TOKEN_RE = /^mnt_([0-9a-f]{64})$/;
export const PAIR_ID_RE = /^pr_(sp_[0-9a-hjkmnp-tv-z]{16}-[0-9a-f]{16})_([0-9a-f]{32})$/;
export const LEGACY_PAIR_ID_RE = /^[0-9a-f]{32}$/;
export const INVITE_PREFIX = "mynote-invite:v1:", SPACE_LOCATOR_PREFIX = "mynote-space:v1:", DEFAULT_INVITE_TTL_MS = 72 * 3_600_000;
export const INVITED_DEFAULT_QUOTAS: Readonly<SpaceQuotas> = { max_devices: 12, ops_quota_bytes: 268_435_456, clip_quota_bytes: 536_870_912, clip_max_items: 500, clip_ttl_ms: 1_209_600_000 };

const LOWER_B32 = "0123456789abcdefghjkmnpqrstvwxyz", B64U_RE = /^[A-Za-z0-9_-]+$/, DIGITS_RE = /^\d+$/, TE = new TextEncoder(), TD = new TextDecoder();
const asBuf = (u8: Uint8Array): ArrayBuffer => u8.buffer.slice(u8.byteOffset, u8.byteOffset + u8.byteLength) as ArrayBuffer;
const isPosSafeInt = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v > 0;
const pad12 = (n: number): string => String(n).padStart(12, "0");

export function parseSemver(raw: unknown): Semver | null {
  if (typeof raw !== "string") return null;
  const s = raw.trim(), m = SEMVER_RE.exec(s);
  if (!m) return null;
  const major = Number(m[1]), minor = Number(m[2]), patch = Number(m[3]);
  if (!Number.isSafeInteger(major) || !Number.isSafeInteger(minor) || !Number.isSafeInteger(patch)) return null;
  return { major, minor, patch, prerelease: m[4] ? m[4].split(".") : [], version: s.startsWith("v") ? s.slice(1) : s };
}
export function cmpSemver(a: Semver, b: Semver): -1 | 0 | 1 {
  if (a.major !== b.major) return a.major < b.major ? -1 : 1;
  if (a.minor !== b.minor) return a.minor < b.minor ? -1 : 1;
  if (a.patch !== b.patch) return a.patch < b.patch ? -1 : 1;
  const pa = a.prerelease, pb = b.prerelease;
  if (!pa.length || !pb.length) return !pa.length && !pb.length ? 0 : !pa.length ? 1 : -1;
  for (let i = 0, n = Math.min(pa.length, pb.length); i < n; i++) {
    if (pa[i] === pb[i]) continue;
    const na = DIGITS_RE.test(pa[i]), nb = DIGITS_RE.test(pb[i]);
    if (na && nb) { const ba = BigInt(pa[i]), bb = BigInt(pb[i]); if (ba !== bb) return ba < bb ? -1 : 1; continue; }
    if (na !== nb) return na ? -1 : 1;
    return pa[i] < pb[i] ? -1 : 1;
  }
  return pa.length < pb.length ? -1 : pa.length > pb.length ? 1 : 0;
}
export function ctEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.byteLength !== b.byteLength) return false;
  let d = 0; for (let i = 0; i < a.byteLength; i++) d |= a[i] ^ b[i]; return d === 0;
}
export const bytesToHex = (b: Uint8Array): string => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
export const hexToBytes = (hex: string): Uint8Array => Uint8Array.from({ length: hex.length / 2 }, (_, i) => parseInt(hex.slice(i * 2, i * 2 + 2), 16));
export const b64UrlEncode = (b: Uint8Array): string => { let s = ""; for (let i = 0; i < b.length; i++) s += String.fromCharCode(b[i]); return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, ""); };
export function b64UrlDecode(s: string): Uint8Array | null {
  if (!s || s.length % 4 === 1 || !B64U_RE.test(s)) return null;
  try { return Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((s.length + 3) % 4)), (c) => c.charCodeAt(0)); } catch { return null; }
}
export function randomRand16(): string {
  let val = 0n, out = "";
  for (const b of crypto.getRandomValues(new Uint8Array(10))) val = (val << 8n) | BigInt(b);
  for (let i = 0; i < 16; i++) out += LOWER_B32[Number((val >> BigInt((15 - i) * 5)) & 31n)];
  return out;
}

let keyCache: { secret: string; routeKey: CryptoKey; inviteKey: CryptoKey } | null = null;
async function getMasterSubkeys(masterSecret: string): Promise<{ secret: string; routeKey: CryptoKey; inviteKey: CryptoKey }> {
  if (keyCache?.secret === masterSecret) return keyCache;
  const ikm = await crypto.subtle.importKey("raw", asBuf(TE.encode(masterSecret)), "HKDF", false, ["deriveKey"]);
  const salt = asBuf(TE.encode("mynote-space-master-v1"));
  const derive = (info: string) => crypto.subtle.deriveKey({ name: "HKDF", hash: "SHA-256", salt, info: asBuf(TE.encode(info)) }, ikm, { name: "HMAC", hash: "SHA-256", length: 256 }, false, ["sign"]);
  const [routeKey, inviteKey] = await Promise.all([derive("mynote-space-route-v1"), derive("mynote-space-invite-v1")]);
  return (keyCache = { secret: masterSecret, routeKey, inviteKey });
}

export async function mintSpaceId(masterSecret: string, rand16 = randomRand16()): Promise<InvitedSpaceId> {
  if (!/^[0-9a-hjkmnp-tv-z]{16}$/.test(rand16)) throw new Error(`invalid rand16: ${rand16}`);
  const { routeKey } = await getMasterSubkeys(masterSecret);
  const mac = new Uint8Array(await crypto.subtle.sign("HMAC", routeKey, asBuf(TE.encode(`sp:${rand16}`)))).subarray(0, 8);
  return `sp_${rand16}-${bytesToHex(mac)}` as InvitedSpaceId;
}

export async function verifySpaceIdMac(spaceId: unknown, masterSecret: string | undefined): Promise<InvitedSpaceId | null> {
  if (typeof spaceId !== "string" || !masterSecret) return null;
  const m = SPACE_ID_RE.exec(spaceId);
  if (!m) return null;
  const { routeKey } = await getMasterSubkeys(masterSecret);
  const expected = new Uint8Array(await crypto.subtle.sign("HMAC", routeKey, asBuf(TE.encode(`sp:${m[1]}`)))).subarray(0, 8);
  return ctEqual(expected, hexToBytes(m[2])) ? (spaceId as InvitedSpaceId) : null;
}

export const encodeSpaceLocator = (u: string, spaceId: string): string => `${SPACE_LOCATOR_PREFIX}${b64UrlEncode(TE.encode(JSON.stringify({ v: 1, u, space_id: spaceId })))}`;

export async function issueInviteCode(payload: InvitePayloadV1, masterSecret: string): Promise<string> {
  const payloadB64u = b64UrlEncode(TE.encode(JSON.stringify(payload)));
  const { inviteKey } = await getMasterSubkeys(masterSecret);
  const sig = new Uint8Array(await crypto.subtle.sign("HMAC", inviteKey, asBuf(TE.encode(`mynote-invite-v1.${payloadB64u}`))));
  return `${INVITE_PREFIX}${payloadB64u}.${b64UrlEncode(sig)}`;
}

export async function verifyInviteCode(inviteCode: unknown, masterSecret: string | undefined, nowMs: number): Promise<InviteVerifyResult> {
  if (typeof inviteCode !== "string" || !inviteCode.startsWith(INVITE_PREFIX)) return { ok: false, status: 400, code: "INVALID_ARGUMENT", message: "malformed invite_code" };
  const body = inviteCode.slice(INVITE_PREFIX.length), dot = body.indexOf(".");
  if (dot <= 0 || body.indexOf(".", dot + 1) !== -1) return { ok: false, status: 400, code: "INVALID_ARGUMENT", message: "malformed invite_code" };
  const payloadB64u = body.slice(0, dot), payloadBytes = b64UrlDecode(payloadB64u), macBytes = b64UrlDecode(body.slice(dot + 1));
  if (!payloadBytes || !macBytes) return { ok: false, status: 400, code: "INVALID_ARGUMENT", message: "invalid invite_code base64url" };
  if (!masterSecret || macBytes.byteLength !== 32) return { ok: false, status: 401, code: "AUTH_REQUIRED", message: "invalid invite_code MAC" };
  const { inviteKey } = await getMasterSubkeys(masterSecret);
  const expectedMac = new Uint8Array(await crypto.subtle.sign("HMAC", inviteKey, asBuf(TE.encode(`mynote-invite-v1.${payloadB64u}`))));
  if (!ctEqual(expectedMac, macBytes)) return { ok: false, status: 401, code: "AUTH_REQUIRED", message: "invalid invite_code signature" };
  let p: Record<string, unknown>;
  try { p = JSON.parse(TD.decode(payloadBytes)) as Record<string, unknown>; } catch { return { ok: false, status: 400, code: "INVALID_ARGUMENT", message: "invalid invite JSON" }; }
  if (p.v !== 1 || typeof p.u !== "string" || !p.u || !isPosSafeInt(p.exp_ms) || !isPosSafeInt(p.max_devices) || !isPosSafeInt(p.ops_quota_bytes) || !isPosSafeInt(p.clip_quota_bytes) || !isPosSafeInt(p.clip_max_items) || !isPosSafeInt(p.clip_ttl_ms) || (p.label !== undefined && typeof p.label !== "string")) {
    return { ok: false, status: 400, code: "INVALID_ARGUMENT", message: "invalid invite payload fields" };
  }
  const sid = await verifySpaceIdMac(p.space_id, masterSecret);
  if (!sid) return { ok: false, status: 401, code: "AUTH_REQUIRED", message: "invalid invite space_id MAC" };
  if (p.exp_ms <= nowMs) return { ok: false, status: 401, code: "AUTH_REQUIRED", message: "invite_code expired" };
  const payload: InvitePayloadV1 = { v: 1, u: p.u, space_id: sid, exp_ms: p.exp_ms, max_devices: p.max_devices, ops_quota_bytes: p.ops_quota_bytes, clip_quota_bytes: p.clip_quota_bytes, clip_max_items: p.clip_max_items, clip_ttl_ms: p.clip_ttl_ms, ...(p.label !== undefined ? { label: p.label } : {}) };
  return { ok: true, payload, spaceId: sid };
}

export function extractBearerToken(req: Request): string {
  const auth = req.headers.get("authorization") ?? "";
  if (auth.startsWith("Bearer ")) return auth.slice(7);
  if (req.headers.get("upgrade")?.toLowerCase() === "websocket") {
    const bp = (req.headers.get("sec-websocket-protocol") ?? "").split(",").map((s) => s.trim()).find((p) => p.startsWith("bearer."));
    if (bp) return bp.slice(7);
  }
  return "";
}

export async function routeBearerToken(token: string, masterSecret: string | undefined, allowLegacyPrimary: boolean): Promise<EdgeRouteResult> {
  if (!token) return { kind: "reject", status: 401, code: "AUTH_REQUIRED", message: "missing bearer token" };
  const m = DEVICE_TOKEN_RE.exec(token);
  if (m) { const sid = await verifySpaceIdMac(m[1], masterSecret); return sid ? { kind: "dispatch", spaceId: sid } : { kind: "reject", status: 401, code: "AUTH_REQUIRED", message: "invalid token space_id MAC" }; }
  return allowLegacyPrimary && LEGACY_DEVICE_TOKEN_RE.test(token) ? { kind: "dispatch", spaceId: "primary" } : { kind: "reject", status: 401, code: "AUTH_REQUIRED", message: "invalid bearer token format" };
}

export async function routePairId(pairId: unknown, masterSecret: string | undefined, allowLegacyPrimary: boolean): Promise<EdgeRouteResult> {
  if (typeof pairId !== "string" || !pairId) return { kind: "reject", status: 400, code: "INVALID_ARGUMENT", message: "pair_id required" };
  const m = PAIR_ID_RE.exec(pairId);
  if (m) { const sid = await verifySpaceIdMac(m[1], masterSecret); return sid ? { kind: "dispatch", spaceId: sid } : { kind: "reject", status: 401, code: "AUTH_REQUIRED", message: "invalid pair_id space_id MAC" }; }
  if (LEGACY_PAIR_ID_RE.test(pairId)) return allowLegacyPrimary ? { kind: "dispatch", spaceId: "primary" } : { kind: "reject", status: 401, code: "AUTH_REQUIRED", message: "legacy pair_id disabled" };
  return pairId.startsWith("pr_") ? { kind: "reject", status: 401, code: "AUTH_REQUIRED", message: "invalid pair_id" } : { kind: "reject", status: 400, code: "INVALID_ARGUMENT", message: "malformed pair_id" };
}

export const buildRecoverMessage = (spaceId: string, challengeId: string, nonceHex: string, deviceId: string, tokenSha256Hex: string, revokeExisting: boolean): Uint8Array =>
  TE.encode(`mynote-space-recover-v1\0${spaceId}\0${challengeId}\0${nonceHex}\0${deviceId}\0${tokenSha256Hex}\0${revokeExisting ? "1" : "0"}`);

export async function verifyEd25519RecoverSignature(ownerPkBytes: Uint8Array, msgBytes: Uint8Array, sigBytes: Uint8Array): Promise<boolean> {
  if (ownerPkBytes.byteLength !== 32 || sigBytes.byteLength !== 64) return false;
  try { const key = await crypto.subtle.importKey("raw", asBuf(ownerPkBytes), { name: "Ed25519" }, false, ["verify"]); return await crypto.subtle.verify({ name: "Ed25519" }, key, asBuf(sigBytes), asBuf(msgBytes)); } catch { return false; }
}

export const r2OpsKey = (sid: string, epoch: string, fromSeq: number, toSeq: number): string => sid === "primary" ? `archives/ops/${epoch}/${pad12(fromSeq)}-${pad12(toSeq)}.mna1` : `archives/ops/${sid}/${epoch}/${pad12(fromSeq)}-${pad12(toSeq)}.mna1`;
export const r2LatestKeysKey = (sid: string): string => sid === "primary" ? "archives/keys/latest.mnks" : `archives/keys/latest/${sid}.mnks`;
export const r2HistoryKeysKey = (sid: string, day: string): string => sid === "primary" ? `archives/keys/history/${day}.mnks` : `archives/keys/history/${sid}/${day}.mnks`;
export const r2SnapshotKey = (sid: string, epoch: string, seq: number, snapId: string): string => sid === "primary" ? `snapshots/state/${epoch}/${pad12(seq)}-${snapId}.mnp1` : `snapshots/state/${sid}/${epoch}/${pad12(seq)}-${snapId}.mnp1`;
export const r2ClipBlobKey = (sid: string, clipId: string): string => sid === "primary" ? `clip/blobs/${clipId}.mnc1` : `clip/blobs/${sid}/${clipId}.mnc1`;
