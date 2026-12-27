// Entrypoint for standalone 3-plane Cloudflare Block Share Worker (`cloud-share`).
// - Plane 1 (viewer.ts): Editorial Paper viewer shell & WebCrypto browser decryption.
// - Plane 2 (ledger.ts): ShareLedgerDO SQLite metadata, TTL alarm(), rate-limiting & views.
// - Plane 3 (storage.ts): Pluggable private BlobStore (`cf_r2` native binding & `s3` SigV4).

import { ShareLedgerDO } from "./ledger";
import { StorageRegistry } from "./storage";
import {
  Env,
  HEX64_RE,
  ID_RE,
  MAX_BLOB_BYTES,
  SEC_HEADERS,
  ShareHealthOut,
  ShareHttpError,
  ShareMode,
  SharePublicMeta,
  ShareRowPointer,
  StorageBackendId,
  b64ToBytes,
  bytesToB64,
  ctEq,
  errRes,
  isShareMode,
  isStorageBackendId,
  jsonRes,
  parseJsonBody,
  randomTokenHex,
  sha256Hex,
} from "./types";
import {
  buildPublicHtmlCsp,
  goneResponse,
  renderViewerShellResponse,
  upgradePublicHtmlForViewer,
} from "./viewer";

export { ShareLedgerDO };

function getLedgerStub(env: Env): DurableObjectStub<ShareLedgerDO> {
  return env.SHARE_LEDGER.get(env.SHARE_LEDGER.idFromName("global"));
}

function bearerToken(req: Request): string {
  const auth = req.headers.get("authorization") ?? "";
  return auth.startsWith("Bearer ") ? auth.slice(7).trim() : "";
}

function hasPublishAuth(req: Request, env: Env): boolean {
  const expected = env.SHARE_PUBLISH_TOKEN?.trim() ?? "";
  const provided = bearerToken(req);
  return expected.length > 0 && provided.length > 0 && ctEq(provided, expected);
}

async function hasOwnerOrManageAuth(
  req: Request,
  env: Env,
  expectedManageSha256Hex: string,
): Promise<boolean> {
  if (hasPublishAuth(req, env)) return true;
  const manage = (req.headers.get("x-share-manage-token") ?? "").trim();
  if (!manage) return false;
  const digest = await sha256Hex(manage);
  return ctEq(digest.toLowerCase(), expectedManageSha256Hex.toLowerCase());
}

function validatePositiveIntOrNull(raw: unknown, field: string): number | null {
  if (raw === null || raw === undefined) return null;
  const n = Number(raw);
  if (!Number.isSafeInteger(n) || n <= 0) {
    throw new ShareHttpError(400, "INVALID_ARGUMENT", `${field} must be a positive integer or null`);
  }
  return n;
}

function validateOptionalStorageBackend(raw: unknown): StorageBackendId | undefined {
  if (raw === null || raw === undefined || raw === "" || raw === "auto") return undefined;
  if (!isStorageBackendId(raw)) {
    throw new ShareHttpError(400, "INVALID_ARGUMENT", "storage_backend must be 'cf_r2' or 's3'");
  }
  return raw;
}

interface ParsedPayloadContent {
  mode: ShareMode;
  hasPassword: boolean;
  kdfSaltB64: string | null;
  kdfIterations: number;
  ivB64: string | null;
  aadJson: string | null;
  fetchAuthSha256Hex: string | null;
  blobBytes: Uint8Array;
  blobContentType: string;
  contentSha256: string;
}

