import { env, runInDurableObject } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { SyncJournalDO } from "../src/index";

const b64 = (s: string) => btoa(s);

async function sha256Hex(raw: string): Promise<string> {
  const buf = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(raw));
  return [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

describe("share_config cold-boot migration (bootProbe)", () => {
  it("rebuilds legacy 3-kind key_material CHECK constraint on cold boot for already-initialized spaces", async () => {
    const id = env.SYNC_DO.idFromName("share-cfg-cold-boot");
    const stub = env.SYNC_DO.get(id);
    const rwTok = "tok-rw-cold-boot-1";

    const boot = await stub.fetch("https://relay.test/v1/devices/bootstrap", {
      method: "POST",
      headers: {
        authorization: `Bearer ${env.BOOTSTRAP_TOKEN}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({
        device_name: "DesktopA",
        device_id: "dev_cold_boot_01",
        token_sha256_hex: await sha256Hex(rwTok),
      }),
    });
    expect(boot.status).toBe(200);

    await runInDurableObject(stub, async (inst, state) => {
      const sql = state.storage.sql;
      sql.exec(`DROP TABLE key_material;
        CREATE TABLE key_material (kind TEXT PRIMARY KEY CHECK (kind IN ('keyring', 'vault_header', 'clip_key')), gen INTEGER NOT NULL, blob BLOB NOT NULL, updated_at_ms INTEGER NOT NULL);
        INSERT INTO key_material (kind, gen, blob, updated_at_ms) VALUES ('keyring', 3, X'AA', 100), ('clip_key', 2, X'BB', 200);`);
      await (inst as SyncJournalDO).simulateColdRestartForTest();
    });

    const post = await stub.fetch("https://relay.test/v1/keys", {
      method: "POST",
      headers: { authorization: `Bearer ${rwTok}`, "content-type": "application/json" },
      body: JSON.stringify({ key_material: { share_config: { gen: 1, blob_b64: b64("cold-boot-mnsc") } } }),
    });
    expect(post.status).toBe(200);
    expect(await post.json()).toMatchObject({ ok: true, key_material_gens: { share_config: 1 } });

    const keys = (await (
      await stub.fetch("https://relay.test/v1/keys", { headers: { authorization: `Bearer ${rwTok}` } })
    ).json()) as {
      key_material: {
        keyring: { gen: number };
        clip_key: { gen: number };
        share_config: { gen: number; blob_b64: string };
      };
    };
    expect(keys.key_material.keyring.gen).toBe(3);
    expect(keys.key_material.clip_key.gen).toBe(2);
    expect(keys.key_material.share_config).toEqual({ gen: 1, blob_b64: b64("cold-boot-mnsc") });
  });
});
