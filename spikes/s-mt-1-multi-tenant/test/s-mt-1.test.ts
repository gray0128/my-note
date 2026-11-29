import { env, SELF, runDurableObjectAlarm, runInDurableObject } from "cloudflare:test";
import { describe, it, expect } from "vitest";
import rustVectorSuite from "../vectors/ed25519_recover_vectors.json";
import {
  asArrayBuffer,
  b64ToBytes,
  buildRecoverMessage,
  bytesToB64,
  bytesToHex,
  getEdgeDoDispatchCount,
  hexToBytes,
  issueInviteCode,
  LazySpaceDO,
  mintSpaceId,
  resetEdgeDoDispatchCount,
  sha256Hex,
  verifyEd25519RecoverSignature,
} from "../src/index";

const MASTER_SECRET = "s-mt-1-master-secret-32bytes-minimum-key!!";
const DAY_MS = 86_400_000;
const HOUR_MS = 3_600_000;

function median(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.floor(sorted.length / 2)];
}

describe("S-MT-1 Spike: workerd WebCrypto Ed25519 <-> Rust ed25519-dalek, Lazy DO, and INV-MT-IDLE-ALARM", () => {
  it("(a) verifies 100% of Rust ed25519-dalek positive vectors, rejects 100% of tampered negative vectors, exports WebCrypto vectors, and benchmarks latency", async () => {
    expect(rustVectorSuite.positive_vectors.length).toBeGreaterThanOrEqual(5);
    expect(rustVectorSuite.negative_vectors.length).toBeGreaterThanOrEqual(10);

    let acceptedPositive = 0;
    for (const pv of rustVectorSuite.positive_vectors) {
      const rebuiltMsg = buildRecoverMessage(
        pv.space_id,
        pv.challenge_id,
        pv.challenge_nonce_hex,
        pv.device_id,
        pv.token_sha256_hex,
        pv.revoke_existing,
      );
      expect(bytesToHex(rebuiltMsg)).toBe(pv.message_hex);
      const ok = await verifyEd25519RecoverSignature(
        hexToBytes(pv.owner_pk_hex),
        rebuiltMsg,
        b64ToBytes(pv.signature_b64),
      );
      expect(ok, `Rust positive vector ${pv.id} must pass WebCrypto Ed25519 verify`).toBe(true);
      acceptedPositive++;
    }
    expect(acceptedPositive).toBe(rustVectorSuite.positive_vectors.length);

    let rejectedNegative = 0;
    for (const nv of rustVectorSuite.negative_vectors) {
      const rebuiltMsg = buildRecoverMessage(
        nv.space_id,
        nv.challenge_id,
        nv.challenge_nonce_hex,
        nv.device_id,
        nv.token_sha256_hex,
        nv.revoke_existing,
      );
      expect(bytesToHex(rebuiltMsg)).toBe(nv.message_hex);
      const ok = await verifyEd25519RecoverSignature(
        hexToBytes(nv.owner_pk_hex),
        rebuiltMsg,
        b64ToBytes(nv.signature_b64),
      );
      expect(ok, `Rust negative vector ${nv.id} (${nv.tamper_kind}) must fail WebCrypto Ed25519 verify`).toBe(false);
      rejectedNegative++;
    }
    expect(rejectedNegative).toBe(rustVectorSuite.negative_vectors.length);

    // Reverse direction: generate native WebCrypto Ed25519 keypairs + signatures in workerd
    const kp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])) as CryptoKeyPair;
    const rawPk = new Uint8Array((await crypto.subtle.exportKey("raw", kp.publicKey)) as ArrayBuffer);
    expect(rawPk.byteLength).toBe(32);

    const sampleMsg = buildRecoverMessage(
      "sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718",
      "chal_webcrypto_roundtrip_01",
      "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      "dev_webcrypto_probe",
      await sha256Hex("mnt_probe_token"),
      true,
    );
    const webcryptoSig = new Uint8Array(
      await crypto.subtle.sign({ name: "Ed25519" }, kp.privateKey, asArrayBuffer(sampleMsg)),
    );
    expect(webcryptoSig.byteLength).toBe(64);
    expect(await verifyEd25519RecoverSignature(rawPk, sampleMsg, webcryptoSig)).toBe(true);

    const flippedSig = new Uint8Array(webcryptoSig);
    flippedSig[17] ^= 0x04;
    expect(await verifyEd25519RecoverSignature(rawPk, sampleMsg, flippedSig)).toBe(false);

    // Latency measurement in real workerd (7 trials x 500 ops, interleaved import+verify vs pre-imported verify)
    const benchVec = rustVectorSuite.positive_vectors[0];
    const benchPk = hexToBytes(benchVec.owner_pk_hex);
    const benchMsg = hexToBytes(benchVec.message_hex);
    const benchSig = b64ToBytes(benchVec.signature_b64);
    const preImportedKey = await crypto.subtle.importKey(
      "raw",
      asArrayBuffer(benchPk),
      { name: "Ed25519" },
      false,
      ["verify"],
    );

    // Warmup
    for (let i = 0; i < 100; i++) {
      expect(await verifyEd25519RecoverSignature(benchPk, benchMsg, benchSig)).toBe(true);
    }

    // Note: `workerd` quantizes `performance.now()` to 1 ms ticks; 5,000 iterations (~105 ms/trial)
    // keeps timer quantization below 1% per trial.
    const trials = 7;
    const iters = 5000;
    const importPlusVerifyUs: number[] = [];
    const verifyOnlyUs: number[] = [];

    for (let t = 0; t < trials; t++) {
      let okA = 0;
      const t0 = performance.now();
      for (let i = 0; i < iters; i++) {
        if (await verifyEd25519RecoverSignature(benchPk, benchMsg, benchSig)) okA++;
      }
      const dtA = performance.now() - t0;
      expect(okA).toBe(iters);
      importPlusVerifyUs.push((dtA * 1000) / iters);

      let okB = 0;
      const t1 = performance.now();
      for (let i = 0; i < iters; i++) {
        const ok = await crypto.subtle.verify(
          { name: "Ed25519" },
          preImportedKey,
          asArrayBuffer(benchSig),
          asArrayBuffer(benchMsg),
        );
        if (ok) okB++;
      }
      const dtB = performance.now() - t1;
      expect(okB).toBe(iters);
      verifyOnlyUs.push((dtB * 1000) / iters);
    }

    const webcryptoExportVectors = [
      {
        id: "wc_pos_01",
        valid: true,
        owner_pk_hex: bytesToHex(rawPk),
        space_id: "sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718",
        challenge_id: "chal_webcrypto_roundtrip_01",
        challenge_nonce_hex: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        device_id: "dev_webcrypto_probe",
        token_sha256_hex: await sha256Hex("mnt_probe_token"),
        revoke_existing: true,
        signature_hex: bytesToHex(webcryptoSig),
      },
      {
        id: "wc_neg_01_bitflip",
        valid: false,
        owner_pk_hex: bytesToHex(rawPk),
        space_id: "sp_k8m2x9p4q7r1w3z5-a1b2c3d4e5f60718",
        challenge_id: "chal_webcrypto_roundtrip_01",
        challenge_nonce_hex: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        device_id: "dev_webcrypto_probe",
        token_sha256_hex: await sha256Hex("mnt_probe_token"),
        revoke_existing: true,
        signature_hex: bytesToHex(flippedSig),
      },
    ];

    console.log(
      JSON.stringify({
        metric: "ed25519_workerd_interop",
        positive_accepted: `${acceptedPositive}/${rustVectorSuite.positive_vectors.length}`,
        negative_rejected: `${rejectedNegative}/${rustVectorSuite.negative_vectors.length}`,
        import_plus_verify_us: {
          trials,
          iters,
          median: Number(median(importPlusVerifyUs).toFixed(2)),
          min: Number(Math.min(...importPlusVerifyUs).toFixed(2)),
          max: Number(Math.max(...importPlusVerifyUs).toFixed(2)),
        },
        verify_only_us: {
          trials,
          iters,
          median: Number(median(verifyOnlyUs).toFixed(2)),
          min: Number(Math.min(...verifyOnlyUs).toFixed(2)),
          max: Number(Math.max(...verifyOnlyUs).toFixed(2)),
        },
        webcrypto_export_vectors: webcryptoExportVectors,
      }),
    );
  });

  it("(b1) blocks forged MACs at Worker edge with 0 DO wakeups, and leaves uninitialized DO with unchanged databaseSize, 0 user tables, 0 row writes, and null Alarm", async () => {
    resetEdgeDoDispatchCount();

    // 1. Forged space_id MAC -> rejected at Worker edge with 0 DO dispatches
    for (let i = 0; i < 25; i++) {
      const forgedSpace = `sp_k8m2x9p4q7r1w3z5-${String(i).padStart(16, "0")}`;
      const forgedToken = `mnt_${forgedSpace}_${"a".repeat(64)}`;
      const res = await SELF.fetch("https://relay.test/v1/sync/pull", {
        headers: { authorization: `Bearer ${forgedToken}` },
      });
      expect(res.status).toBe(401);
    }
    expect(getEdgeDoDispatchCount()).toBe(0);

    // 2. Validly MAC'd but uninitialized space_id -> reaches LazySpaceDO, returns 404 with 0 CREATE TABLE / 0 row writes / null Alarm
    const uninitSpaceId = await mintSpaceId("0123456789abcdef", MASTER_SECRET);
    const uninitToken = `mnt_${uninitSpaceId}_${"b".repeat(64)}`;
    const stub = env.SYNC_DO.get(env.SYNC_DO.idFromName(uninitSpaceId));

    const beforeProbe = await runInDurableObject(stub, (inst: LazySpaceDO) => inst.inspectState());
    expect(beforeProbe.initialized).toBe(false);
    expect(beforeProbe.userTableCount).toBe(0);
    expect(beforeProbe.totalRowsWrittenByProbes).toBe(0);
    expect(beforeProbe.alarmAtMs).toBeNull();
    expect(beforeProbe.postProbeDbSize).toBe(beforeProbe.rawInitialDbSize);

    // Send multiple 404 probes (`GET /v1/sync/pull` + `POST /v1/spaces/recover/challenge`) against uninitialized DO
    const pull404 = await SELF.fetch("https://relay.test/v1/sync/pull", {
      headers: { authorization: `Bearer ${uninitToken}` },
    });
    expect(pull404.status).toBe(404);

    const chal404 = await SELF.fetch("https://relay.test/v1/spaces/recover/challenge", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ space_id: uninitSpaceId }),
    });
    expect(chal404.status).toBe(404);
    expect(getEdgeDoDispatchCount()).toBe(2);

    const afterProbe = await runInDurableObject(stub, async (inst: LazySpaceDO, state) => {
      const snap = await inst.inspectState();
      const rawAlarm = await state.storage.getAlarm();
      return { snap, rawAlarm, rawDbSize: state.storage.sql.databaseSize };
    });

    expect(afterProbe.snap.initialized).toBe(false);
    expect(afterProbe.snap.userTableCount).toBe(0);
    expect(afterProbe.snap.totalRowsWrittenByProbes).toBe(0);
    expect(afterProbe.rawDbSize).toBe(beforeProbe.rawInitialDbSize);
    expect(afterProbe.snap.currentDbSize).toBe(beforeProbe.currentDbSize);
    expect(afterProbe.rawAlarm).toBeNull();

    console.log(
      JSON.stringify({
        metric: "lazy_uninitialized_do",
        forged_edge_requests_blocked: 25,
        edge_do_dispatches_on_forged: 0,
        raw_initial_db_size_bytes: beforeProbe.rawInitialDbSize,
        post_probe_db_size_bytes: afterProbe.rawDbSize,
        db_size_delta_bytes: afterProbe.rawDbSize - beforeProbe.rawInitialDbSize,
        user_table_count: afterProbe.snap.userTableCount,
        probe_rows_written: afterProbe.snap.totalRowsWrittenByProbes,
        alarm_after_probes: afterProbe.rawAlarm,
      }),
    );
  });

  it("(b2) enforces bounded in-memory recovery challenge Map (<= 3 entries, 5m TTL, 0 SQLite writes, single-use replay guard) + end-to-end Rust signature recovery", async () => {
    const pv = rustVectorSuite.positive_vectors[0];
    const spaceId = await mintSpaceId("k8m2x9p4q7r1w3z5", MASTER_SECRET);
    const initToken = `mnt_${spaceId}_${"c".repeat(64)}`;
    const invite = await issueInviteCode(
      {
        v: 1,
        u: "https://relay.test",
        space_id: spaceId,
        exp_ms: Date.now() + 72 * HOUR_MS,
        max_devices: 12,
        ops_quota_bytes: 268_435_456,
        clip_quota_bytes: 536_870_912,
        clip_max_items: 500,
        clip_ttl_ms: 14 * DAY_MS,
      },
      MASTER_SECRET,
    );

    const createRes = await SELF.fetch("https://relay.test/v1/spaces/create", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        invite_code: invite,
        device_id: "dev_initial_desktop",
        device_name: "MacBook",
        token_sha256_hex: await sha256Hex(initToken),
        owner_pk_hex: pv.owner_pk_hex,
      }),
    });
    expect(createRes.status).toBe(200);

    // Replay same invite code -> 409 SPACE_ALREADY_INITIALIZED
    const replayInvite = await SELF.fetch("https://relay.test/v1/spaces/create", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        invite_code: invite,
        device_id: "dev_replay_attempt",
        device_name: "Attacker",
        token_sha256_hex: await sha256Hex(`mnt_${spaceId}_${"d".repeat(64)}`),
        owner_pk_hex: pv.owner_pk_hex,
      }),
    });
    expect(replayInvite.status).toBe(409);

    const stub = env.SYNC_DO.get(env.SYNC_DO.idFromName(spaceId));
    const snapBeforeChal = await runInDurableObject(stub, async (inst: LazySpaceDO) => {
      inst.setChallengeHourlyLimitForTest(10);
      return inst.inspectState();
    });
    // Freshly created empty space has 0 pending ops/shreds/clips/tickets -> idle alarm is ALREADY null!
    expect(snapBeforeChal.alarmAtMs).toBeNull();

    // Issue 5 challenges back-to-back -> Map stays strictly <= 3 (evicts oldest 2), 0 SQLite bytes added, 0 Alarm set
    const issued: Array<{ challenge_id: string; challenge_nonce_hex: string }> = [];
    for (let i = 0; i < 5; i++) {
      const r = await SELF.fetch("https://relay.test/v1/spaces/recover/challenge", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ space_id: spaceId }),
      });
      expect(r.status).toBe(200);
      issued.push((await r.json()) as { challenge_id: string; challenge_nonce_hex: string });
    }

    const snapAfter5 = await runInDurableObject(stub, (inst: LazySpaceDO) => inst.inspectState());
    expect(snapAfter5.challengeMapSize).toBe(3);
    expect(snapAfter5.challengeIds).toEqual([
      issued[2].challenge_id,
      issued[3].challenge_id,
      issued[4].challenge_id,
    ]);
    expect(snapAfter5.currentDbSize).toBe(snapBeforeChal.currentDbSize);
    expect(snapAfter5.alarmAtMs).toBeNull();

    // Evicted challenge #0 is rejected
    const evictedAttempt = await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        space_id: spaceId,
        challenge_id: issued[0].challenge_id,
        device_id: "dev_recover_evicted",
        device_name: "Recovered",
        token_sha256_hex: await sha256Hex(`mnt_${spaceId}_${"e".repeat(64)}`),
        revoke_existing: true,
        signature_b64: pv.signature_b64,
      }),
    });
    expect(evictedAttempt.status).toBe(401);

    // Advance virtual clock +5m + 1s -> remaining 3 challenges expire on TTL
    await runInDurableObject(stub, (inst: LazySpaceDO) => inst.setClockOffsetMs(5 * 60 * 1000 + 1000));
    const expiredAttempt = await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        space_id: spaceId,
        challenge_id: issued[4].challenge_id,
        device_id: "dev_recover_expired",
        device_name: "Recovered",
        token_sha256_hex: await sha256Hex(`mnt_${spaceId}_${"f".repeat(64)}`),
        revoke_existing: true,
        signature_b64: pv.signature_b64,
      }),
    });
    expect(expiredAttempt.status).toBe(401);

    // Rate-limit check: set hourly cap to 5 (default), already 5 in window -> 6th returns 429 with 0 DB growth
    await runInDurableObject(stub, (inst: LazySpaceDO) => inst.setChallengeHourlyLimitForTest(5));
    const rateLimitedRes = await SELF.fetch("https://relay.test/v1/spaces/recover/challenge", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ space_id: spaceId }),
    });
    expect(rateLimitedRes.status).toBe(429);

    // End-to-end recovery ceremony with WebCrypto keypair + atomic single-use pop on invalid & valid sig
    const dynKp = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])) as CryptoKeyPair;
    const dynPkHex = bytesToHex(new Uint8Array((await crypto.subtle.exportKey("raw", dynKp.publicKey)) as ArrayBuffer));
    const spaceId2 = await mintSpaceId("q1w2e3r4t5y6z7x8", MASTER_SECRET);
    const oldToken2 = `mnt_${spaceId2}_${"7".repeat(64)}`;
    const invite2 = await issueInviteCode(
      {
        v: 1,
        u: "https://relay.test",
        space_id: spaceId2,
        exp_ms: Date.now() + 72 * HOUR_MS,
        max_devices: 12,
        ops_quota_bytes: 268_435_456,
        clip_quota_bytes: 536_870_912,
        clip_max_items: 500,
        clip_ttl_ms: 14 * DAY_MS,
      },
      MASTER_SECRET,
    );
    expect(
      (
        await SELF.fetch("https://relay.test/v1/spaces/create", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            invite_code: invite2,
            device_id: "dev_lost_laptop",
            device_name: "LostMac",
            token_sha256_hex: await sha256Hex(oldToken2),
            owner_pk_hex: dynPkHex,
          }),
        })
      ).status,
    ).toBe(200);

    // Atomic single-use removal BEFORE verify: bad sig consumes challenge_id so valid sig replay also fails
    const chalBad = (await (
      await SELF.fetch("https://relay.test/v1/spaces/recover/challenge", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ space_id: spaceId2 }),
      })
    ).json()) as { challenge_id: string; challenge_nonce_hex: string };
    const newTokBad = `mnt_${spaceId2}_${"8".repeat(64)}`;
    const newTokBadHash = await sha256Hex(newTokBad);
    const msgBad = buildRecoverMessage(
      spaceId2,
      chalBad.challenge_id,
      chalBad.challenge_nonce_hex,
      "dev_new_box",
      newTokBadHash,
      true,
    );
    const validSigForChalBad = new Uint8Array(
      await crypto.subtle.sign({ name: "Ed25519" }, dynKp.privateKey, asArrayBuffer(msgBad)),
    );
    const badSig = new Uint8Array(validSigForChalBad);
    badSig[0] ^= 0xff;

    const badAttempt = await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        space_id: spaceId2,
        challenge_id: chalBad.challenge_id,
        device_id: "dev_new_box",
        device_name: "NewMac",
        token_sha256_hex: newTokBadHash,
        revoke_existing: true,
        signature_b64: bytesToB64(badSig),
      }),
    });
    expect(badAttempt.status).toBe(401);

    // Even with the valid signature, `chalBad.challenge_id` was already atomically popped!
    const replayAfterBad = await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        space_id: spaceId2,
        challenge_id: chalBad.challenge_id,
        device_id: "dev_new_box",
        device_name: "NewMac",
        token_sha256_hex: newTokBadHash,
        revoke_existing: true,
        signature_b64: bytesToB64(validSigForChalBad),
      }),
    });
    expect(replayAfterBad.status).toBe(401);

    // Fresh challenge + valid signature -> 200 OK, old token revoked (401), new token active (200), replay rejected (401)
    const chalGood = (await (
      await SELF.fetch("https://relay.test/v1/spaces/recover/challenge", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ space_id: spaceId2 }),
      })
    ).json()) as { challenge_id: string; challenge_nonce_hex: string };
    const recoveredToken = `mnt_${spaceId2}_${"9".repeat(64)}`;
    const recoveredTokenHash = await sha256Hex(recoveredToken);
    const msgGood = buildRecoverMessage(
      spaceId2,
      chalGood.challenge_id,
      chalGood.challenge_nonce_hex,
      "dev_recovered_mac",
      recoveredTokenHash,
      true,
    );
    const goodSig = new Uint8Array(
      await crypto.subtle.sign({ name: "Ed25519" }, dynKp.privateKey, asArrayBuffer(msgGood)),
    );

    const goodRecover = await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        space_id: spaceId2,
        challenge_id: chalGood.challenge_id,
        device_id: "dev_recovered_mac",
        device_name: "RecoveredMac",
        token_sha256_hex: recoveredTokenHash,
        revoke_existing: true,
        signature_b64: bytesToB64(goodSig),
      }),
    });
    expect(goodRecover.status).toBe(200);

    const replayGood = await SELF.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        space_id: spaceId2,
        challenge_id: chalGood.challenge_id,
        device_id: "dev_recovered_mac_dup",
        device_name: "Dup",
        token_sha256_hex: await sha256Hex(`mnt_${spaceId2}_${"0".repeat(64)}`),
        revoke_existing: true,
        signature_b64: bytesToB64(goodSig),
      }),
    });
    expect(replayGood.status).toBe(401);

    const oldPull = await SELF.fetch("https://relay.test/v1/sync/pull", {
      headers: { authorization: `Bearer ${oldToken2}` },
    });
    expect(oldPull.status).toBe(401);

    const newPull = await SELF.fetch("https://relay.test/v1/sync/pull", {
      headers: { authorization: `Bearer ${recoveredToken}` },
    });
    expect(newPull.status).toBe(200);

    // Also verify exact Rust `ed25519-dalek` vector `pos_01_revoke_true` through the full DO `/v1/spaces/recover/bootstrap` HTTP route!
    const rustDoStub = env.SYNC_DO.get(env.SYNC_DO.idFromName(pv.space_id));
    await runInDurableObject(rustDoStub, async (inst: LazySpaceDO, state) => {
      // Seed initialized space matching `pv.space_id` + `pv.owner_pk_hex`
      state.storage.transactionSync(() => {
        state.storage.sql.exec(`
          CREATE TABLE IF NOT EXISTS journal_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS devices (device_id TEXT PRIMARY KEY, device_name TEXT NOT NULL, token_sha256_hex TEXT NOT NULL UNIQUE, scope TEXT NOT NULL, created_at_ms INTEGER NOT NULL, claimed_at_ms INTEGER, revoked_at_ms INTEGER);
          CREATE TABLE IF NOT EXISTS pairing_tickets (pair_id TEXT PRIMARY KEY, kind TEXT NOT NULL, device_id TEXT NOT NULL, scope TEXT NOT NULL, ciphertext BLOB NOT NULL, expires_at_ms INTEGER NOT NULL);
          CREATE TABLE IF NOT EXISTS ops (seq INTEGER PRIMARY KEY, op_id TEXT NOT NULL UNIQUE, device_id TEXT NOT NULL, created_at INTEGER NOT NULL, key_id TEXT, envelope BLOB NOT NULL);
          CREATE TABLE IF NOT EXISTS block_keys (key_id TEXT PRIMARY KEY, wrap_gen INTEGER NOT NULL, key_record BLOB, created_at_ms INTEGER NOT NULL, shredded_at_ms INTEGER);
          CREATE TABLE IF NOT EXISTS shred_marks (mark_id TEXT PRIMARY KEY, key_id TEXT NOT NULL, seen_seq INTEGER NOT NULL, grace_ms INTEGER NOT NULL, not_before_ms INTEGER, state TEXT NOT NULL, executed_at_ms INTEGER);
          CREATE TABLE IF NOT EXISTS clip_items (clip_id TEXT PRIMARY KEY, expires_at_ms INTEGER NOT NULL, r2_key TEXT);
          INSERT OR REPLACE INTO journal_meta (key, value) VALUES
            ('space_id', '${pv.space_id}'),
            ('space_initialized', '1'),
            ('space_owner_pk', '${pv.owner_pk_hex}'),
            ('journal_epoch', 'f47ac10b-58cc-4372-a567-0e02b2c3d479'),
            ('last_archive_seq', '0'),
            ('max_devices', '12');
        `);
      });
      // Reflection-free reload: invoke constructor state sync via helper seed + direct fetch on stub
      (inst as unknown as { initialized: boolean; spaceId: string; epoch: string }).initialized = true;
      (inst as unknown as { spaceId: string }).spaceId = pv.space_id;
      (inst as unknown as { epoch: string }).epoch = "f47ac10b-58cc-4372-a567-0e02b2c3d479";
      inst.seedChallengeForTest(pv.challenge_id, pv.challenge_nonce_hex);
    });

    const rustBootstrapRes = await rustDoStub.fetch("https://relay.test/v1/spaces/recover/bootstrap", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        space_id: pv.space_id,
        challenge_id: pv.challenge_id,
        device_id: pv.device_id,
        device_name: "RustRecoveredDesktop",
        token_sha256_hex: pv.token_sha256_hex,
        revoke_existing: pv.revoke_existing,
        signature_b64: pv.signature_b64,
      }),
    });
    expect(rustBootstrapRes.status).toBe(200);
    expect(await rustBootstrapRes.json()).toMatchObject({
      ok: true,
      space_id: pv.space_id,
      device_id: pv.device_id,
      scope: "read-write",
    });

    console.log(
      JSON.stringify({
        metric: "bounded_challenge_map",
        db_size_before_bytes: snapBeforeChal.currentDbSize,
        db_size_after_5_challenges_bytes: snapAfter5.currentDbSize,
        db_size_delta_bytes: snapAfter5.currentDbSize - snapBeforeChal.currentDbSize,
        map_size_after_5_challenges: snapAfter5.challengeMapSize,
        alarm_after_challenges: snapAfter5.alarmAtMs,
      }),
    );
  });

  it("(c) enforces INV-MT-IDLE-ALARM (F-MT-06): post-shred alarm overwrites latest/<space_id>.mnks even before nextArchiveAt, clears Alarm to null for 0 idle wakeups, and re-arms on next write", async () => {
    const pv = rustVectorSuite.positive_vectors[1];
    const spaceId = await mintSpaceId("m9n8b7v6c5x4z3a2", MASTER_SECRET);
    const desktopToken = `mnt_${spaceId}_${"1".repeat(64)}`;
    const invite = await issueInviteCode(
      {
        v: 1,
        u: "https://relay.test",
        space_id: spaceId,
        exp_ms: Date.now() + 72 * HOUR_MS,
        max_devices: 12,
        ops_quota_bytes: 268_435_456,
        clip_quota_bytes: 536_870_912,
        clip_max_items: 500,
        clip_ttl_ms: 14 * DAY_MS,
      },
      MASTER_SECRET,
    );

    const createRes = await SELF.fetch("https://relay.test/v1/spaces/create", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        invite_code: invite,
        device_id: "dev_idle_test_01",
        device_name: "Omarchy",
        token_sha256_hex: await sha256Hex(desktopToken),
        owner_pk_hex: pv.owner_pk_hex,
      }),
    });
    expect(createRes.status).toBe(200);

    const stub = env.SYNC_DO.get(env.SYNC_DO.idFromName(spaceId));

    // Step 1 (t = 0): Push 2 keys (`key_shred_me`, `key_keep_live`) + 2 ops (`seq = 1, 2`) -> Alarm MUST arm
    const push1 = await SELF.fetch("https://relay.test/v1/sync/push", {
      method: "POST",
      headers: { authorization: `Bearer ${desktopToken}`, "content-type": "application/json" },
      body: JSON.stringify({
        key_records: [
          { key_id: "01JDFKEYSHREDME00000000001", wrap_gen: 1, key_record_b64: bytesToB64(new Uint8Array([1, 2, 3, 4])) },
          { key_id: "01JDFKEYKEEPLIVE0000000002", wrap_gen: 1, key_record_b64: bytesToB64(new Uint8Array([5, 6, 7, 8])) },
        ],
        ops: [
          { op_id: "01JDFOP0000000000000000001", key_id: "01JDFKEYSHREDME00000000001", envelope_b64: bytesToB64(new Uint8Array([10])) },
          { op_id: "01JDFOP0000000000000000002", key_id: "01JDFKEYKEEPLIVE0000000002", envelope_b64: bytesToB64(new Uint8Array([20])) },
        ],
      }),
    });
    expect(push1.status).toBe(200);

    const afterPush1 = await runInDurableObject(stub, (inst: LazySpaceDO) => inst.inspectState());
    expect(afterPush1.headSeq).toBe(2);
    expect(afterPush1.lastArchiveSeq).toBe(0);
    expect(afterPush1.alarmAtMs).not.toBeNull();

    // Step 2 (t = +2h): Schedule shred on `01JDFKEYSHREDME00000000001` with 24h grace (`not_before = +26h`)
    await runInDurableObject(stub, (inst: LazySpaceDO) => inst.setClockOffsetMs(2 * HOUR_MS));
    const shredRes = await SELF.fetch("https://relay.test/v1/keys/shred", {
      method: "POST",
      headers: { authorization: `Bearer ${desktopToken}`, "content-type": "application/json" },
      body: JSON.stringify({
        seen_seq: 2,
        marks: [{ mark_id: "01JDFMARK00000000000000001", key_id: "01JDFKEYSHREDME00000000001", grace_ms: DAY_MS }],
      }),
    });
    expect(shredRes.status).toBe(200);

    // Step 3 (t = +24h + 10s): Daily archive alarm fires!
    // Ops 1..2 archived (`last_archive_seq = 2`), `latest/<space_id>.mnks` written with BOTH keys (shred due at +26h),
    // `next_archive_at_ms` advances to ~+48h, and Alarm stays armed for +26h shred deadline!
    await runInDurableObject(stub, (inst: LazySpaceDO) => inst.setClockOffsetMs(DAY_MS + 10_000));
    const ranArchiveAlarm = await runDurableObjectAlarm(stub);
    expect(ranArchiveAlarm).toBe(true);

    const afterDailyArchive = await runInDurableObject(stub, (inst: LazySpaceDO) => inst.inspectState());
    expect(afterDailyArchive.headSeq).toBe(2);
    expect(afterDailyArchive.lastArchiveSeq).toBe(2);
    expect(afterDailyArchive.currentKeysDigest).toBe(afterDailyArchive.lastArchivedKeysDigest);
    expect(afterDailyArchive.scheduledShredCount).toBe(1);
    expect(afterDailyArchive.alarmAtMs).not.toBeNull();

    const latestBeforeShredObj = await env.ARCHIVE_BUCKET.get(`archives/keys/latest/${spaceId}.mnks`);
    expect(latestBeforeShredObj).not.toBeNull();
    const latestBeforeShred = JSON.parse(await latestBeforeShredObj!.text()) as {
      live_records: Array<{ key_id: string }>;
    };
    expect(latestBeforeShred.live_records.map((r) => r.key_id)).toEqual([
      "01JDFKEYKEEPLIVE0000000002",
      "01JDFKEYSHREDME00000000001",
    ]);

    // Step 4 (t = +26h + 10s < nextArchiveAt ~+48h — exact F-MT-06 window!):
    // Shred alarm executes: `key_record` nulled -> `keys_digest !== last_archived_keys_digest`.
    // Alarm MUST immediately overwrite `archives/keys/latest/<space_id>.mnks` (purging shredded key),
    // update `last_archived_keys_digest`, and leave `getAlarm() === null` (0 idle wakeups)!
    await runInDurableObject(stub, (inst: LazySpaceDO) => inst.setClockOffsetMs(26 * HOUR_MS + 10_000));
    const ranShredAlarm = await runDurableObjectAlarm(stub);
    expect(ranShredAlarm).toBe(true);

    const afterShredExec = await runInDurableObject(stub, async (inst: LazySpaceDO, state) => {
      return {
        snap: await inst.inspectState(),
        rawAlarm: await state.storage.getAlarm(),
      };
    });
    expect(afterShredExec.snap.scheduledShredCount).toBe(0);
    expect(afterShredExec.snap.headSeq).toBe(afterShredExec.snap.lastArchiveSeq);
    expect(afterShredExec.snap.currentKeysDigest).not.toBe(afterDailyArchive.currentKeysDigest);
    expect(afterShredExec.snap.currentKeysDigest).toBe(afterShredExec.snap.lastArchivedKeysDigest);
    expect(afterShredExec.rawAlarm).toBeNull();

    // Confirm calling runDurableObjectAlarm again is a complete no-op (`false` = no scheduled alarm!)
    expect(await runDurableObjectAlarm(stub)).toBe(false);

    // Verify R2 `archives/keys/latest/<space_id>.mnks` immediately dropped `01JDFKEYSHREDME00000000001`!
    const latestAfterShredObj = await env.ARCHIVE_BUCKET.get(`archives/keys/latest/${spaceId}.mnks`);
    expect(latestAfterShredObj).not.toBeNull();
    const latestAfterShred = JSON.parse(await latestAfterShredObj!.text()) as {
      live_records: Array<{ key_id: string }>;
      marks: Array<{ key_id: string; state: string }>;
    };
    expect(latestAfterShred.live_records.map((r) => r.key_id)).toEqual(["01JDFKEYKEEPLIVE0000000002"]);
    expect(latestAfterShred.marks).toMatchObject([
      { mark_id: "01JDFMARK00000000000000001", key_id: "01JDFKEYSHREDME00000000001", state: "executed" },
    ]);

    // Step 5 (t = +27h): Next write (`POST /v1/sync/push` op `seq = 3`) immediately re-arms Alarm!
    await runInDurableObject(stub, (inst: LazySpaceDO) => inst.setClockOffsetMs(27 * HOUR_MS));
    const push2 = await SELF.fetch("https://relay.test/v1/sync/push", {
      method: "POST",
      headers: { authorization: `Bearer ${desktopToken}`, "content-type": "application/json" },
      body: JSON.stringify({
        ops: [
          { op_id: "01JDFOP0000000000000000003", key_id: "01JDFKEYKEEPLIVE0000000002", envelope_b64: bytesToB64(new Uint8Array([30])) },
        ],
      }),
    });
    expect(push2.status).toBe(200);

    const afterRearm = await runInDurableObject(stub, async (inst: LazySpaceDO, state) => ({
      snap: await inst.inspectState(),
      rawAlarm: await state.storage.getAlarm(),
    }));
    expect(afterRearm.snap.headSeq).toBe(3);
    expect(afterRearm.snap.lastArchiveSeq).toBe(2);
    expect(afterRearm.rawAlarm).not.toBeNull();

    console.log(
      JSON.stringify({
        metric: "inv_mt_idle_alarm",
        live_keys_before_shred: latestBeforeShred.live_records.length,
        live_keys_after_shred_in_latest_mnks: latestAfterShred.live_records.length,
        digest_before_shred: afterDailyArchive.currentKeysDigest,
        digest_after_shred: afterShredExec.snap.currentKeysDigest,
        alarm_after_idle_shred_convergence: afterShredExec.rawAlarm,
        alarm_after_subsequent_write: afterRearm.rawAlarm,
      }),
    );
  });
});
