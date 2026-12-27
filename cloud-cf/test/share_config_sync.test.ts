import { env, runInDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { SyncJournalDO } from "../src/index";

const b64 = (s: string) => btoa(s);

async function sha256Hex(raw: string): Promise<string> {
  const buf = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(raw));
  return [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

async function bootstrapSpace(stub: DurableObjectStub, token: string, deviceId: string) {
  const res = await stub.fetch("https://relay.test/v1/devices/bootstrap", {
    method: "POST",
    headers: {
      authorization: `Bearer ${env.BOOTSTRAP_TOKEN}`,
      "content-type": "application/json",
    },
    body: JSON.stringify({
      device_name: "DesktopA",
      device_id: deviceId,
      token_sha256_hex: await sha256Hex(token),
    }),
  });
  expect(res.status).toBe(200);
}

async function pairDevice(
  stub: DurableObjectStub,
  adminToken: string,
  name: string,
  scope: "read" | "read+clip",
  tok: string,
) {
  const p = await stub.fetch("https://relay.test/v1/devices", {
    method: "POST",
    headers: { authorization: `Bearer ${adminToken}`, "content-type": "application/json" },
    body: JSON.stringify({
      device_name: name,
      scope,
      token_sha256_hex: await sha256Hex(tok),
      ciphertext_b64: b64(`ticket_${name}`),
    }),
  });
  expect(p.status).toBe(200);
  const addJson = (await p.json()) as { pair_id: string };
  const c = await stub.fetch("https://relay.test/v1/devices/pair-claim", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ pair_id: addJson.pair_id }),
  });
  expect(c.status).toBe(200);
}

describe("share_config key_material E2EE sync isolation & migration", () => {
  it("enforces monotonic gen, keeps keys_digest unchanged, and hides share_config from read/read+clip tokens", async () => {
    const id = env.SYNC_DO.idFromName("share-cfg-iso");
    const stub = env.SYNC_DO.get(id);
    const rwTok = "tok-rw-sc-1";
    const readTok = "tok-read-sc-1";
    const rcTok = "tok-rc-sc-1";

    await bootstrapSpace(stub, rwTok, "dev_sc_rw_0001");
    await pairDevice(stub, rwTok, "PhoneRead", "read", readTok);
    await pairDevice(stub, rwTok, "PhoneRC", "read+clip", rcTok);

    const k0 = (await (
      await stub.fetch("https://relay.test/v1/keys", { headers: { authorization: `Bearer ${rwTok}` } })
    ).json()) as {
      digest: string;
      key_material: { share_config?: unknown };
    };
    expect(k0.key_material.share_config).toBeNull();

    // Push gen 1 from read-write desktop
    const sc1 = b64("opaque-mnsc-v1");
    const r1 = await stub.fetch("https://relay.test/v1/keys", {
      method: "POST",
      headers: { authorization: `Bearer ${rwTok}`, "content-type": "application/json" },
      body: JSON.stringify({ key_material: { share_config: { gen: 1, blob_b64: sc1 } } }),
    });
    expect(r1.status).toBe(200);
    expect(await r1.json()).toMatchObject({ ok: true, key_material_gens: { share_config: 1 } });

    // Read-write sees share_config and keys_digest is untouched
    const k1 = (await (
      await stub.fetch("https://relay.test/v1/keys", { headers: { authorization: `Bearer ${rwTok}` } })
    ).json()) as {
      digest: string;
      key_material: { share_config: { gen: number; blob_b64: string } | null };
    };
    expect(k1.key_material.share_config).toEqual({ gen: 1, blob_b64: sc1 });
    expect(k1.digest).toBe(k0.digest);

    // read & read+clip MUST NOT receive share_config (and cannot POST it)
    for (const tok of [readTok, rcTok]) {
      const kr = (await (
        await stub.fetch("https://relay.test/v1/keys", { headers: { authorization: `Bearer ${tok}` } })
      ).json()) as { key_material: Record<string, unknown> };
      expect("share_config" in kr.key_material).toBe(false);

      const postDeny = await stub.fetch("https://relay.test/v1/keys", {
        method: "POST",
        headers: { authorization: `Bearer ${tok}`, "content-type": "application/json" },
        body: JSON.stringify({ key_material: { share_config: { gen: 2, blob_b64: b64("evil") } } }),
      });
      expect(postDeny.status).toBe(403);
    }

    // Conflict at same gen -> 409 INTEGRITY_ERROR; downgrade -> 409 CAS_MISMATCH
    const rConflict = await stub.fetch("https://relay.test/v1/keys", {
      method: "POST",
      headers: { authorization: `Bearer ${rwTok}`, "content-type": "application/json" },
      body: JSON.stringify({ key_material: { share_config: { gen: 1, blob_b64: b64("different") } } }),
    });
    expect(rConflict.status).toBe(409);

    const r2 = await stub.fetch("https://relay.test/v1/keys", {
      method: "POST",
      headers: { authorization: `Bearer ${rwTok}`, "content-type": "application/json" },
      body: JSON.stringify({ key_material: { share_config: { gen: 2, blob_b64: b64("opaque-mnsc-v2") } } }),
    });
    expect(r2.status).toBe(200);

    const rDown = await stub.fetch("https://relay.test/v1/keys", {
      method: "POST",
      headers: { authorization: `Bearer ${rwTok}`, "content-type": "application/json" },
      body: JSON.stringify({ key_material: { share_config: { gen: 1, blob_b64: sc1 } } }),
    });
    expect(rDown.status).toBe(409);
  });

  it("migrates existing M4 key_material CHECK constraint to allow share_config idempotently", async () => {
    const id = env.SYNC_DO.idFromName("share-cfg-mig");
    const stub = env.SYNC_DO.get(id);
    const rwTok = "tok-rw-sc-mig";
    await bootstrapSpace(stub, rwTok, "dev_sc_mig_001");

    await runInDurableObject(stub, (inst, state) => {
      const sql = state.storage.sql;
      sql.exec(`DROP TABLE key_material;
        CREATE TABLE key_material (kind TEXT PRIMARY KEY CHECK (kind IN ('keyring', 'vault_header', 'clip_key')), gen INTEGER NOT NULL, blob BLOB NOT NULL, updated_at_ms INTEGER NOT NULL);
        INSERT INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('keyring', 2, X'AA', 100), ('clip_key', 1, X'BB', 200);`);
      (inst as SyncJournalDO).runInitSchemaForTest();
      (inst as SyncJournalDO).runInitSchemaForTest();
    });

    const post = await stub.fetch("https://relay.test/v1/keys", {
      method: "POST",
      headers: { authorization: `Bearer ${rwTok}`, "content-type": "application/json" },
      body: JSON.stringify({ key_material: { share_config: { gen: 1, blob_b64: b64("migrated") } } }),
    });
    expect(post.status).toBe(200);

    const keys = (await (
      await stub.fetch("https://relay.test/v1/keys", { headers: { authorization: `Bearer ${rwTok}` } })
    ).json()) as {
      key_material: {
        keyring: { gen: number };
        clip_key: { gen: number };
        share_config: { gen: number };
      };
    };
    expect(keys.key_material.keyring.gen).toBe(2);
    expect(keys.key_material.clip_key.gen).toBe(1);
    expect(keys.key_material.share_config.gen).toBe(1);
  });
});
