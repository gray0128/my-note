import { env, SELF, runDurableObjectAlarm, runInDurableObject } from "cloudflare:test";
import { describe, it, expect, vi } from "vitest";
import { decode, encode } from "@msgpack/msgpack";
import workerDefault, { getEdgeDoDispatchCount, resetEdgeDoDispatchCount, type SyncJournalDO } from "../src/index";
import {
  b64UrlDecode,
  b64UrlEncode,
  buildRecoverMessage,
  bytesToHex,
  DEVICE_TOKEN_RE,
  INVITED_DEFAULT_QUOTAS,
  issueInviteCode,
  mintSpaceId,
  PAIR_ID_RE,
  SPACE_ID_RE,
  SPACE_LOCATOR_PREFIX,
  type InvitePayloadV1,
} from "../src/space";
import { bytesToB64, sha256Hex } from "../src/wire";
import { issueInviteBundle, parseIssueInviteArgv } from "../scripts/issue-invite";

const DAY_MS = 86_400_000;
const TE = new TextEncoder();
const TD = new TextDecoder();
const b64 = (s: string): string => btoa(s);

function randomHex(byteLen: number): string {
  return bytesToHex(crypto.getRandomValues(new Uint8Array(byteLen)));
}

function mintDeviceToken(spaceId: string): string {
  const tok = `mnt_${spaceId}_${randomHex(32)}`;
  expect(tok).toMatch(DEVICE_TOKEN_RE);
  return tok;
}

function mintPairId(spaceId: string): string {
  const pid = `pr_${spaceId}_${randomHex(16)}`;
  expect(pid).toMatch(PAIR_ID_RE);
  return pid;
}

function ulidFor(prefix: string, seq: number): string {
  const id = `${prefix}${String(seq).padStart(26 - prefix.length, "0")}`;
  expect(id).toMatch(/^[0-9A-HJKMNP-TV-Z]{26}$/);
  return id;
}

function decodeMnksRecords(mnksBytes: Uint8Array): Array<{ key_id: string; wrap_gen: number; key_record: Uint8Array | null }> {
  expect(TD.decode(mnksBytes.subarray(0, 4))).toBe("MNKS");
  expect(mnksBytes[4]).toBe(1);
  const hdrLen = new DataView(mnksBytes.buffer, mnksBytes.byteOffset + 5, 4).getUint32(0, true);
  const body = mnksBytes.subarray(9 + hdrLen, mnksBytes.byteLength - 32);
  const decoded = decode(body) as { records: Array<{ key_id: string; wrap_gen: number; key_record: Uint8Array | null }> };
  return decoded.records;
}

async function generateEd25519Owner(): Promise<{ ownerPkHex: string; sign: (msg: Uint8Array) => Promise<string> }> {
  const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const exported = await crypto.subtle.exportKey("raw", kp.publicKey);
  if (!(exported instanceof ArrayBuffer)) throw new Error("expected raw ArrayBuffer");
  const rawPk = new Uint8Array(exported);
  return {
    ownerPkHex: bytesToHex(rawPk),
    sign: async (msg: Uint8Array): Promise<string> => {
      const buf = msg.buffer.slice(msg.byteOffset, msg.byteOffset + msg.byteLength) as ArrayBuffer;
      const sig = new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, kp.privateKey, buf));
      return bytesToB64(sig);
    },
  };
}