function parseBlobPayload(body: Record<string, unknown>, mode: ShareMode): ParsedPayloadContent {
  const hasPassword = mode === "password" || Boolean(body.has_password);
  const contentSha256 =
    typeof body.content_sha256 === "string" && HEX64_RE.test(body.content_sha256)
      ? body.content_sha256.toLowerCase()
      : "";

  if (mode === "public") {
    const publicHtml = typeof body.public_html === "string" ? body.public_html : "";
    if (!publicHtml) {
      throw new ShareHttpError(400, "INVALID_ARGUMENT", "public mode requires non-empty public_html");
    }
    const blobBytes = new TextEncoder().encode(publicHtml);
    if (blobBytes.byteLength > MAX_BLOB_BYTES) {
      throw new ShareHttpError(413, "PAYLOAD_TOO_LARGE", `share payload exceeds ${MAX_BLOB_BYTES} bytes`);
    }
    return {
      mode,
      hasPassword: false,
      kdfSaltB64: null,
      kdfIterations: 0,
      ivB64: null,
      aadJson: null,
      fetchAuthSha256Hex: null,
      blobBytes,
      blobContentType: "text/html; charset=utf-8",
      contentSha256,
    };
  }

  const kdfSaltB64 = typeof body.kdf_salt_b64 === "string" ? body.kdf_salt_b64 : "";
  const ivB64 = typeof body.iv_b64 === "string" ? body.iv_b64 : "";
  const aadJson = typeof body.aad_json === "string" ? body.aad_json : "";
  const ctB64 = typeof body.ct_b64 === "string" ? body.ct_b64 : "";
  const fetchAuthSha256Hex =
    typeof body.fetch_auth_sha256_hex === "string" ? body.fetch_auth_sha256_hex.toLowerCase() : "";
  const kdfIterations = Number(body.kdf_iterations ?? 0);

  if (!kdfSaltB64 || !ivB64 || !aadJson || !ctB64 || !HEX64_RE.test(fetchAuthSha256Hex)) {
    throw new ShareHttpError(
      400,
      "INVALID_ARGUMENT",
      "encrypted shares require kdf_salt_b64, iv_b64, aad_json, ct_b64, and 64-hex fetch_auth_sha256_hex",
    );
  }
  if (hasPassword) {
    if (!Number.isSafeInteger(kdfIterations) || kdfIterations < 600_000 || kdfIterations > 2_000_000) {
      throw new ShareHttpError(400, "INVALID_ARGUMENT", "password shares require kdf_iterations in 600000..=2000000");
    }
  } else if (!Number.isSafeInteger(kdfIterations) || kdfIterations < 0 || kdfIterations > 2_000_000) {
    throw new ShareHttpError(400, "INVALID_ARGUMENT", "secret_link shares require non-negative integer kdf_iterations");
  }
  let blobBytes: Uint8Array;
  try {
    blobBytes = b64ToBytes(ctB64);
  } catch {
    throw new ShareHttpError(400, "INVALID_ARGUMENT", "ct_b64 is not valid base64");
  }
  if (blobBytes.byteLength === 0 || blobBytes.byteLength > MAX_BLOB_BYTES) {
    throw new ShareHttpError(413, "PAYLOAD_TOO_LARGE", `share ciphertext exceeds ${MAX_BLOB_BYTES} bytes`);
  }

  return {
    mode,
    hasPassword,
    kdfSaltB64,
    kdfIterations,
    ivB64,
    aadJson,
    fetchAuthSha256Hex,
    blobBytes,
    blobContentType: "application/octet-stream",
    contentSha256,
  };
}

async function destroyPointer(
  registry: StorageRegistry,
  ledger: DurableObjectStub<ShareLedgerDO>,
  ptr: ShareRowPointer,
): Promise<void> {
  // Always delete remote blob FIRST; keep ledger row on failure so retries still know object_key.
  await registry.resolve(ptr.storage_backend).delete(ptr.object_key);
  await ledger.deleteRow(ptr.share_id);
}

