import { env, SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { bytesToB64, sha256Hex } from "../src/types";
import { decryptSharePayloadWebCrypto, deriveShareKeysWebCrypto } from "../src/viewer";

const PUBLISH_AUTH = {
  authorization: "Bearer test-share-publish-secret-token",
  "content-type": "application/json",
};

function toB64u(bytes: Uint8Array): string {
  return bytesToB64(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

async function sealTestEnvelope(params: {
  title: string;
  body: string;
  masterKeyB64u: string;
  hasPassword: boolean;
  password: string;
  revision: number;
  iterations?: number;
}) {
  const salt = crypto.getRandomValues(new Uint8Array(16));
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const iterations = params.hasPassword ? (params.iterations ?? 600_000) : 0;
  const saltB64 = bytesToB64(salt);
  const ivB64 = bytesToB64(iv);
  const { dekBits, fetchAuthB64 } = await deriveShareKeysWebCrypto(
    params.masterKeyB64u,
    saltB64,
    params.hasPassword,
    params.password,
    iterations,
  );
  const fetchAuthHash = await sha256Hex(
    Uint8Array.from(atob(fetchAuthB64), (c) => c.charCodeAt(0)),
  );
  const aadJson = JSON.stringify({
    aad: "mynote-share:v1",
    revision: params.revision,
    mode: params.hasPassword ? "password" : "secret_link",
    v: 1,
  });
  const aesKey = await crypto.subtle.importKey("raw", dekBits, { name: "AES-GCM" }, false, ["encrypt"]);
  const plain = new TextEncoder().encode(
    JSON.stringify({ v: 1, title: params.title, lang: "markdown", inner_html: `<p>${params.body}</p>` }),
  );
  const ctBuf = await crypto.subtle.encrypt(
    { name: "AES-GCM", iv, additionalData: new TextEncoder().encode(aadJson), tagLength: 128 },
    aesKey,
    plain,
  );
  return {
    saltB64,
    ivB64,
    aadJson,
    ctB64: bytesToB64(new Uint8Array(ctBuf)),
    iterations,
    fetchAuthB64,
    fetchAuthHash,
  };
}

describe("cloud-share 3-plane lifecycle (workerd)", () => {
  it("publishes, renders 0-view shell, decrypts, re-syncs same URL (rev 2), and physically destroys R2 blob", async () => {
    const shareId = "01JSHARE000000000000000001";
    const masterKey = toB64u(crypto.getRandomValues(new Uint8Array(32)));
    const env1 = await sealTestEnvelope({
      title: "Architecture Note",
      body: "Initial snapshot v1",
      masterKeyB64u: masterKey,
      hasPassword: false,
      password: "",
      revision: 1,
    });

    const createResp = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "POST",
      headers: PUBLISH_AUTH,
      body: JSON.stringify({
        share_id: shareId,
        mode: "secret_link",
        has_password: false,
        kdf_salt_b64: env1.saltB64,
        kdf_iterations: env1.iterations,
        iv_b64: env1.ivB64,
        aad_json: env1.aadJson,
        ct_b64: env1.ctB64,
        fetch_auth_sha256_hex: env1.fetchAuthHash,
        revision: 1,
        expires_at_ms: Date.now() + 3_600_000,
      }),
    });
    expect(createResp.status).toBe(201);
    const created = (await createResp.json()) as {
      ok: boolean;
      share_id: string;
      public_url: string;
      manage_token: string;
      storage_backend: string;
      object_key: string;
      revision: number;
    };
    expect(created.ok).toBe(true);
    expect(created.storage_backend).toBe("cf_r2");
    expect(created.public_url).toBe(`https://share.example.test/s/${shareId}`);
    expect(created.revision).toBe(1);

    // R2 holds the encrypted blob.
    expect(await env.SHARE_BUCKET!.get(created.object_key)).not.toBeNull();

    // GET /s/:id returns SHA-256 CSP viewer shell and does NOT consume views.
    const viewResp = await SELF.fetch(created.public_url);
    expect(viewResp.status).toBe(200);
    const csp = viewResp.headers.get("content-security-policy") ?? "";
    expect(csp).toContain("script-src 'sha256-");
    expect(csp).toContain("frame-ancestors 'none'");
    expect(viewResp.headers.get("x-frame-options")).toBe("DENY");
    expect(viewResp.headers.get("referrer-policy")).toBe("no-referrer");

    const infoBefore = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}/info`, {
      headers: { "x-share-manage-token": created.manage_token },
    });
    expect(infoBefore.status).toBe(200);
    expect(((await infoBefore.json()) as { views: number }).views).toBe(0);

    // Consume v1 & decrypt with WebCrypto using the original #k= key.
    const consume1 = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}/consume`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ fetch_auth_b64: env1.fetchAuthB64 }),
    });
    expect(consume1.status).toBe(200);
    const c1 = (await consume1.json()) as { ct_b64: string; iv_b64: string; aad_json: string; views: number; revision: number };
    expect(c1.views).toBe(1);
    expect(c1.revision).toBe(1);
    const k1 = await deriveShareKeysWebCrypto(masterKey, env1.saltB64, false, "", env1.iterations);
    const p1 = await decryptSharePayloadWebCrypto(k1.dekBits, c1.iv_b64, c1.aad_json, c1.ct_b64);
    expect(p1.inner_html).toContain("Initial snapshot v1");

    // Re-sync v2 onto the SAME URL with fresh IV & salt while preserving masterKey.
    const env2 = await sealTestEnvelope({
      title: "Architecture Note",
      body: "Updated snapshot v2",
      masterKeyB64u: masterKey,
      hasPassword: false,
      password: "",
      revision: 2,
    });
    expect(env2.ivB64).not.toBe(env1.ivB64);
    const syncResp = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}`, {
      method: "PUT",
      headers: {
        "content-type": "application/json",
        "x-share-manage-token": created.manage_token,
      },
      body: JSON.stringify({
        mode: "secret_link",
        has_password: false,
        kdf_salt_b64: env2.saltB64,
        kdf_iterations: env2.iterations,
        iv_b64: env2.ivB64,
        aad_json: env2.aadJson,
        ct_b64: env2.ctB64,
        fetch_auth_sha256_hex: env2.fetchAuthHash,
        revision: 2,
      }),
    });
    expect(syncResp.status).toBe(200);
    const synced = (await syncResp.json()) as { revision: number; public_url: string };
    expect(synced.revision).toBe(2);
    expect(synced.public_url).toBe(created.public_url);

    const consume2 = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}/consume`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ fetch_auth_b64: env2.fetchAuthB64 }),
    });
    expect(consume2.status).toBe(200);
    const c2 = (await consume2.json()) as { ct_b64: string; iv_b64: string; aad_json: string; revision: number };
    expect(c2.revision).toBe(2);
    const k2 = await deriveShareKeysWebCrypto(masterKey, env2.saltB64, false, "", env2.iterations);
    const p2 = await decryptSharePayloadWebCrypto(k2.dekBits, c2.iv_b64, c2.aad_json, c2.ct_b64);
    expect(p2.inner_html).toContain("Updated snapshot v2");

    // Single revoke physically deletes R2 blob and returns 410 Gone on public URL.
    const delResp = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}`, {
      method: "DELETE",
      headers: { "x-share-manage-token": created.manage_token },
    });
    expect(delResp.status).toBe(200);
    expect(await env.SHARE_BUCKET!.get(created.object_key)).toBeNull();
    const afterView = await SELF.fetch(created.public_url);
    expect(afterView.status).toBe(410);
  });

  it("destroys all shares and clears every R2 blob and DO row on DELETE /v1/shares", async () => {
    const keys: string[] = [];
    for (const suffix of ["A1", "A2"]) {
      const shareId = `01JSHAREDESTROYALL000000${suffix}`;
      const resp = await SELF.fetch("https://share.example.test/v1/shares", {
        method: "POST",
        headers: PUBLISH_AUTH,
        body: JSON.stringify({
          share_id: shareId,
          mode: "public",
          public_html: `<article>public-${suffix}</article>`,
        }),
      });
      expect(resp.status).toBe(201);
      const data = (await resp.json()) as { object_key: string };
      keys.push(data.object_key);
      expect(await env.SHARE_BUCKET!.get(data.object_key)).not.toBeNull();
    }

    const destroyResp = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "DELETE",
      headers: PUBLISH_AUTH,
    });
    expect(destroyResp.status).toBe(200);
    const destroyed = (await destroyResp.json()) as { ok: boolean; destroyed_count: number; failed: unknown[] };
    expect(destroyed.ok).toBe(true);
    expect(destroyed.destroyed_count).toBeGreaterThanOrEqual(2);
    expect(destroyed.failed).toEqual([]);

    for (const k of keys) {
      expect(await env.SHARE_BUCKET!.get(k)).toBeNull();
    }
    const inspectResp = await SELF.fetch("https://share.example.test/__test/inspect");
    const snap = (await inspectResp.json()) as { rowCount: number; columns: string[] };
    expect(snap.rowCount).toBe(0);
    expect(snap.columns).not.toContain("ct_b64");
    expect(snap.columns).not.toContain("public_html");
  });

  it("accepts and decrypts a real Rust-compiled secret_link payload (kdf_iterations=0)", async () => {
    const rustVector = {"fragment_key_b64u": "LzP7_Pnrq4HiCM3rXzK-c9_xkDsI0MKf5-h3CiX_BLo", "payload": {"aad_json": "{\"aad\":\"mynote-share:v1\",\"created_at_ms\":1798338354297,\"expires_at_ms\":1798943154297,\"lang\":\"markdown\",\"mode\":\"secret_link\",\"revision\":1,\"v\":1}", "content_sha256": "55cbb99f28fe91bdee0156c1d76c1e343338a8a63835fe9f0730123789a91f03", "created_at_ms": 1798338354297, "ct_b64": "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", "expires_at_ms": 1798943154297, "fetch_auth_sha256_hex": "e6d1f30821b39330da1c07ce0c43aa70a5b67df07be2f09dc81e76e9fc4e945d", "has_password": false, "iv_b64": "ZyGpHeFeGfl6VJKp", "kdf_iterations": 0, "kdf_salt_b64": "603pNakeSmLpemiVxctOuQ==", "max_views": null, "mode": "secret_link", "public_html": null, "revision": 1, "share_id": "01MATN373S51Y10YYM4HEKK4D9"}};
    const createResp = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "POST",
      headers: PUBLISH_AUTH,
      body: JSON.stringify(rustVector.payload),
    });
    expect(createResp.status).toBe(201);
    const created = (await createResp.json()) as { share_id: string; object_key: string };
    expect(created.share_id).toBe(rustVector.payload.share_id);

    const k = await deriveShareKeysWebCrypto(
      rustVector.fragment_key_b64u,
      rustVector.payload.kdf_salt_b64,
      false,
      "",
      0,
    );
    const consumeResp = await SELF.fetch(`https://share.example.test/v1/shares/${created.share_id}/consume`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ fetch_auth_b64: k.fetchAuthB64 }),
    });
    expect(consumeResp.status).toBe(200);
    const consumed = (await consumeResp.json()) as { ct_b64: string; iv_b64: string; aad_json: string };
    const opened = await decryptSharePayloadWebCrypto(k.dekBits, consumed.iv_b64, consumed.aad_json, consumed.ct_b64);
    expect(opened.raw_md).toContain("Cross-runtime vector OK!");

    await SELF.fetch(`https://share.example.test/v1/shares/${created.share_id}`, {
      method: "DELETE",
      headers: PUBLISH_AUTH,
    });
    expect(await env.SHARE_BUCKET!.get(created.object_key)).toBeNull();
  });
});
