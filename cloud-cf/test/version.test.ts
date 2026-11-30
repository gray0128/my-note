import { env, SELF, runInDurableObject } from "cloudflare:test";
import { describe, it, expect, vi } from "vitest";
import workerDefault, { getEdgeDoDispatchCount, resetEdgeDoDispatchCount, type SyncJournalDO } from "../src/index";
import { cmpSemver, mintSpaceId, parseSemver } from "../src/space";
import { sha256Hex } from "../src/wire";

const b64 = (s: string): string => btoa(s);

function randomHex(byteLen: number): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(byteLen)), (b) => b.toString(16).padStart(2, "0")).join("");
}

describe("D13 Edge Client Version Negotiation, 426 Hard Gate & Header Piggyback", () => {
  it("parses and compares SemVer 2.0.0 strings per D13 Section 1 without throwing", () => {
    expect(parseSemver("0.1.0")).toEqual({ major: 0, minor: 1, patch: 0, prerelease: [], version: "0.1.0" });
    expect(parseSemver("  v0.6.0  ")).toEqual({ major: 0, minor: 6, patch: 0, prerelease: [], version: "0.6.0" });
    expect(parseSemver("v1.2.3-rc.1+20261130.sha")).toEqual({
      major: 1,
      minor: 2,
      patch: 3,
      prerelease: ["rc", "1"],
      version: "1.2.3-rc.1+20261130.sha",
    });

    for (const bad of [
      null,
      undefined,
      42,
      "",
      "   ",
      "1.2",
      "1.2.3.4",
      "01.2.3",
      "1.02.3",
      "1.2.03",
      "V0.6.0",
      "0.6.0-",
      "0.6.0+",
      "999999999999999999999.0.0",
    ]) {
      expect(parseSemver(bad)).toBeNull();
    }

    const cmp = (a: string, b: string): -1 | 0 | 1 => cmpSemver(parseSemver(a)!, parseSemver(b)!);
    expect(cmp("0.1.0", "0.1.0")).toBe(0);
    expect(cmp("v0.6.0+build.1", "0.6.0+build.2")).toBe(0);
    expect(cmp("0.10.0", "0.2.0")).toBe(1);
    expect(cmp("0.6.0", "0.6.0-rc.1")).toBe(1);
    expect(cmp("0.6.0-rc.1", "0.6.0")).toBe(-1);
    expect(cmp("0.6.0-rc.2", "0.6.0-rc.10")).toBe(-1);
    expect(cmp("0.6.0-2", "0.6.0-alpha")).toBe(-1);
    expect(cmp("0.6.0-BETA", "0.6.0-alpha")).toBe(-1);
    expect(cmp("0.6.0-rc.1", "0.6.0-rc.1.0")).toBe(-1);
  });

  it("rejects outdated and malformed x-mynote-client-version at edge with 426 and 0 DO wakeups", async () => {
    const freshSpaceId = await mintSpaceId(env.SPACE_MASTER_SECRET!);
    const spaceTok = `mnt_${freshSpaceId}_${randomHex(32)}`;
    const customEnv = { ...env, MIN_CLIENT_VERSION: "0.6.0", LATEST_CLIENT_VERSION: "0.7.2" };

    resetEdgeDoDispatchCount();
    for (const badVer of ["0.0.9", "0.5.9", "0.6.0-rc.1", "", "   ", "not-a-semver", "01.6.0"]) {
      const res = await workerDefault.fetch(
        new Request("https://relay.test/v1/sync/pull?since=0", {
          headers: {
            authorization: `Bearer ${spaceTok}`,
            "X-MyNote-Client-Version": badVer,
          },
        }),
        customEnv,
      );
      expect(res.status).toBe(426);
      expect(res.headers.get("x-mynote-min-version")).toBe("0.6.0");
      expect(res.headers.get("x-mynote-latest-version")).toBe("0.7.2");
      const body = (await res.json()) as {
        ok: boolean;
        error: { code: string; retryable: boolean; details: Record<string, unknown> };
      };
      expect(body.ok).toBe(false);
      expect(body.error.code).toBe("CLIENT_UPGRADE_REQUIRED");
      expect(body.error.retryable).toBe(false);
      expect(body.error.details).toEqual({
        client_version: badVer.trim(),
        min_version: "0.6.0",
        latest_version: "0.7.2",
      });
    }

    // Also reject bootstrap/create/push before reading body or checking BOOTSTRAP_TOKEN
    const bootReject = await workerDefault.fetch(
      new Request("https://relay.test/v1/devices/bootstrap", {
        method: "POST",
        headers: {
          authorization: "Bearer wrong-bootstrap-token",
          "content-type": "application/json",
          "x-mynote-client-version": "0.5.0",
        },
        body: "{malformed-json-never-parsed",
      }),
      customEnv,
    );
    expect(bootReject.status).toBe(426);
    expect(getEdgeDoDispatchCount()).toBe(0);

    // End-to-end SELF.fetch against default wrangler.jsonc vars
    const selfReject = await SELF.fetch("https://relay.test/v1/sync/pull?since=0", {
      headers: {
        authorization: `Bearer ${spaceTok}`,
        "x-mynote-client-version": "0.0.9",
      },
    });
    expect(selfReject.status).toBe(426);
    expect(selfReject.headers.get("x-mynote-min-version")).toBe(env.MIN_CLIENT_VERSION);
    expect(selfReject.headers.get("x-mynote-latest-version")).toBe(env.LATEST_CLIENT_VERSION);
    expect(await selfReject.json()).toMatchObject({
      ok: false,
      error: {
        code: "CLIENT_UPGRADE_REQUIRED",
        retryable: false,
        details: { client_version: "0.0.9", min_version: env.MIN_CLIENT_VERSION, latest_version: env.LATEST_CLIENT_VERSION },
      },
    });

    // Target invited space DO remained completely untouched (0 tables, null alarm)
    const stub = env.SYNC_DO.get(env.SYNC_DO.idFromName(freshSpaceId));
    const inspect = await runInDurableObject(stub, (inst) => (inst as SyncJournalDO).inspectDoStateForTest());
    expect(inspect.initialized).toBe(false);
    expect(inspect.userTables).toBe(0);
    expect(inspect.alarmAtMs).toBeNull();
  });

  it("allows headerless /v1/* requests when MIN_CLIENT_VERSION <= 0.6.0 and rejects with 426 (0 DO wake) when > 0.6.0", async () => {
    const tok = `mnt_${randomHex(32)}`;
    const tokHash = await sha256Hex(tok);

    const bootRes = await workerDefault.fetch(
      new Request("https://relay.test/v1/devices/bootstrap", {
        method: "POST",
        headers: {
          authorization: `Bearer ${env.BOOTSTRAP_TOKEN}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({ device_name: "Legacy Headerless Mac", token_sha256_hex: tokHash }),
      }),
      { ...env, MIN_CLIENT_VERSION: "0.6.0", LATEST_CLIENT_VERSION: "0.6.0" },
    );
    expect(bootRes.status).toBe(200);
    expect(bootRes.headers.get("x-mynote-min-version")).toBe("0.6.0");
    expect(bootRes.headers.get("x-mynote-latest-version")).toBe("0.6.0");

    // Headerless allowed when MIN_CLIENT_VERSION is unset or "0.6.0"
    for (const minCfg of [undefined, "0.1.0", "0.6.0-rc.1", "0.6.0"] as const) {
      const okRes = await workerDefault.fetch(
        new Request("https://relay.test/v1/sync/pull?since=0", {
          headers: { authorization: `Bearer ${tok}` },
        }),
        { ...env, MIN_CLIENT_VERSION: minCfg, LATEST_CLIENT_VERSION: "0.7.0" },
      );
      expect(okRes.status).toBe(200);
      expect(okRes.headers.get("x-mynote-latest-version")).toBe("0.7.0");
      if (minCfg) expect(okRes.headers.get("x-mynote-min-version")).toBe(minCfg);
      else expect(okRes.headers.get("x-mynote-min-version")).toBeNull();
    }

    // Headerless rejected with 426 and 0 DO dispatches when MIN_CLIENT_VERSION > 0.6.0
    resetEdgeDoDispatchCount();
    const gatedRes = await workerDefault.fetch(
      new Request("https://relay.test/v1/sync/pull?since=0", {
        headers: { authorization: `Bearer ${tok}` },
      }),
      { ...env, MIN_CLIENT_VERSION: "0.7.0", LATEST_CLIENT_VERSION: "0.7.1" },
    );
    expect(gatedRes.status).toBe(426);
    expect(getEdgeDoDispatchCount()).toBe(0);
    expect(gatedRes.headers.get("x-mynote-min-version")).toBe("0.7.0");
    expect(gatedRes.headers.get("x-mynote-latest-version")).toBe("0.7.1");
    expect(await gatedRes.json()).toMatchObject({
      ok: false,
      error: {
        code: "CLIENT_UPGRADE_REQUIRED",
        retryable: false,
        details: { client_version: null, min_version: "0.7.0", latest_version: "0.7.1" },
      },
    });
  });

  it("piggybacks version headers on valid >= MIN_CLIENT_VERSION responses and preserves 101 WebSocket Hibernation while gating outdated WS clients", async () => {
    const macTok = `mnt_${randomHex(32)}`;
    const phoneTok = `mnt_${randomHex(32)}`;

    const bootRes = await SELF.fetch("https://relay.test/v1/devices/bootstrap", {
      method: "POST",
      headers: {
        authorization: `Bearer ${env.BOOTSTRAP_TOKEN}`,
        "content-type": "application/json",
        "x-mynote-client-version": "0.6.0",
      },
      body: JSON.stringify({
        device_name: "D13 Mac",
        token_sha256_hex: await sha256Hex(macTok),
      }),
    });
    expect(bootRes.status).toBe(200);
    expect(bootRes.headers.get("x-mynote-min-version")).toBe(env.MIN_CLIENT_VERSION);
    expect(bootRes.headers.get("x-mynote-latest-version")).toBe(env.LATEST_CLIENT_VERSION);
    const boot = (await bootRes.json()) as { epoch: string };

    const addRes = await SELF.fetch("https://relay.test/v1/devices", {
      method: "POST",
      headers: {
        authorization: `Bearer ${macTok}`,
        "content-type": "application/json",
        "x-mynote-client-version": "v0.6.0",
      },
      body: JSON.stringify({
        device_name: "D13 Phone",
        scope: "read",
        token_sha256_hex: await sha256Hex(phoneTok),
        ciphertext_b64: b64("MNPR_d13_ticket"),
      }),
    });
    expect(addRes.status).toBe(200);
    expect(addRes.headers.get("x-mynote-min-version")).toBe(env.MIN_CLIENT_VERSION);
    expect(addRes.headers.get("x-mynote-latest-version")).toBe(env.LATEST_CLIENT_VERSION);
    const { pair_id } = (await addRes.json()) as { pair_id: string };

    const claimRes = await SELF.fetch("https://relay.test/v1/devices/pair-claim", {
      method: "POST",
      headers: { "content-type": "application/json", "x-mynote-client-version": "0.6.0" },
      body: JSON.stringify({ pair_id }),
    });
    expect(claimRes.status).toBe(200);
    expect(claimRes.headers.get("x-mynote-min-version")).toBe(env.MIN_CLIENT_VERSION);
    expect(claimRes.headers.get("x-mynote-latest-version")).toBe(env.LATEST_CLIENT_VERSION);

    // Outdated WS upgrade is rejected at edge with 426 and 0 DO dispatches
    resetEdgeDoDispatchCount();
    const badWs = await workerDefault.fetch(
      new Request("https://relay.test/v1/sync/ws", {
        headers: {
          upgrade: "websocket",
          "sec-websocket-protocol": `mynote-v1, bearer.${phoneTok}`,
          "x-mynote-client-version": "0.5.9",
        },
      }),
      { ...env, MIN_CLIENT_VERSION: "0.6.0", LATEST_CLIENT_VERSION: "0.7.0" },
    );
    expect(badWs.status).toBe(426);
    expect(getEdgeDoDispatchCount()).toBe(0);
    expect(badWs.headers.get("x-mynote-min-version")).toBe("0.6.0");
    expect(badWs.headers.get("x-mynote-latest-version")).toBe("0.7.0");

    // Headerless WS upgrade is also rejected at edge with 426 when MIN_CLIENT_VERSION > 0.6.0
    resetEdgeDoDispatchCount();
    const headerlessWs = await workerDefault.fetch(
      new Request("https://relay.test/v1/sync/ws", {
        headers: {
          upgrade: "websocket",
          "sec-websocket-protocol": `mynote-v1, bearer.${phoneTok}`,
        },
      }),
      { ...env, MIN_CLIENT_VERSION: "0.7.0", LATEST_CLIENT_VERSION: "0.7.0" },
    );
    expect(headerlessWs.status).toBe(426);
    expect(getEdgeDoDispatchCount()).toBe(0);

    // Valid WS upgrade returns raw 101 without wrapping, preserving Hibernation ping/pong & wake broadcast
    const wsRes = await SELF.fetch("https://relay.test/v1/sync/ws", {
      headers: {
        upgrade: "websocket",
        "sec-websocket-protocol": `mynote-v1, bearer.${phoneTok}`,
        "x-mynote-client-version": "0.6.0",
      },
    });
    expect(wsRes.status).toBe(101);
    expect(wsRes.headers.get("sec-websocket-protocol")).toBe("mynote-v1");
    expect(wsRes.webSocket).toBeDefined();
    const ws = wsRes.webSocket!;
    ws.accept();
    const frames: string[] = [];
    ws.addEventListener("message", (ev) => { frames.push(String(ev.data)); });

    ws.send("ping");
    await vi.waitFor(() => expect(frames).toContain("pong"));

    const pushRes = await SELF.fetch("https://relay.test/v1/sync/push", {
      method: "POST",
      headers: {
        authorization: `Bearer ${macTok}`,
        "content-type": "application/json",
        "x-mynote-client-version": "0.6.0",
      },
      body: JSON.stringify({
        expected_epoch: boot.epoch,
        ops: [{ op_id: "01JDF910A2B3C4D5E6F7D13WS1", key_id: null, envelope_b64: b64("d13_op_cipher") }],
      }),
    });
    expect(pushRes.status).toBe(200);
    expect(pushRes.headers.get("x-mynote-min-version")).toBe(env.MIN_CLIENT_VERSION);
    expect(pushRes.headers.get("x-mynote-latest-version")).toBe(env.LATEST_CLIENT_VERSION);
    await vi.waitFor(() => expect(frames.some((f) => f.includes('"type":"wake"'))).toBe(true));
    ws.close();
  });
});