async function handleRequest(req: Request, env: Env): Promise<Response> {
  const url = new URL(req.url);
  const parts = url.pathname.split("/").filter(Boolean);

  // Test-only hooks strictly gated by ALLOW_TEST_HOOKS === "1"
  if (env.ALLOW_TEST_HOOKS === "1" && parts[0] === "__test") {
    const ledger = getLedgerStub(env);
    if (req.method === "POST" && parts[1] === "advance-clock") {
      const body = await parseJsonBody(req);
      const nowMs = await ledger.advanceClock(Number(body.delta_ms ?? 0));
      return jsonRes({ ok: true, now_ms: nowMs });
    }
    if (req.method === "POST" && parts[1] === "run-alarm") {
      const res = await ledger.runExpirySweep();
      return jsonRes({ ok: true, ...res });
    }
    if (req.method === "GET" && parts[1] === "inspect") {
      const snap = await ledger.inspect();
      return jsonRes({ ok: true, ...snap });
    }
  }

  // GET /v1/shares/health
  if (req.method === "GET" && url.pathname === "/v1/shares/health") {
    if (!hasPublishAuth(req, env)) return errRes(401, "UNAUTHORIZED", "valid SHARE_PUBLISH_TOKEN required");
    const registry = new StorageRegistry(env);
    const activeShares = await getLedgerStub(env).countRows();
    const out: ShareHealthOut = {
      ok: true,
      default_backend: registry.defaultBackend,
      available_backends: registry.availableBackends(),
      active_shares: activeShares,
    };
    return jsonRes(out, 200);
  }

  // POST /v1/shares -> publish new share (write blob FIRST, then commit metadata in ShareLedgerDO)
  if (req.method === "POST" && url.pathname === "/v1/shares") {
    if (!hasPublishAuth(req, env)) return errRes(401, "UNAUTHORIZED", "valid SHARE_PUBLISH_TOKEN required");
    const body = await parseJsonBody(req);
    const shareId = typeof body.share_id === "string" ? body.share_id : "";
    if (!ID_RE.test(shareId)) {
      return errRes(400, "INVALID_ARGUMENT", "share_id must match /^[A-Za-z0-9_-]{6,64}$/");
    }
    const modeRaw = body.mode ?? "secret_link";
    if (!isShareMode(modeRaw)) {
      return errRes(400, "INVALID_ARGUMENT", "mode must be 'secret_link', 'password', or 'public'");
    }
    const parsed = parseBlobPayload(body, modeRaw);
    const contentSha256 = parsed.contentSha256 || (await sha256Hex(parsed.blobBytes));
    const expiresAtMs = validatePositiveIntOrNull(body.expires_at_ms, "expires_at_ms");
    const maxViews = validatePositiveIntOrNull(body.max_views, "max_views");
    const requestedBackend = validateOptionalStorageBackend(body.storage_backend);

    const registry = new StorageRegistry(env);
    const store = registry.resolve(requestedBackend);
    const objectKey = registry.objectKeyFor(store.backendId, shareId);
    const ledger = getLedgerStub(env);

    // Fail fast before writing blob if duplicate share_id already exists.
    if (await ledger.getRow(shareId)) {
      return errRes(409, "ALREADY_EXISTS", `share '${shareId}' already exists`);
    }

    await store.put(objectKey, parsed.blobBytes, parsed.blobContentType);
    const now = Date.now();
    const manageToken = randomTokenHex(24);
    const manageTokenHash = await sha256Hex(manageToken);

    try {
      const row = await ledger.createShare({
        share_id: shareId,
        mode: parsed.mode,
        has_password: parsed.hasPassword,
        kdf_salt_b64: parsed.kdfSaltB64,
        kdf_iterations: parsed.kdfIterations,
        iv_b64: parsed.ivB64,
        aad_json: parsed.aadJson,
        fetch_auth_sha256_hex: parsed.fetchAuthSha256Hex,
        storage_backend: store.backendId,
        object_key: objectKey,
        content_sha256: contentSha256,
        byte_length: parsed.blobBytes.byteLength,
        revision: Number(body.revision ?? 1) || 1,
        created_at_ms: Number(body.created_at_ms ?? now) || now,
        updated_at_ms: now,
        expires_at_ms: expiresAtMs,
        max_views: maxViews,
        manage_token_sha256_hex: manageTokenHash,
      });
      return jsonRes(
        {
          ok: true,
          share_id: row.share_id,
          public_url: `${url.origin}/s/${row.share_id}`,
          manage_token: manageToken,
          storage_backend: row.storage_backend,
          object_key: row.object_key,
          revision: row.revision,
          updated_at_ms: row.updated_at_ms,
          server_enforced_ttl: true,
        },
        201,
      );
    } catch (err) {
      // Compensate orphaned blob if ledger insert fails.
      try {
        await store.delete(objectKey);
      } catch {
        /* best-effort compensation */
      }
      throw err;
    }
  }

  // DELETE /v1/shares -> Destroy All Shares (strictly requires SHARE_PUBLISH_TOKEN; rejects manage token)
  if (req.method === "DELETE" && url.pathname === "/v1/shares") {
    if (!hasPublishAuth(req, env)) {
      return errRes(401, "UNAUTHORIZED", "SHARE_PUBLISH_TOKEN required to destroy all shares");
    }
    const registry = new StorageRegistry(env);
    const ledger = getLedgerStub(env);
    const allRows = await ledger.listAllRows();
    let destroyedCount = 0;
    const failed: { share_id: string; storage_backend: StorageBackendId; error: string }[] = [];

    for (const ptr of allRows) {
      try {
        await destroyPointer(registry, ledger, ptr);
        destroyedCount += 1;
      } catch (e) {
        failed.push({
          share_id: ptr.share_id,
          storage_backend: ptr.storage_backend,
          error: e instanceof Error ? e.message : String(e),
        });
      }
    }
    const status = failed.length > 0 ? 502 : 200;
    return jsonRes({ ok: failed.length === 0, destroyed_count: destroyedCount, failed }, status);
  }

  // /v1/shares/:id/*
  if (parts[0] === "v1" && parts[1] === "shares" && parts[2] && ID_RE.test(parts[2])) {
    const shareId = parts[2];
    const ledger = getLedgerStub(env);

    // PUT /v1/shares/:id -> Re-sync latest content onto the SAME URL (`revision + 1`)
    if (req.method === "PUT" && parts.length === 3) {
      const existing = await ledger.getRow(shareId);
      if (!existing) return errRes(410, "SHARE_GONE", "share does not exist or was revoked");
      if (!(await hasOwnerOrManageAuth(req, env, existing.manage_token_sha256_hex))) {
        return errRes(401, "UNAUTHORIZED", "valid publish token or X-Share-Manage-Token required");
      }
      if (await ledger.isExpiredNow(shareId)) {
        await destroyPointer(new StorageRegistry(env), ledger, existing);
        return errRes(410, "SHARE_EXPIRED", "share has expired");
      }
      const body = await parseJsonBody(req);
      const modeRaw = body.mode ?? existing.mode;
      if (!isShareMode(modeRaw)) {
        return errRes(400, "INVALID_ARGUMENT", "mode must be 'secret_link', 'password', or 'public'");
      }
      const parsed = parseBlobPayload(body, modeRaw);
      const contentSha256 = parsed.contentSha256 || (await sha256Hex(parsed.blobBytes));
      const requestedBackend = validateOptionalStorageBackend(body.storage_backend);
      const targetBackend = requestedBackend ?? existing.storage_backend;
      const expiresAtMs =
        body.expires_at_ms === undefined
          ? undefined
          : validatePositiveIntOrNull(body.expires_at_ms, "expires_at_ms");
      const maxViews =
        body.max_views === undefined ? undefined : validatePositiveIntOrNull(body.max_views, "max_views");

      const registry = new StorageRegistry(env);
      const targetStore = registry.resolve(targetBackend);
      const targetKey = registry.objectKeyFor(targetStore.backendId, shareId);
      await targetStore.put(targetKey, parsed.blobBytes, parsed.blobContentType);

      const now = Date.now();
      try {
        const { row, previousPointer } = await ledger.updateShare(shareId, {
          mode: parsed.mode,
          has_password: parsed.hasPassword,
          kdf_salt_b64: parsed.kdfSaltB64,
          kdf_iterations: parsed.kdfIterations,
          iv_b64: parsed.ivB64,
          aad_json: parsed.aadJson,
          fetch_auth_sha256_hex: parsed.fetchAuthSha256Hex,
          storage_backend: targetStore.backendId,
          object_key: targetKey,
          content_sha256: contentSha256,
          byte_length: parsed.blobBytes.byteLength,
          revision: body.revision === undefined ? undefined : Number(body.revision),
          updated_at_ms: now,
          expires_at_ms: expiresAtMs,
          max_views: maxViews,
        });
        if (
          previousPointer.storage_backend !== row.storage_backend ||
          previousPointer.object_key !== row.object_key
        ) {
          try {
            await registry.resolve(previousPointer.storage_backend).delete(previousPointer.object_key);
          } catch {
            /* old backend cleanup best-effort after commit */
          }
        }
        return jsonRes({
          ok: true,
          share_id: row.share_id,
          public_url: `${url.origin}/s/${row.share_id}`,
          storage_backend: row.storage_backend,
          object_key: row.object_key,
          revision: row.revision,
          updated_at_ms: row.updated_at_ms,
        });
      } catch (err) {
        if (targetBackend !== existing.storage_backend || targetKey !== existing.object_key) {
          try {
            await targetStore.delete(targetKey);
          } catch {
            /* best-effort compensation */
          }
        }
        throw err;
      }
    }

    // GET /v1/shares/:id/info
    if (req.method === "GET" && parts[3] === "info" && parts.length === 4) {
      const existing = await ledger.getRow(shareId);
      if (!existing) return errRes(410, "SHARE_GONE", "share expired or revoked");
      if (!(await hasOwnerOrManageAuth(req, env, existing.manage_token_sha256_hex))) {
        return errRes(401, "UNAUTHORIZED", "valid publish token or X-Share-Manage-Token required");
      }
      if (await ledger.isExpiredNow(shareId)) {
        await destroyPointer(new StorageRegistry(env), ledger, existing);
        return errRes(410, "SHARE_EXPIRED", "share has expired");
      }
      return jsonRes({
        ok: true,
        share_id: existing.share_id,
        status: "active",
        mode: existing.mode,
        storage_backend: existing.storage_backend,
        object_key: existing.object_key,
        revision: existing.revision,
        views: existing.views,
        max_views: existing.max_views,
        expires_at_ms: existing.expires_at_ms,
        updated_at_ms: existing.updated_at_ms,
      });
    }

    // DELETE /v1/shares/:id -> physically destroy blob FIRST, then delete ledger row
    if (req.method === "DELETE" && parts.length === 3) {
      const existing = await ledger.getRow(shareId);
      if (!existing) {
        if (!hasPublishAuth(req, env) && !(req.headers.get("x-share-manage-token") ?? "").trim()) {
          return errRes(401, "UNAUTHORIZED", "valid publish token or X-Share-Manage-Token required");
        }
        return jsonRes({ ok: true, share_id: shareId, already_gone: true }, 200);
      }
      if (!(await hasOwnerOrManageAuth(req, env, existing.manage_token_sha256_hex))) {
        return errRes(401, "UNAUTHORIZED", "valid publish token or X-Share-Manage-Token required");
      }
      await destroyPointer(new StorageRegistry(env), ledger, existing);
      return jsonRes({
        ok: true,
        share_id: shareId,
        destroyed: true,
        storage_backend: existing.storage_backend,
        object_key: existing.object_key,
      });
    }

    // POST /v1/shares/:id/consume -> public, gated by raw fetch_auth_b64 for encrypted shares
    if (req.method === "POST" && parts[3] === "consume" && parts.length === 4) {
      const body = await parseJsonBody(req);
      const fetchAuthB64 = typeof body.fetch_auth_b64 === "string" ? body.fetch_auth_b64 : "";
      const authRes = await ledger.authorizeConsume(shareId, fetchAuthB64);
      const registry = new StorageRegistry(env);

      if (!authRes.ok) {
        if (authRes.expiredPointer) {
          try {
            await destroyPointer(registry, ledger, authRes.expiredPointer);
          } catch {
            /* leave row for alarm() retry if storage delete transiently failed */
          }
        }
        return errRes(authRes.status, authRes.code, authRes.code.toLowerCase());
      }

      const blob = await registry.resolve(authRes.row.storage_backend).get(authRes.row.object_key);
      if (!blob) {
        await ledger.deleteRow(shareId);
        return errRes(410, "SHARE_GONE", "backing share blob no longer exists");
      }

      if (authRes.exhaustedAfter) {
        try {
          await destroyPointer(registry, ledger, authRes.row);
        } catch {
          /* leave row for alarm()/retry if delete transiently fails */
        }
      }

      if (authRes.row.mode === "public") {
        return jsonRes({
          ok: true,
          public_html: new TextDecoder().decode(blob),
          views: authRes.row.views,
          max_views: authRes.row.max_views,
          revision: authRes.row.revision,
          created_at_ms: authRes.row.created_at_ms,
          updated_at_ms: authRes.row.updated_at_ms,
          expires_at_ms: authRes.row.expires_at_ms,
        });
      }

      return jsonRes({
        ok: true,
        ct_b64: bytesToB64(blob),
        iv_b64: authRes.row.iv_b64,
        aad_json: authRes.row.aad_json,
        views: authRes.row.views,
        max_views: authRes.row.max_views,
        revision: authRes.row.revision,
        created_at_ms: authRes.row.created_at_ms,
        updated_at_ms: authRes.row.updated_at_ms,
        expires_at_ms: authRes.row.expires_at_ms,
      });
    }
  }

  // GET /s/:id -> Plane 1 public viewer shell (safe against IM link-preview bots!)
  if (req.method === "GET" && parts[0] === "s" && parts.length === 2 && ID_RE.test(parts[1])) {
    const shareId = parts[1];
    const ledger = getLedgerStub(env);
    const row = await ledger.getRow(shareId);
    if (!row) return goneResponse(SEC_HEADERS);

    const registry = new StorageRegistry(env);
    if (await ledger.isExpiredNow(shareId)) {
      try {
        await destroyPointer(registry, ledger, row);
      } catch {
        /* alarm() will retry */
      }
      return goneResponse(SEC_HEADERS);
    }

    if (row.max_views !== null && row.views >= row.max_views) {
      try {
        await destroyPointer(registry, ledger, row);
      } catch {
        /* retry later */
      }
      return goneResponse(SEC_HEADERS);
    }

    if (row.mode === "public" && row.max_views === null) {
      const htmlBytes = await registry.resolve(row.storage_backend).get(row.object_key);
      if (!htmlBytes) {
        await ledger.deleteRow(shareId);
        return goneResponse(SEC_HEADERS);
      }
      const upgradedHtml = upgradePublicHtmlForViewer(new TextDecoder().decode(htmlBytes), {
        created_at_ms: row.created_at_ms,
        updated_at_ms: row.updated_at_ms,
        expires_at_ms: row.expires_at_ms,
        revision: row.revision,
      });
      return new Response(upgradedHtml, {
        status: 200,
        headers: {
          "content-type": "text/html; charset=utf-8",
          "content-security-policy": buildPublicHtmlCsp(),
          ...SEC_HEADERS,
        },
      });
    }

    const meta: SharePublicMeta = {
      share_id: row.share_id,
      mode: row.mode,
      has_password: row.has_password,
      kdf_salt_b64: row.kdf_salt_b64,
      kdf_iterations: row.kdf_iterations,
      iv_b64: row.iv_b64,
      aad_json: row.aad_json,
      revision: row.revision,
      created_at_ms: row.created_at_ms,
      updated_at_ms: row.updated_at_ms,
      expires_at_ms: row.expires_at_ms,
      max_views: row.max_views,
      views: row.views,
      consume_endpoint: `/v1/shares/${row.share_id}/consume`,
    };
    const wantsJson =
      (req.headers.get("accept") ?? "").includes("application/json") ||
      url.searchParams.get("meta") === "1";
    if (wantsJson) return jsonRes({ ok: true, ...meta });
    return await renderViewerShellResponse(shareId, meta, SEC_HEADERS);
  }

  return errRes(404, "NOT_FOUND", "route not found");
}

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    try {
      return await handleRequest(req, env);
    } catch (err) {
      if (err instanceof ShareHttpError) {
        return errRes(err.status, err.code, err.message);
      }
      return errRes(500, "INTERNAL_ERROR", err instanceof Error ? err.message : "unexpected error");
    }
  },
};
