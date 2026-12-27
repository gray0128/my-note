import { env, SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { bytesToB64, sha256Hex } from "../src/types";

const PUBLISH_AUTH = {
  authorization: "Bearer test-share-publish-secret-token",
  "content-type": "application/json",
};

describe("cloud-share security invariants (workerd)", () => {
  it("enforces auth, rejects manage token on destroy-all, rate-limits brute force, and burns after read", async () => {
    // Unauthorized requests fail with 401.
    expect((await SELF.fetch("https://share.example.test/v1/shares/health")).status).toBe(401);
    expect(
      (await SELF.fetch("https://share.example.test/v1/shares", { method: "DELETE" })).status,
    ).toBe(401);

    // Create a password-protected share with max_views=1.
    const shareId = "01JSHARESEC000000000000001";
    const rightAuthBytes = crypto.getRandomValues(new Uint8Array(32));
    const rightAuthB64 = bytesToB64(rightAuthBytes);
    const rightAuthHash = await sha256Hex(rightAuthBytes);
    const wrongAuthB64 = bytesToB64(new Uint8Array(32));

    const createResp = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "POST",
      headers: PUBLISH_AUTH,
      body: JSON.stringify({
        share_id: shareId,
        mode: "password",
        has_password: true,
        kdf_salt_b64: bytesToB64(crypto.getRandomValues(new Uint8Array(16))),
        kdf_iterations: 600_000,
        iv_b64: bytesToB64(crypto.getRandomValues(new Uint8Array(12))),
        aad_json: JSON.stringify({ v: 1 }),
        ct_b64: bytesToB64(new TextEncoder().encode("ciphertext-bytes")),
        fetch_auth_sha256_hex: rightAuthHash,
        max_views: 1,
      }),
    });
    expect(createResp.status).toBe(201);
    const created = (await createResp.json()) as { manage_token: string; object_key: string };

    // Single-share manage token MUST be rejected for DELETE /v1/shares (destroy-all).
    const badDestroyAll = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "DELETE",
      headers: { "x-share-manage-token": created.manage_token },
    });
    expect(badDestroyAll.status).toBe(401);

    // Replaying raw stored SHA-256 verifier MUST fail (server expects raw fetch_auth_b64).
    const replayHashResp = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}/consume`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ fetch_auth_b64: rightAuthHash }),
    });
    expect(replayHashResp.status).toBe(403);

    // Remaining wrong attempts lock out at 429 after 10 failures.
    for (let i = 1; i < 10; i++) {
      const r = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}/consume`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ fetch_auth_b64: wrongAuthB64 }),
      });
      expect(r.status).toBe(403);
    }
    const lockedResp = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}/consume`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ fetch_auth_b64: rightAuthB64 }),
    });
    expect(lockedResp.status).toBe(429);

    // Cleanup via DELETE /v1/shares/:id -> physically gone.
    await SELF.fetch(`https://share.example.test/v1/shares/${shareId}`, {
      method: "DELETE",
      headers: PUBLISH_AUTH,
    });
    expect(await env.SHARE_BUCKET!.get(created.object_key)).toBeNull();

    // Burn-after-reading (max_views = 1) deletes R2 blob immediately after 1st consume.
    const burnId = "01JSHAREBURN00000000000001";
    const burnCreate = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "POST",
      headers: PUBLISH_AUTH,
      body: JSON.stringify({
        share_id: burnId,
        mode: "public",
        public_html: "<p>one-time-note</p>",
        max_views: 1,
      }),
    });
    expect(burnCreate.status).toBe(201);
    const burnMeta = (await burnCreate.json()) as { object_key: string };

    // GET /s/:id renders anti-prefetch shell, does NOT burn the view.
    const shellResp = await SELF.fetch(`https://share.example.test/s/${burnId}`);
    expect(shellResp.status).toBe(200);
    expect(await shellResp.text()).toContain("Burn-after-reading");
    expect(await env.SHARE_BUCKET!.get(burnMeta.object_key)).not.toBeNull();

    // 1st consume succeeds and destroys the R2 object.
    const burn1 = await SELF.fetch(`https://share.example.test/v1/shares/${burnId}/consume`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({}),
    });
    expect(burn1.status).toBe(200);
    expect(await env.SHARE_BUCKET!.get(burnMeta.object_key)).toBeNull();

    // 2nd consume / GET returns 410.
    expect((await SELF.fetch(`https://share.example.test/s/${burnId}`)).status).toBe(410);
  });

  it("TTL alarm physically destroys expired R2 blobs and clears idle DO alarm", async () => {
    const expId = "01JSHAREEXP000000000000001";
    const createResp = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "POST",
      headers: PUBLISH_AUTH,
      body: JSON.stringify({
        share_id: expId,
        mode: "public",
        public_html: "<p>expires soon</p>",
        expires_at_ms: Date.now() + 60_000,
      }),
    });
    expect(createResp.status).toBe(201);
    const created = (await createResp.json()) as { object_key: string };
    expect(await env.SHARE_BUCKET!.get(created.object_key)).not.toBeNull();

    // Advance DO clock past TTL and invoke alarm sweep.
    await SELF.fetch("https://share.example.test/__test/advance-clock", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ delta_ms: 120_000 }),
    });
    const sweepResp = await SELF.fetch("https://share.example.test/__test/run-alarm", {
      method: "POST",
    });
    const sweep = (await sweepResp.json()) as { purged: number; failed: string[] };
    expect(sweep.purged).toBeGreaterThanOrEqual(1);
    expect(sweep.failed).toEqual([]);
    expect(await env.SHARE_BUCKET!.get(created.object_key)).toBeNull();

    const inspect = (await (await SELF.fetch("https://share.example.test/__test/inspect")).json()) as {
      rowCount: number;
      alarmAtMs: number | null;
    };
    expect(inspect.rowCount).toBe(0);
    expect(inspect.alarmAtMs).toBeNull();
  });
});