describe("M6-3 Controlled Accountless Multi-Tenant Relay, Lazy DO, Category-First R2 & SEC-MT-01..03", () => {
  it("SEC-MT-03 & issue-invite.ts roundtrip: validates HMAC/expiry/quotas at edge (0 DO wakeups) and enforces 409 SPACE_ALREADY_INITIALIZED on replay", async () => {
    const parsed = parseIssueInviteArgv(
      ["--", "--url", "https://relay.test/", "--label", "family-alice", "--ttl-hours", "72"],
      {},
    );
    expect(parsed.help).toBe(false);

    const bundle = await issueInviteBundle(parsed.options, env.SPACE_MASTER_SECRET);
    expect(bundle.space_id).toMatch(SPACE_ID_RE);
    expect(bundle.quotas).toEqual(INVITED_DEFAULT_QUOTAS);
    expect(bundle.space_locator.startsWith(SPACE_LOCATOR_PREFIX)).toBe(true);
    const locatorJson = JSON.parse(TD.decode(b64UrlDecode(bundle.space_locator.slice(SPACE_LOCATOR_PREFIX.length))!)) as {
      v: number;
      u: string;
      space_id: string;
    };
    expect(locatorJson).toEqual({ v: 1, u: "https://relay.test", space_id: bundle.space_id });

    // Tampered payload, wrong signing secret, tampered embedded space_id, malformed strings, and expired invite MUST reject at edge with 0 DO wakeups
    const [payloadB64u, validMacB64u] = bundle.invite_code.slice("mynote-invite:v1:".length).split(".");
    const decodedPayload = JSON.parse(TD.decode(b64UrlDecode(payloadB64u)!)) as InvitePayloadV1;
    const tamperedQuotaB64u = b64UrlEncode(TE.encode(JSON.stringify({ ...decodedPayload, max_devices: 9999 })));
    const tamperedInvite = `mynote-invite:v1:${tamperedQuotaB64u}.${validMacB64u}`;

    const wrongSecretInvite = await issueInviteCode(decodedPayload, "wrong-master-secret-32-bytes-long!!");
    const forgedSpacePayload: InvitePayloadV1 = {
      ...decodedPayload,
      space_id: `${bundle.space_id.slice(0, -2)}${bundle.space_id.endsWith("00") ? "ff" : "00"}`,
    };
    const forgedSpaceInvite = await issueInviteCode(forgedSpacePayload, env.SPACE_MASTER_SECRET!);
    const expiredBundle = await issueInviteBundle({ url: "https://relay.test", expMs: Date.now() - 5_000 }, env.SPACE_MASTER_SECRET);

    const owner = await generateEd25519Owner();
    const deskToken = mintDeviceToken(bundle.space_id);
    const deskTokenHash = await sha256Hex(deskToken);

    resetEdgeDoDispatchCount();
    for (const [badInvite, expectedStatuses] of [
      ["not-an-invite", [400]],
      ["mynote-invite:v1:missing_dot", [400]],
      ["mynote-invite:v1:@@@.@@@", [400]],
      [tamperedInvite, [401]],
      [wrongSecretInvite, [401]],
      [forgedSpaceInvite, [401]],
      [expiredBundle.invite_code, [401]],
    ] as const) {
      const res = await workerDefault.fetch(
        new Request("https://relay.test/v1/spaces/create", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            invite_code: badInvite,
            device_id: "dev_alice_mac01",
            device_name: "Alice Mac",
            token_sha256_hex: deskTokenHash,
            owner_pk_hex: owner.ownerPkHex,
          }),
        }),
        env,
      );
      expect(expectedStatuses).toContain(res.status);
    }
    expect(getEdgeDoDispatchCount()).toBe(0);

    // Also verify end-to-end SELF.fetch rejects tampered & expired invites
    for (const badInvite of [tamperedInvite, expiredBundle.invite_code]) {
      const httpRes = await SELF.fetch("https://relay.test/v1/spaces/create", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          invite_code: badInvite,
          device_id: "dev_alice_mac01",
          device_name: "Alice Mac",
          token_sha256_hex: deskTokenHash,
          owner_pk_hex: owner.ownerPkHex,
        }),
      });
      expect(httpRes.status).toBe(401);
    }

    // Target DO was never even instantiated; verify via direct inspection it is still uninitialized (0 tables, null alarm)
    const stub = env.SYNC_DO.get(env.SYNC_DO.idFromName(bundle.space_id));
    const preInspect = await runInDurableObject(stub, (inst) => (inst as SyncJournalDO).inspectDoStateForTest());
    expect(preInspect.initialized).toBe(false);
    expect(preInspect.userTables).toBe(0);
    expect(preInspect.alarmAtMs).toBeNull();

    // Valid POST /v1/spaces/create initializes space atomically and leaves empty space idle (alarm === null)
    const createRes = await SELF.fetch("https://relay.test/v1/spaces/create", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        invite_code: bundle.invite_code,
        device_id: "dev_alice_mac01",
        device_name: "Alice Mac",
        token_sha256_hex: deskTokenHash,
        owner_pk_hex: owner.ownerPkHex,
      }),
    });
    expect(createRes.status).toBe(200);
    const createJson = (await createRes.json()) as {
      ok: boolean;
      space_id: string;
      device_id: string;
      scope: string;
      epoch: string;
      space_quota: {
        active_devices: number;
        max_devices: number;
        ops_bytes_used: number;
        ops_bytes_limit: number;
        clip_bytes_used: number;
        clip_bytes_limit: number;
      };
    };
    expect(createJson).toMatchObject({
      ok: true,
      space_id: bundle.space_id,
      device_id: "dev_alice_mac01",
      scope: "read-write",
      space_quota: {
        active_devices: 1,
        max_devices: 12,
        ops_bytes_used: 0,
        ops_bytes_limit: 268_435_456,
        clip_bytes_used: 0,
        clip_bytes_limit: 536_870_912,
      },
    });

    const postCreateInspect = await runInDurableObject(stub, (inst) => (inst as SyncJournalDO).inspectDoStateForTest());
    expect(postCreateInspect.initialized).toBe(true);
    expect(postCreateInspect.alarmAtMs).toBeNull();

    // Replaying the exact same valid invite_code MUST fail with 409 SPACE_ALREADY_INITIALIZED
    const replayRes = await SELF.fetch("https://relay.test/v1/spaces/create", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        invite_code: bundle.invite_code,
        device_id: "dev_evil_replay",
        device_name: "Evil Replay",
        token_sha256_hex: await sha256Hex(mintDeviceToken(bundle.space_id)),
        owner_pk_hex: owner.ownerPkHex,
      }),
    });
    expect(replayRes.status).toBe(409);
    expect(await replayRes.json()).toMatchObject({
      ok: false,
      error: { code: "SPACE_ALREADY_INITIALIZED", retryable: false },
    });

    // BOOTSTRAP_TOKEN against an invited space DO directly MUST be rejected with 403
    const bootOnInvited = await stub.fetch("https://relay.test/v1/devices/bootstrap", {
      method: "POST",
      headers: { authorization: `Bearer ${env.BOOTSTRAP_TOKEN}`, "content-type": "application/json" },
      body: JSON.stringify({ device_name: "RootAttempt", token_sha256_hex: deskTokenHash }),
    });
    expect(bootOnInvited.status).toBe(403);

    // Registered Alice device token immediately works on GET /v1/sync/pull
    const pullRes = await SELF.fetch("https://relay.test/v1/sync/pull?since=0", {
      headers: { authorization: `Bearer ${deskToken}` },
    });
    expect(pullRes.status).toBe(200);
    expect(await pullRes.json()).toMatchObject({ ok: true, epoch: createJson.epoch, head_seq: 0 });
  });

  it("SEC-MT-02: blocks 1,000 forged space requests with 0 DO wakeups, keeps uninitialized DO at 0 SQLite writes & null alarm, and bounds in-memory recovery challenges (<=3, 429 rate limit, Ed25519 verify)", async () => {
    resetEdgeDoDispatchCount();
    const forgedHex64 = "a".repeat(64);
    const forgedHex32 = "b".repeat(32);

    // 1a. End-to-end SELF.fetch (through Asset Router) rejects all 5 forged route classes
    for (let k = 0; k < 25; k++) {
      const badSpace = `sp_${String(k).padStart(16, "0")}-deadbeefcafebabe`;
      const r = await SELF.fetch("https://relay.test/v1/sync/pull?since=0", {
        headers: { authorization: `Bearer mnt_${badSpace}_${forgedHex64}` },
      });
      expect(r.status).toBe(401);
    }

    // 1b. 1,000 forged / random / bare-split-trap requests in real workerd across all route classes -> 0 DO wakeups!
    resetEdgeDoDispatchCount();
    for (let i = 0; i < 1000; i++) {
      const rand16 = String(i).padStart(16, "0");
      const badSpace = `sp_${rand16}-deadbeefcafebabe`;
      const mod = i % 5;
      let req: Request;
      if (mod === 0) {
        req = new Request("https://relay.test/v1/sync/pull?since=0", {
          headers: { authorization: `Bearer mnt_${badSpace}_${forgedHex64}` },
        });
      } else if (mod === 1) {
        req = new Request("https://relay.test/v1/keys", {
          headers: { authorization: `Bearer mnt_${badSpace}_extra_${forgedHex64}` },
        });
      } else if (mod === 2) {
        req = new Request("https://relay.test/v1/devices/pair-claim", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ pair_id: `pr_${badSpace}_${forgedHex32}` }),
        });
      } else if (mod === 3) {
        req = new Request("https://relay.test/v1/spaces/recover/challenge", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ space_id: badSpace }),
        });
      } else {
        req = new Request("https://relay.test/v1/spaces/recover/bootstrap", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ space_id: badSpace, challenge_id: "chal_x" }),
        });
      }
      const res = await workerDefault.fetch(req, env);
      expect([400, 401]).toContain(res.status);
    }
    expect(getEdgeDoDispatchCount()).toBe(0);

    // Positive control: 1 valid-MAC request DOES increment edgeDoDispatchCount to 1
    const controlSpaceId = await mintSpaceId(env.SPACE_MASTER_SECRET!);
    const controlRes = await workerDefault.fetch(
      new Request("https://relay.test/v1/spaces/recover/challenge", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ space_id: controlSpaceId }),
      }),
      env,
    );
    expect(controlRes.status).toBe(404);
    expect(getEdgeDoDispatchCount()).toBe(1);

    // Valid-MAC uninitialized space_id: 0 user tables, 0 SQLite bytes written across repeated probes, and null alarm!
    const uninitSpaceId = await mintSpaceId(env.SPACE_MASTER_SECRET!);
    const uninitStub = env.SYNC_DO.get(env.SYNC_DO.idFromName(uninitSpaceId));
    const snap0 = await runInDurableObject(uninitStub, (inst) => (inst as SyncJournalDO).inspectDoStateForTest());
    expect(snap0.initialized).toBe(false);
    expect(snap0.userTables).toBe(0);
    expect(snap0.alarmAtMs).toBeNull();

    const uninitTok = mintDeviceToken(uninitSpaceId);
    const uninitPair = mintPairId(uninitSpaceId);
    for (let round = 0; round < 5; round++) {
      expect((await SELF.fetch("https://relay.test/v1/sync/pull?since=0", { headers: { authorization: `Bearer ${uninitTok}` } })).status).toBe(401);
      expect(
        (
          await SELF.fetch("https://relay.test/v1/devices/pair-claim", {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ pair_id: uninitPair }),
          })
        ).status,
      ).toBe(404);
      expect(
        (
          await SELF.fetch("https://relay.test/v1/spaces/recover/challenge", {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ space_id: uninitSpaceId }),
          })
        ).status,
      ).toBe(404);
    }
    const snapAfterProbes = await runInDurableObject(uninitStub, (inst) => (inst as SyncJournalDO).inspectDoStateForTest());
    expect(snapAfterProbes.initialized).toBe(false);
    expect(snapAfterProbes.userTables).toBe(0);
    expect(snapAfterProbes.dbSize - snap0.dbSize).toBe(0);
    expect(snapAfterProbes.alarmAtMs).toBeNull();

    // Initialize a space with max_devices=1 and real Ed25519 owner_pk to verify in-memory challenge Map, 429 limit, and recovery flow
    const owner = await generateEd25519Owner();
    const recInvite = await issueInviteBundle(
      { url: "https://relay.test", quotas: { max_devices: 1 } },
      env.SPACE_MASTER_SECRET,
    );
    const oldDeskTok = mintDeviceToken(recInvite.space_id);
    expect(
      (
        await SELF.fetch("https://relay.test/v1/spaces/create", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            invite_code: recInvite.invite_code,
            device_id: "dev_old_lost01",
            device_name: "Lost MacBook",
            token_sha256_hex: await sha256Hex(oldDeskTok),
            owner_pk_hex: owner.ownerPkHex,
          }),
        })
      ).status,
    ).toBe(200);

    const recStub = env.SYNC_DO.get(env.SYNC_DO.idFromName(recInvite.space_id));
    const preChalSnap = await runInDurableObject(recStub, (inst) => (inst as SyncJournalDO).inspectDoStateForTest());
    expect(preChalSnap.alarmAtMs).toBeNull();

    const challenges: Array<{ challenge_id: string; challenge_nonce_hex: string }> = [];
    for (let i = 0; i < 5; i++) {
      const r = await SELF.fetch("https://relay.test/v1/spaces/recover/challenge", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ space_id: recInvite.space_id }),
      });
      expect(r.status).toBe(200);
      challenges.push((await r.json()) as { challenge_id: string; challenge_nonce_hex: string });
    }
    // 6th challenge within the hour MUST return 429 RATE_LIMITED with Retry-After header
    const rateLimRes = await SELF.fetch("https://relay.test/v1/spaces/recover/challenge", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ space_id: recInvite.space_id }),
    });
    expect(rateLimRes.status).toBe(429);
    expect(rateLimRes.headers.get("retry-after")).toBe("3600");
    expect(await rateLimRes.json()).toMatchObject({ ok: false, error: { code: "RATE_LIMITED", retryable: true } });

    const postChalSnap = await runInDurableObject(recStub, (inst) => (inst as SyncJournalDO).inspectDoStateForTest());
    expect(postChalSnap.challengeMapSize).toBe(3); // FIFO evicted challenges[0] and challenges[1]
    expect(postChalSnap.dbSize - preChalSnap.dbSize).toBe(0); // 0 SQLite bytes written by challenges!
    expect(postChalSnap.alarmAtMs).toBeNull(); // 0 setAlarm calls!

    // Challenge[0] was FIFO-evicted -> rejected with 401
    const newTok = mintDeviceToken(recInvite.space_id);
    const newTokHash = await sha256Hex(newTok);
    const sigEvicted = await owner.sign(
      buildRecoverMessage(recInvite.space_id, challenges[0].challenge_id, challenges[0].challenge_nonce_hex, "dev_rec_01", newTokHash, true),
    );
    expect(
      (
        await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            space_id: recInvite.space_id,
            challenge_id: challenges[0].challenge_id,
            device_id: "dev_rec_01",
            device_name: "Recovered Mac",
            token_sha256_hex: newTokHash,
            revoke_existing: true,
            signature_b64: sigEvicted,
          }),
        })
      ).status,
    ).toBe(401);

    // Challenge[2]: submit wrong signature (flipped revoke_existing bit) -> 401 AND atomically consumes challenge[2]!
    const badSig = await owner.sign(
      buildRecoverMessage(recInvite.space_id, challenges[2].challenge_id, challenges[2].challenge_nonce_hex, "dev_rec_01", newTokHash, false),
    );
    expect(
      (
        await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            space_id: recInvite.space_id,
            challenge_id: challenges[2].challenge_id,
            device_id: "dev_rec_01",
            device_name: "Recovered Mac",
            token_sha256_hex: newTokHash,
            revoke_existing: true,
            signature_b64: badSig,
          }),
        })
      ).status,
    ).toBe(401);
    const goodSigForConsumed = await owner.sign(
      buildRecoverMessage(recInvite.space_id, challenges[2].challenge_id, challenges[2].challenge_nonce_hex, "dev_rec_01", newTokHash, true),
    );
    expect(
      (
        await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            space_id: recInvite.space_id,
            challenge_id: challenges[2].challenge_id,
            device_id: "dev_rec_01",
            device_name: "Recovered Mac",
            token_sha256_hex: newTokHash,
            revoke_existing: true,
            signature_b64: goodSigForConsumed,
          }),
        })
      ).status,
    ).toBe(401);

    // Challenge[3]: revoke_existing=false when max_devices=1 is already full -> 507 SPACE_QUOTA_EXCEEDED
    const sigQuotaFull = await owner.sign(
      buildRecoverMessage(recInvite.space_id, challenges[3].challenge_id, challenges[3].challenge_nonce_hex, "dev_rec_01", newTokHash, false),
    );
    const fullRes = await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        space_id: recInvite.space_id,
        challenge_id: challenges[3].challenge_id,
        device_id: "dev_rec_01",
        device_name: "Recovered Mac",
        token_sha256_hex: newTokHash,
        revoke_existing: false,
        signature_b64: sigQuotaFull,
      }),
    });
    expect(fullRes.status).toBe(507);
    expect(await fullRes.json()).toMatchObject({
      ok: false,
      error: { code: "SPACE_QUOTA_EXCEEDED", details: { resource: "devices", used: 1, limit: 1 } },
    });

    // Connect old lost device WS so we can verify recovery revoke_existing=true disconnects it with 4401
    const oldWsRes = await SELF.fetch("https://relay.test/v1/sync/ws", {
      headers: { authorization: `Bearer ${oldDeskTok}`, upgrade: "websocket" },
    });
    expect(oldWsRes.status).toBe(101);
    const oldWs = oldWsRes.webSocket!;
    oldWs.accept();
    let oldWsCloseCode = 0;
    oldWs.addEventListener("close", (ev) => { oldWsCloseCode = ev.code; });

    // Challenge[4]: valid Ed25519 signature with revoke_existing=true -> 200 OK, revokes old device & activates new device!
    const validSig = await owner.sign(
      buildRecoverMessage(recInvite.space_id, challenges[4].challenge_id, challenges[4].challenge_nonce_hex, "dev_rec_01", newTokHash, true),
    );
    const recOk = await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        space_id: recInvite.space_id,
        challenge_id: challenges[4].challenge_id,
        device_id: "dev_rec_01",
        device_name: "Recovered Mac",
        token_sha256_hex: newTokHash,
        revoke_existing: true,
        signature_b64: validSig,
      }),
    });
    expect(recOk.status).toBe(200);
    await vi.waitFor(() => expect(oldWsCloseCode).toBe(4401));
    expect((await SELF.fetch("https://relay.test/v1/sync/pull?since=0", { headers: { authorization: `Bearer ${oldDeskTok}` } })).status).toBe(401);
    expect((await SELF.fetch("https://relay.test/v1/sync/pull?since=0", { headers: { authorization: `Bearer ${newTok}` } })).status).toBe(200);

    // Advance virtual clock +61m -> hourly rate limit clears; advance +6m more -> expired challenge rejected
    await runInDurableObject(recStub, (inst) => (inst as SyncJournalDO).setClockOffsetMs(61 * 60_000));
    const chalAfterHr = await SELF.fetch("https://relay.test/v1/spaces/recover/challenge", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ space_id: recInvite.space_id }),
    });
    expect(chalAfterHr.status).toBe(200);
    const expChal = (await chalAfterHr.json()) as { challenge_id: string; challenge_nonce_hex: string };
    await runInDurableObject(recStub, (inst) => (inst as SyncJournalDO).setClockOffsetMs(67 * 60_000));
    const sigExpired = await owner.sign(
      buildRecoverMessage(recInvite.space_id, expChal.challenge_id, expChal.challenge_nonce_hex, "dev_rec_02", newTokHash, false),
    );
    expect(
      (
        await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            space_id: recInvite.space_id,
            challenge_id: expChal.challenge_id,
            device_id: "dev_rec_02",
            device_name: "Late Mac",
            token_sha256_hex: newTokHash,
            revoke_existing: false,
            signature_b64: sigExpired,
          }),
        })
      ).status,
    ).toBe(401);
  });

  it("SEC-MT-01: enforces cross-space token isolation, pair_id prefix binding in POST /v1/devices & /refresh, and ALLOW_LEGACY_PRIMARY switch", async () => {
    const ownerA = await generateEd25519Owner();
    const ownerB = await generateEd25519Owner();
    const invA = await issueInviteBundle({ url: "https://relay.test", label: "sec-a" }, env.SPACE_MASTER_SECRET);
    const invB = await issueInviteBundle({ url: "https://relay.test", label: "sec-b" }, env.SPACE_MASTER_SECRET);
    const tokA = mintDeviceToken(invA.space_id);
    const tokB = mintDeviceToken(invB.space_id);
    const tokPrimary = `mnt_${await sha256Hex("sec-mt-01-primary-desk")}`;

    await SELF.fetch("https://relay.test/v1/devices/bootstrap", {
      method: "POST",
      headers: { authorization: `Bearer ${env.BOOTSTRAP_TOKEN}`, "content-type": "application/json" },
      body: JSON.stringify({ device_id: "dev_prim_sec01", device_name: "PrimaryMac", token_sha256_hex: await sha256Hex(tokPrimary) }),
    });
    for (const [inv, tok, owner, devId] of [
      [invA, tokA, ownerA, "dev_sec01_a"],
      [invB, tokB, ownerB, "dev_sec01_b"],
    ] as const) {
      expect(
        (
          await SELF.fetch("https://relay.test/v1/spaces/create", {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              invite_code: inv.invite_code,
              device_id: devId,
              device_name: devId,
              token_sha256_hex: await sha256Hex(tok),
              owner_pk_hex: owner.ownerPkHex,
            }),
          })
        ).status,
      ).toBe(200);
    }

    // Swapping space_B prefix onto tokA's 64-hex secret: routes to space_B where SHA-256 lookup fails -> 401
    const secretTailA = DEVICE_TOKEN_RE.exec(tokA)![2];
    const swappedToken = `mnt_${invB.space_id}_${secretTailA}`;
    expect((await SELF.fetch("https://relay.test/v1/sync/pull?since=0", { headers: { authorization: `Bearer ${swappedToken}` } })).status).toBe(401);

    // Direct DO defense-in-depth: sending tokA directly to space_B stub is rejected with 401
    const stubB = env.SYNC_DO.get(env.SYNC_DO.idFromName(invB.space_id));
    expect((await stubB.fetch("https://relay.test/v1/sync/pull?since=0", { headers: { authorization: `Bearer ${tokA}` } })).status).toBe(401);

    // F-MT-03: In space_A, POST /v1/devices and /refresh MUST reject pair_id from space_B OR unprefixed 32-hex pair_id with 400 INVALID_ARGUMENT
    for (const badPairId of [mintPairId(invB.space_id), randomHex(16), "pr_primary_0123456789abcdef0123456789abcdef"]) {
      const badAdd = await SELF.fetch("https://relay.test/v1/devices", {
        method: "POST",
        headers: { authorization: `Bearer ${tokA}`, "content-type": "application/json" },
        body: JSON.stringify({
          device_name: "BadPairPhone",
          scope: "read",
          token_sha256_hex: await sha256Hex(mintDeviceToken(invA.space_id)),
          ciphertext_b64: b64("ct"),
          pair_id: badPairId,
        }),
      });
      expect(badAdd.status).toBe(400);
      expect(await badAdd.json()).toMatchObject({ ok: false, error: { code: "INVALID_ARGUMENT" } });

      const badRefresh = await SELF.fetch("https://relay.test/v1/devices/dev_sec01_a/refresh", {
        method: "POST",
        headers: { authorization: `Bearer ${tokA}`, "content-type": "application/json" },
        body: JSON.stringify({ ciphertext_b64: b64("ct_ref"), pair_id: badPairId }),
      });
      expect(badRefresh.status).toBe(400);
      expect(await badRefresh.json()).toMatchObject({ ok: false, error: { code: "INVALID_ARGUMENT" } });
    }

    // Conversely, on "primary", POST /v1/devices MUST reject pr_sp_... prefixed pair_id with 400 INVALID_ARGUMENT
    const badPrimPair = await SELF.fetch("https://relay.test/v1/devices", {
      method: "POST",
      headers: { authorization: `Bearer ${tokPrimary}`, "content-type": "application/json" },
      body: JSON.stringify({
        device_name: "BadPrimaryPair",
        scope: "read",
        token_sha256_hex: await sha256Hex(`mnt_${randomHex(32)}`),
        ciphertext_b64: b64("ct"),
        pair_id: mintPairId(invA.space_id),
      }),
    });
    expect(badPrimPair.status).toBe(400);

    // Valid prefixed pair_id on space_A routes pair-claim strictly to space_A
    const phoneATok = mintDeviceToken(invA.space_id);
    const validPairA = mintPairId(invA.space_id);
    const okAddA = await SELF.fetch("https://relay.test/v1/devices", {
      method: "POST",
      headers: { authorization: `Bearer ${tokA}`, "content-type": "application/json" },
      body: JSON.stringify({
        device_name: "iPhone A",
        scope: "read+clip",
        token_sha256_hex: await sha256Hex(phoneATok),
        ciphertext_b64: b64("mnpr_space_a"),
        pair_id: validPairA,
      }),
    });
    expect(okAddA.status).toBe(200);
    const claimA = await SELF.fetch("https://relay.test/v1/devices/pair-claim", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ pair_id: validPairA }),
    });
    expect(claimA.status).toBe(200);
    expect(await claimA.json()).toMatchObject({ ok: true, kind: "add", scope: "read+clip", ciphertext_b64: b64("mnpr_space_a") });

    // When ALLOW_LEGACY_PRIMARY="0", legacy mnt_<64hex> and <32hex> pair_id are rejected at edge with 0 DO wakeups, while mnt_<space_A>_<64hex> works
    const strictEnv = { ...env, ALLOW_LEGACY_PRIMARY: "0" };
    resetEdgeDoDispatchCount();
    const rejLegacyTok = await workerDefault.fetch(
      new Request("https://relay.test/v1/sync/pull?since=0", { headers: { authorization: `Bearer ${tokPrimary}` } }),
      strictEnv,
    );
    expect(rejLegacyTok.status).toBe(401);
    const rejLegacyPair = await workerDefault.fetch(
      new Request("https://relay.test/v1/devices/pair-claim", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ pair_id: randomHex(16) }),
      }),
      strictEnv,
    );
    expect(rejLegacyPair.status).toBe(401);
    expect(getEdgeDoDispatchCount()).toBe(0);

    const okSelfRouted = await workerDefault.fetch(
      new Request("https://relay.test/v1/sync/pull?since=0", { headers: { authorization: `Bearer ${tokA}` } }),
      strictEnv,
    );
    expect(okSelfRouted.status).toBe(200);
  });

  it("INV-MT-ISOLATION & INV-MT-IDLE-ALARM: isolates primary + space_A + space_B across SQLite/R2/WS/quotas, preserves 30d primary clips vs 14d invited clips, and overwrites MNKS on shred before hibernating alarm to null", async () => {
    const ownerA = await generateEd25519Owner();
    const ownerB = await generateEd25519Owner();
    const invA = await issueInviteBundle(
      {
        url: "https://relay.test",
        label: "iso-a",
        quotas: { max_devices: 2, ops_quota_bytes: 180, clip_quota_bytes: 250, clip_max_items: 2, clip_ttl_ms: 14 * DAY_MS },
      },
      env.SPACE_MASTER_SECRET,
    );
    const invB = await issueInviteBundle({ url: "https://relay.test", label: "iso-b" }, env.SPACE_MASTER_SECRET);

    const tokP = `mnt_${await sha256Hex("iso-primary-mac")}`;
    const tokA = mintDeviceToken(invA.space_id);
    const tokB = mintDeviceToken(invB.space_id);

    const bootP = (await (
      await SELF.fetch("https://relay.test/v1/devices/bootstrap", {
        method: "POST",
        headers: { authorization: `Bearer ${env.BOOTSTRAP_TOKEN}`, "content-type": "application/json" },
        body: JSON.stringify({ device_id: "dev_iso_prim", device_name: "Primary", token_sha256_hex: await sha256Hex(tokP), revoke_existing: true }),
      })
    ).json()) as { epoch: string };

    const createSpace = async (inv: typeof invA, tok: string, ownerPk: string, devId: string) => {
      const r = await SELF.fetch("https://relay.test/v1/spaces/create", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          invite_code: inv.invite_code,
          device_id: devId,
          device_name: devId,
          token_sha256_hex: await sha256Hex(tok),
          owner_pk_hex: ownerPk,
        }),
      });
      expect(r.status).toBe(200);
      return (await r.json()) as { epoch: string };
    };
    const [bootA, bootB] = await Promise.all([
      createSpace(invA, tokA, ownerA.ownerPkHex, "dev_iso_a01"),
      createSpace(invB, tokB, ownerB.ownerPkHex, "dev_iso_b01"),
    ]);

    const stubP = env.SYNC_DO.get(env.SYNC_DO.idFromName("primary"));
    const stubA = env.SYNC_DO.get(env.SYNC_DO.idFromName(invA.space_id));
    const stubB = env.SYNC_DO.get(env.SYNC_DO.idFromName(invB.space_id));
    await Promise.all([
      runInDurableObject(stubP, (i) => (i as SyncJournalDO).setClockOffsetMs(0)),
      runInDurableObject(stubA, (i) => (i as SyncJournalDO).setClockOffsetMs(0)),
      runInDurableObject(stubB, (i) => (i as SyncJournalDO).setClockOffsetMs(0)),
    ]);

    // Concurrently upload keyring + keys + ops + snapshots + clip blobs across all 3 spaces
    const seedSpace = async (tag: "P" | "A" | "B", tok: string, epoch: string) => {
      const krBytes = encode({ tag, gen: 1 });
      const keepKid = ulidFor(`01JDFMTKEEP${tag}00000000`, 1);
      const shredKid = ulidFor(`01JDFMTSHRD${tag}00000000`, 2);
      const authJson = { authorization: `Bearer ${tok}`, "content-type": "application/json" };

      expect(
        (
          await SELF.fetch("https://relay.test/v1/keys", {
            method: "POST",
            headers: authJson,
            body: JSON.stringify({
              key_material: { keyring: { gen: 1, blob_b64: bytesToB64(krBytes) } },
              key_records: [
                { key_id: keepKid, wrap_gen: 1, key_record_b64: b64(`KEY_KEEP_${tag}`) },
                { key_id: shredKid, wrap_gen: 1, key_record_b64: b64(`KEY_SHRED_${tag}`) },
              ],
            }),
          })
        ).status,
      ).toBe(200);

      const pushRes = await SELF.fetch("https://relay.test/v1/sync/push", {
        method: "POST",
        headers: authJson,
        body: JSON.stringify({
          expected_epoch: epoch,
          ops: [
            { op_id: ulidFor(`01JDFMT9P${tag}0000000000`, 1), key_id: keepKid, envelope_b64: b64(`OP1_CANARY_${tag}`) },
            { op_id: ulidFor(`01JDFMT9P${tag}0000000000`, 2), key_id: shredKid, envelope_b64: b64(`OP2_CANARY_${tag}`) },
          ],
        }),
      });
      expect(pushRes.status).toBe(200);
      const pushJson = (await pushRes.json()) as { head_seq: number };

      expect(
        (
          await SELF.fetch("https://relay.test/v1/snapshots/state", {
            method: "PUT",
            headers: {
              authorization: `Bearer ${tok}`,
              "content-type": "application/octet-stream",
              "x-journal-epoch": epoch,
              "x-covers-seq": String(pushJson.head_seq),
              "x-snapshot-id": `snap_${tag}`,
            },
            body: TE.encode(`MNP1_SNAP_${tag}`),
          })
        ).status,
      ).toBe(200);

      const clipId = ulidFor(`01JDFMTC11P${tag}00000000`, 1);
      expect(
        (
          await SELF.fetch("https://relay.test/v1/clip/blob", {
            method: "PUT",
            headers: {
              authorization: `Bearer ${tok}`,
              "content-type": "application/octet-stream",
              "content-length": "100",
              "x-clip-id": clipId,
              "x-clip-kid": ulidFor("01JDFMTCK1D000000000", 1),
              "x-clip-kind": "image",
              "x-clip-meta-b64": b64(`META_${tag}`),
            },
            body: new Uint8Array(100).fill(tag.charCodeAt(0)),
          })
        ).status,
      ).toBe(200);

      return { keepKid, shredKid, clipId, headSeq: pushJson.head_seq };
    };

    const [sP, sA, sB] = await Promise.all([
      seedSpace("P", tokP, bootP.epoch),
      seedSpace("A", tokA, bootA.epoch),
      seedSpace("B", tokB, bootB.epoch),
    ]);

    // Verify per-space quota isolation on space_A (max_devices=2, ops_quota_bytes=180, clip_quota_bytes=250)
    // 1) max_devices=2: adding 1 pending_claim reaches 2/2; adding 3rd returns 507; cancelling pending_claim frees slot
    const pendDevRes = await SELF.fetch("https://relay.test/v1/devices", {
      method: "POST",
      headers: { authorization: `Bearer ${tokA}`, "content-type": "application/json" },
      body: JSON.stringify({
        device_id: "dev_iso_a_pend",
        device_name: "PendingPad",
        scope: "read",
        token_sha256_hex: await sha256Hex(mintDeviceToken(invA.space_id)),
        ciphertext_b64: b64("ct"),
      }),
    });
    expect(pendDevRes.status).toBe(200);
    const overDevRes = await SELF.fetch("https://relay.test/v1/devices", {
      method: "POST",
      headers: { authorization: `Bearer ${tokA}`, "content-type": "application/json" },
      body: JSON.stringify({
        device_name: "OverLimitPhone",
        scope: "read",
        token_sha256_hex: await sha256Hex(mintDeviceToken(invA.space_id)),
        ciphertext_b64: b64("ct"),
      }),
    });
    expect(overDevRes.status).toBe(507);
    expect(await overDevRes.json()).toMatchObject({ ok: false, error: { code: "SPACE_QUOTA_EXCEEDED", details: { resource: "devices", used: 2, limit: 2 } } });
    // Cancel pending_claim -> frees slot!
    expect((await SELF.fetch("https://relay.test/v1/devices/dev_iso_a_pend", { method: "DELETE", headers: { authorization: `Bearer ${tokA}` } })).status).toBe(200);

    // 2) ops_quota_bytes=180 on space_A: 200-byte op rolls back entire batch with 507, while space_B accepts 500-byte op freely!
    const overOpsRes = await SELF.fetch("https://relay.test/v1/sync/push", {
      method: "POST",
      headers: { authorization: `Bearer ${tokA}`, "content-type": "application/json" },
      body: JSON.stringify({
        expected_epoch: bootA.epoch,
        ops: [{ op_id: ulidFor("01JDFMT9VERA00000000", 1), key_id: null, envelope_b64: b64("X".repeat(200)) }],
      }),
    });
    expect(overOpsRes.status).toBe(507);
    expect(await overOpsRes.json()).toMatchObject({ ok: false, error: { code: "SPACE_QUOTA_EXCEEDED", details: { resource: "ops_bytes" } } });
    expect(
      (
        await SELF.fetch("https://relay.test/v1/sync/push", {
          method: "POST",
          headers: { authorization: `Bearer ${tokB}`, "content-type": "application/json" },
          body: JSON.stringify({
            expected_epoch: bootB.epoch,
            ops: [{ op_id: ulidFor("01JDFMTB1GB000000000", 1), key_id: null, envelope_b64: b64("Y".repeat(500)) }],
          }),
        })
      ).status,
    ).toBe(200);

    // 3) clip_quota_bytes=250 on space_A: 200B second blob (100+200 > 250) returns 507 CLIP_QUOTA_EXCEEDED, while inline text clip succeeds
    const overClipRes = await SELF.fetch("https://relay.test/v1/clip/blob", {
      method: "PUT",
      headers: {
        authorization: `Bearer ${tokA}`,
        "content-type": "application/octet-stream",
        "content-length": "200",
        "x-clip-id": ulidFor("01JDFMTC11PA00000000", 2),
        "x-clip-kid": ulidFor("01JDFMTCK1D000000000", 1),
        "x-clip-kind": "image",
        "x-clip-meta-b64": b64("meta_over"),
      },
      body: new Uint8Array(200).fill(9),
    });
    expect(overClipRes.status).toBe(507);
    expect(await overClipRes.json()).toMatchObject({ ok: false, error: { code: "CLIP_QUOTA_EXCEEDED" } });

    // Verify strict SQLite & snapshot isolation before archiving
    for (const [tag, tok, otherTags] of [
      ["P", tokP, ["_A", "_B"]],
      ["A", tokA, ["_P", "_B"]],
      ["B", tokB, ["_P", "_A"]],
    ] as const) {
      const pullTxt = await (await SELF.fetch("https://relay.test/v1/sync/pull?since=0", { headers: { authorization: `Bearer ${tok}` } })).text();
      expect(pullTxt).toContain(b64(`OP1_CANARY_${tag}`));
      const snapTxt = await (await SELF.fetch("https://relay.test/v1/snapshots/state", { headers: { authorization: `Bearer ${tok}` } })).text();
      expect(snapTxt).toBe(`MNP1_SNAP_${tag}`);
      for (const other of otherTags) {
        expect(pullTxt).not.toContain(b64(`OP1_CANARY${other}`));
        expect(snapTxt).not.toContain(other);
      }
    }

    // Schedule a shred on space_B's shredKid due at +26h so we can prove INV-MT-IDLE-ALARM end-to-end!
    const shredResB = await SELF.fetch("https://relay.test/v1/keys/shred", {
      method: "POST",
      headers: { authorization: `Bearer ${tokB}`, "content-type": "application/json" },
      body: JSON.stringify({
        seen_seq: 3,
        marks: [{ mark_id: ulidFor("01JDFMTSHRDMKB000000", 1), key_id: sB.shredKid, grace_ms: 26 * 3_600_000 }],
      }),
    });
    expect(shredResB.status).toBe(200);
    // Delete space_B's clip item so clip_items won't keep space_B awake after +26h shred!
    expect((await SELF.fetch("https://relay.test/v1/clip", { method: "DELETE", headers: { authorization: `Bearer ${tokB}` } })).status).toBe(200);

    // Advance all 3 spaces to +24h and trigger daily archive alarm
    await Promise.all([
      runInDurableObject(stubP, (i) => (i as SyncJournalDO).setClockOffsetMs(24 * 3_600_000)),
      runInDurableObject(stubA, (i) => (i as SyncJournalDO).setClockOffsetMs(24 * 3_600_000)),
      runInDurableObject(stubB, (i) => (i as SyncJournalDO).setClockOffsetMs(24 * 3_600_000)),
    ]);
    await Promise.all([runDurableObjectAlarm(stubP), runDurableObjectAlarm(stubA), runDurableObjectAlarm(stubB)]);

    // Verify Category-First R2 layout across all 5 prefixes (`docs/cloudflare-cloud-architecture.md` §3.3)
    expect((await env.ARCHIVE_BUCKET.list({ prefix: `archives/ops/${bootP.epoch}/` })).objects.length).toBeGreaterThanOrEqual(1);
    expect((await env.ARCHIVE_BUCKET.list({ prefix: `archives/ops/${invA.space_id}/${bootA.epoch}/` })).objects).toHaveLength(1);
    expect((await env.ARCHIVE_BUCKET.list({ prefix: `archives/ops/${invB.space_id}/${bootB.epoch}/` })).objects).toHaveLength(1);
    expect(await env.ARCHIVE_BUCKET.head("archives/keys/latest.mnks")).not.toBeNull();
    expect(await env.ARCHIVE_BUCKET.head(`archives/keys/latest/${invA.space_id}.mnks`)).not.toBeNull();
    expect(await env.ARCHIVE_BUCKET.head(`archives/keys/latest/${invB.space_id}.mnks`)).not.toBeNull();
    expect((await env.ARCHIVE_BUCKET.list({ prefix: `archives/keys/history/${invA.space_id}/` })).objects).toHaveLength(1);
    expect((await env.ARCHIVE_BUCKET.list({ prefix: `archives/keys/history/${invB.space_id}/` })).objects).toHaveLength(1);
    expect((await env.ARCHIVE_BUCKET.list({ prefix: `snapshots/state/${bootP.epoch}/` })).objects).toHaveLength(1);
    expect((await env.ARCHIVE_BUCKET.list({ prefix: `snapshots/state/${invA.space_id}/${bootA.epoch}/` })).objects).toHaveLength(1);
    expect((await env.ARCHIVE_BUCKET.list({ prefix: `snapshots/state/${invB.space_id}/${bootB.epoch}/` })).objects).toHaveLength(1);
    expect(await env.ARCHIVE_BUCKET.head(`clip/blobs/${sP.clipId}.mnc1`)).not.toBeNull();
    expect(await env.ARCHIVE_BUCKET.head(`clip/blobs/${invA.space_id}/${sA.clipId}.mnc1`)).not.toBeNull();

    // At +24h on space_B: latest/<space_B>.mnks currently holds BOTH keys (2 live records), and alarm stays armed for +26h shred
    const mnksB24h = new Uint8Array(await (await env.ARCHIVE_BUCKET.get(`archives/keys/latest/${invB.space_id}.mnks`))!.arrayBuffer());
    expect(decodeMnksRecords(mnksB24h).map((r) => r.key_id).sort()).toEqual([sB.keepKid, sB.shredKid].sort());
    const snapB24h = await runInDurableObject(stubB, (i) => (i as SyncJournalDO).inspectDoStateForTest());
    expect(snapB24h.alarmAtMs).not.toBeNull();

    // INV-MT-IDLE-ALARM (F-MT-06): Advance space_B to +26h + 1s (< nextArchiveAt +48h!) and run alarm:
    // 1) Shred executes -> key_shred nulled
    // 2) latest/<space_B>.mnks is IMMEDIATELY overwritten with ONLY keepKid (shredded key purged!)
    // 3) All 4 idle predicates now hold -> getAlarm() === null (second runDurableObjectAlarm returns false!)
    await runInDurableObject(stubB, (i) => (i as SyncJournalDO).setClockOffsetMs(26 * 3_600_000 + 1_000));
    expect(await runDurableObjectAlarm(stubB)).toBe(true);
    const mnksB26h = new Uint8Array(await (await env.ARCHIVE_BUCKET.get(`archives/keys/latest/${invB.space_id}.mnks`))!.arrayBuffer());
    expect(decodeMnksRecords(mnksB26h).map((r) => r.key_id)).toEqual([sB.keepKid]);
    expect(TD.decode(mnksB26h)).not.toContain("KEY_SHRED_B");

    const snapBIdle = await runInDurableObject(stubB, (i) => (i as SyncJournalDO).inspectDoStateForTest());
    expect(snapBIdle.headSeq).toBe(snapBIdle.lastArchiveSeq);
    expect(snapBIdle.currentKeysDigest).toBe(snapBIdle.lastArchivedKeysDigest);
    expect(snapBIdle.alarmAtMs).toBeNull();
    expect(await runDurableObjectAlarm(stubB)).toBe(false);

    // Next write after 10 days of idle sleep (+240h) immediately re-arms space_B's alarm!
    await runInDurableObject(stubB, (i) => (i as SyncJournalDO).setClockOffsetMs(240 * 3_600_000));
    expect(
      (
        await SELF.fetch("https://relay.test/v1/sync/push", {
          method: "POST",
          headers: { authorization: `Bearer ${tokB}`, "content-type": "application/json" },
          body: JSON.stringify({
            expected_epoch: bootB.epoch,
            ops: [{ op_id: ulidFor("01JDFMTWAKEB00000000", 1), key_id: sB.keepKid, envelope_b64: b64("WAKE_AFTER_IDLE") }],
          }),
        })
      ).status,
    ).toBe(200);
    const snapBReamed = await runInDurableObject(stubB, (i) => (i as SyncJournalDO).inspectDoStateForTest());
    expect(snapBReamed.alarmAtMs).not.toBeNull();

    // F-MT-05: At +15 days, space_A's 14d clip expires & R2 blob is actively deleted by DO Alarm,
    // while primary's 30d clip & R2 blob remain 100% intact!
    await Promise.all([
      runInDurableObject(stubP, (i) => (i as SyncJournalDO).setClockOffsetMs(15 * DAY_MS)),
      runInDurableObject(stubA, (i) => (i as SyncJournalDO).setClockOffsetMs(15 * DAY_MS)),
    ]);
    await Promise.all([runDurableObjectAlarm(stubP), runDurableObjectAlarm(stubA)]);
    expect(await env.ARCHIVE_BUCKET.head(`clip/blobs/${invA.space_id}/${sA.clipId}.mnc1`)).toBeNull();
    expect(await env.ARCHIVE_BUCKET.head(`clip/blobs/${sP.clipId}.mnc1`)).not.toBeNull();
    expect((await (await SELF.fetch(`https://relay.test/v1/clip/${sP.clipId}/blob`, { headers: { authorization: `Bearer ${tokP}` } })).arrayBuffer()).byteLength).toBe(100);
    // And space_A is now completely clean (ops archived, keys archived, 14d clip purged) -> idle alarm === null!
    const snapAIdle = await runInDurableObject(stubA, (i) => (i as SyncJournalDO).inspectDoStateForTest());
    expect(snapAIdle.alarmAtMs).toBeNull();

    // Verify WebSocket wake & clip_wake isolation across spaces + cold hibernation wakeup + pre-M6 legacy primary auto-upgrade!
    const wsARes = await SELF.fetch("https://relay.test/v1/sync/ws", { headers: { authorization: `Bearer ${tokA}`, upgrade: "websocket" } });
    const wsBRes = await SELF.fetch("https://relay.test/v1/sync/ws", { headers: { authorization: `Bearer ${tokB}`, upgrade: "websocket" } });
    expect(wsARes.status).toBe(101);
    expect(wsBRes.status).toBe(101);
    const wsA = wsARes.webSocket!, wsB = wsBRes.webSocket!;
    wsA.accept(); wsB.accept();
    const msgsA: string[] = [], msgsB: string[] = [];
    wsA.addEventListener("message", (e) => { msgsA.push(String(e.data)); });
    wsB.addEventListener("message", (e) => { msgsB.push(String(e.data)); });

    // Pair second device in space_A and push an op -> wsA receives wake, wsB receives ZERO frames!
    const tokA2 = mintDeviceToken(invA.space_id);
    const addA2 = await SELF.fetch("https://relay.test/v1/devices", {
      method: "POST",
      headers: { authorization: `Bearer ${tokA}`, "content-type": "application/json" },
      body: JSON.stringify({ device_name: "AliceLinux", scope: "read-write", token_sha256_hex: await sha256Hex(tokA2), ciphertext_b64: b64("ct_a2") }),
    });
    const { pair_id: pairA2 } = (await addA2.json()) as { pair_id: string };
    expect((await SELF.fetch("https://relay.test/v1/devices/pair-claim", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ pair_id: pairA2 }) })).status).toBe(200);
    expect(
      (
        await SELF.fetch("https://relay.test/v1/sync/push", {
          method: "POST",
          headers: { authorization: `Bearer ${tokA2}`, "content-type": "application/json" },
          body: JSON.stringify({ expected_epoch: bootA.epoch, ops: [{ op_id: ulidFor("01JDFMTWSA2000000000", 1), key_id: null, envelope_b64: b64("ws_iso") }] }),
        })
      ).status,
    ).toBe(200);
    await vi.waitFor(() => expect(msgsA.some((m) => m.includes('"type":"wake"'))).toBe(true));
    expect(msgsB).toHaveLength(0);
    wsA.close(); wsB.close();

    // Simulate pre-M6 legacy "primary" DO (journal_epoch row exists WITHOUT space_initialized or space_id) -> seamless zero-downtime upgrade!
    const legacyStub = env.SYNC_DO.get(env.SYNC_DO.idFromName("pre-m6-legacy-primary-upgrade"));
    const legacyTok = `mnt_${await sha256Hex("legacy-pre-m6-tok")}`;
    const legacyTokHash = await sha256Hex(legacyTok);
    const legacyEpoch = "11111111-2222-4333-8444-555555555555";
    await runInDurableObject(legacyStub, (_inst, state) => {
      const sql = state.storage.sql;
      sql.exec(`
        CREATE TABLE journal_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        CREATE TABLE devices (device_id TEXT PRIMARY KEY, device_name TEXT NOT NULL, token_sha256_hex TEXT NOT NULL UNIQUE, scope TEXT NOT NULL CHECK (scope IN ('read', 'read+clip', 'clip-write', 'read-write')), last_pulled_seq INTEGER NOT NULL DEFAULT 0, last_seen_at_ms INTEGER NOT NULL, created_at_ms INTEGER NOT NULL, claimed_at_ms INTEGER, revoked_at_ms INTEGER);
        CREATE TABLE ops (seq INTEGER PRIMARY KEY, op_id TEXT NOT NULL UNIQUE, device_id TEXT NOT NULL, created_at INTEGER NOT NULL, key_id TEXT, envelope BLOB NOT NULL);
      `);
      sql.exec(`INSERT INTO journal_meta (key, value) VALUES ('journal_epoch', ?), ('last_archive_seq', '0')`, legacyEpoch);
      sql.exec(`INSERT INTO devices VALUES ('dev_leg01', 'LegacyMac', ?, 'read-write', 1, 1000, 1000, 1000, NULL)`, legacyTokHash);
      sql.exec(`INSERT INTO ops (seq, op_id, device_id, created_at, key_id, envelope) VALUES (1, '01JDFMT9EGACY0000000000001', 'dev_leg01', 1000, NULL, ?)`, TE.encode("legacy_op_1"));
    });
    const upgradedSnap = await runInDurableObject(legacyStub, (i) => (i as SyncJournalDO).simulateColdRestartForTest());
    expect(upgradedSnap.initialized).toBe(true);
    expect(upgradedSnap.spaceId).toBe("primary");
    expect(upgradedSnap.epoch).toBe(legacyEpoch);
    expect(upgradedSnap.headSeq).toBe(1);
    const legPull = await legacyStub.fetch("https://relay.test/v1/sync/pull?since=0", { headers: { authorization: `Bearer ${legacyTok}` } });
    expect(legPull.status).toBe(200);
    expect(await legPull.json()).toMatchObject({ ok: true, epoch: legacyEpoch, head_seq: 1 });
  });
});
