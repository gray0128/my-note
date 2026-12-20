import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { setLocale } from "../src/i18n";
import {
  PWA_ALL_STORES,
  loadCredentials,
  openPwaDb,
  saveClipItems,
  saveCredentials,
  saveEngineState,
  type PwaCredentials,
} from "../src/pwa/idb";
import { MobilePwaApp } from "../src/pwa/pwaApp";
import type {
  ClaimPairingResponse,
  CloudClipListResponse,
  CloudKeysResponse,
  CloudPullResponse,
} from "../src/pwa/cloudApi";
import { bytesToB64, initPwaWasmSync } from "../src/wasm/pwa";
import type {
  BootstrapResponse,
  DeviceActionCommitResponse,
  DeviceActionPrepareInput,
  DeviceInfoDto,
  LocalDevicesListResponse,
  LocalWsFrame,
  SyncStatusDto,
} from "../src/types";

const FORBIDDEN_EMOJIS = ["\u{1F512}", "\u{1F513}", "\u26A1", "\u26A0", "\u{1F5BC}"];

// --- In-memory IDBFactory shim for verifying all 7 object stores in `mynote_pwa_v1` ---
interface FakeStoreData {
  keyPath: string | null;
  indexes: Map<string, string | string[]>;
  records: Map<string, unknown>;
}

interface FakeDbState {
  version: number;
  stores: Map<string, FakeStoreData>;
}

function createFakeIdbFactory(): {
  factory: IDBFactory;
  databases: Map<string, FakeDbState>;
} {
  const databases = new Map<string, FakeDbState>();

  function makeReq<T>(result: T): IDBRequest<T> {
    const req = {
      result,
      error: null,
      onsuccess: null as ((ev: Event) => void) | null,
      onerror: null as ((ev: Event) => void) | null,
    };
    queueMicrotask(() => req.onsuccess?.(new Event("success")));
    return req as unknown as IDBRequest<T>;
  }

  function makeDomStringList(items: string[]): DOMStringList {
    const arr = [...items];
    const obj = arr as unknown as DOMStringList & {
      contains(v: string): boolean;
      item(i: number): string | null;
    };
    obj.contains = (v: string) => arr.includes(v);
    obj.item = (i: number) => arr[i] ?? null;
    return obj;
  }

  function wrapDb(state: FakeDbState): IDBDatabase {
    const db = {
      get version() {
        return state.version;
      },
      get objectStoreNames() {
        return makeDomStringList([...state.stores.keys()]);
      },
      createObjectStore(name: string, opts?: IDBObjectStoreParameters) {
        const storeData: FakeStoreData = {
          keyPath: typeof opts?.keyPath === "string" ? opts.keyPath : null,
          indexes: new Map(),
          records: new Map(),
        };
        state.stores.set(name, storeData);
        return {
          name,
          keyPath: storeData.keyPath,
          get indexNames() {
            return makeDomStringList([...storeData.indexes.keys()]);
          },
          createIndex(indexName: string, keyPath: string | string[]) {
            storeData.indexes.set(indexName, keyPath);
            return { name: indexName, keyPath };
          },
        } as unknown as IDBObjectStore;
      },
      transaction(storeNames: string | string[]) {
        const names = Array.isArray(storeNames) ? storeNames : [storeNames];
        for (const n of names) {
          if (!state.stores.has(n)) throw new Error(`Missing object store: ${n}`);
        }
        const tx = {
          error: null,
          oncomplete: null as ((ev: Event) => void) | null,
          onerror: null as ((ev: Event) => void) | null,
          onabort: null as ((ev: Event) => void) | null,
          objectStore(name: string) {
            const st = state.stores.get(name);
            if (!st) throw new Error(`Missing object store: ${name}`);
            return {
              name,
              keyPath: st.keyPath,
              get indexNames() {
                return makeDomStringList([...st.indexes.keys()]);
              },
              get(key: IDBValidKey) {
                return makeReq(st.records.get(String(key)));
              },
              getAll() {
                return makeReq([...st.records.values()]);
              },
              put(value: unknown, key?: IDBValidKey) {
                const k =
                  st.keyPath && value && typeof value === "object"
                    ? String((value as Record<string, unknown>)[st.keyPath])
                    : String(key);
                st.records.set(k, value);
                return makeReq(k);
              },
              delete(key: IDBValidKey) {
                st.records.delete(String(key));
                return makeReq(undefined);
              },
              clear() {
                st.records.clear();
                return makeReq(undefined);
              },
            } as unknown as IDBObjectStore;
          },
        };
        queueMicrotask(() => tx.oncomplete?.(new Event("complete")));
        return tx as unknown as IDBTransaction;
      },
      close() {
        // no-op
      },
    };
    return db as unknown as IDBDatabase;
  }

  const factory = {
    open(name: string, version = 1) {
      let state = databases.get(name);
      const needsUpgrade = !state || version > state.version;
      if (!state) {
        state = { version: 0, stores: new Map() };
        databases.set(name, state);
      }
      const db = wrapDb(state);
      const req = {
        result: db,
        error: null,
        onupgradeneeded: null as ((ev: IDBVersionChangeEvent) => void) | null,
        onsuccess: null as ((ev: Event) => void) | null,
        onerror: null as ((ev: Event) => void) | null,
      };
      queueMicrotask(() => {
        if (needsUpgrade) {
          state!.version = version;
          req.onupgradeneeded?.(new Event("upgradeneeded") as IDBVersionChangeEvent);
        }
        req.onsuccess?.(new Event("success"));
      });
      return req as unknown as IDBOpenDBRequest;
    },
    deleteDatabase(name: string) {
      databases.delete(name);
      return makeReq(undefined) as unknown as IDBOpenDBRequest;
    },
  } as unknown as IDBFactory;

  return { factory, databases };
}

function makeBaseSyncStatus(state: SyncStatusDto["sync_state"] = "synced"): SyncStatusDto {
  return {
    sync_state: state,
    epoch: "ep_test_m6",
    last_seq: 12,
    pending_ops: 0,
    blocked_ops: 0,
    clock_skew_ms: 0,
    key_self_check: { ok: true, last_run_ms: 1795000000000, blocks_missing_key: 0 },
    trash: { count: 0, pending_confirm_count: 0, next_shred_ms: null },
    recovery_drill_due: false,
    last_recovery_drill_ms: null,
    last_local_backup_ms: null,
  };
}

describe("M6-1: Desktop Devices & Sync Modal, SVG QR Sanitizer, confirm_nonce & Mobile PWA Revocation Wipe", () => {
  const origIdb = globalThis.indexedDB;
  const origFetch = globalThis.fetch;
  const origWebSocket = globalThis.WebSocket;

  beforeEach(() => {
    setLocale("en");
  });

  afterEach(() => {
    globalThis.indexedDB = origIdb;
    globalThis.fetch = origFetch;
    globalThis.WebSocket = origWebSocket;
    vi.restoreAllMocks();
  });

  it("3. Mobile Read-Only PWA clears all 7 IndexedDB stores ONLY on explicit DEVICE_REVOKED (HTTP 401 JSON or WS 4401) and transitions to onboarding", async () => {
    const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
      readFileSync(path: string): Uint8Array;
    };
    initPwaWasmSync(new Uint8Array(fsMod.readFileSync("src/wasm/pkg-pwa/mynote_wasm_bg.wasm")));

    const { factory, databases } = createFakeIdbFactory();
    globalThis.indexedDB = factory;

    const creds: PwaCredentials = {
      device_id: "dev_mobile_pwa01",
      device_token: "mnt_primary_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      sync_url: "https://sync.mynote.example",
      scope: "read+clip",
      smks: [{ smk_kid: "01JDF900000000000000000001", smk_b64: bytesToB64(new Uint8Array(32).fill(7)) }],
      clip_key: { clip_kid: "01JDF900000000000000000002", clip_key_b64: bytesToB64(new Uint8Array(32).fill(9)) },
    };

    // Populate ALL 7 stores in `mynote_pwa_v1`
    await saveCredentials(creds);
    await saveEngineState(
      {
        journal_epoch: "ep_1",
        last_seq: 5,
        buffers: { buf_1: { position: "a0", key_id: "k1", name_op_id: "op1", name_mnb1: [1, 2], updated_at_ms: 1 } },
        blocks: {
          blk_1: {
            buffer_id: "buf_1",
            position: "a0",
            lang: "markdown",
            public_hint: null,
            leaves: {},
            updated_at_ms: 1,
          },
        },
        keys: {
          records: { k1: { wrap_gen: 1, key_record: [3, 4], created_at_ms: 1 } },
          vault_header_material: [1, [5, 6, 7]],
        },
      },
      "digest_v1",
    );
    const createdAt = Date.now();
    await saveClipItems([
      {
        clip_id: "01JDF900000000000000000099",
        clip_kid: "01JDF900000000000000000002",
        device_id: "dev_desk_01",
        kind: "text",
        created_at_ms: createdAt,
        expires_at_ms: createdAt + 7 * 86_400_000,
        meta_envelope_b64: "AAEC",
        has_blob: false,
        blob_bytes: null,
      },
    ]);

    const dbBefore = databases.get("mynote_pwa_v1")!;
    expect(PWA_ALL_STORES.length).toBe(7);
    for (const storeName of PWA_ALL_STORES) {
      expect((dbBefore.stores.get(storeName)?.records.size ?? 0) > 0).toBe(true);
    }

    // Mock WebSocket so no real network connection is attempted
    class MockWs {
      static OPEN = 1;
      readyState = 1;
      onopen: (() => void) | null = null;
      onmessage: ((ev: { data: string }) => void) | null = null;
      onclose: ((ev: { code: number }) => void) | null = null;
      close() {}
      send() {}
    }
    let lastWs: MockWs | null = null;
    globalThis.WebSocket = class extends MockWs {
      constructor() {
        super();
        lastWs = this;
      }
    } as unknown as typeof WebSocket;

    // Step A: Generic 401 AUTH_REQUIRED (e.g. proxy/captive portal) MUST NOT wipe IndexedDB!
    let nextErrorCode = "AUTH_REQUIRED";
    globalThis.fetch = vi.fn(async () => {
      return new Response(
        JSON.stringify({
          ok: false,
          error: { code: nextErrorCode, message: nextErrorCode, retryable: false },
        }),
        { status: 401, headers: { "content-type": "application/json" } },
      );
    }) as unknown as typeof fetch;

    const root = document.createElement("div");
    document.body.appendChild(root);
    const pwa = new MobilePwaApp(root);
    await pwa.start();

    try {
      // All 7 stores MUST remain intact after generic AUTH_REQUIRED
      for (const storeName of PWA_ALL_STORES) {
        expect((dbBefore.stores.get(storeName)?.records.size ?? 0) > 0).toBe(true);
      }
      expect(root.querySelector('[data-testid="pwa-revoked-banner"]')).toBeNull();

      // Step B: Explicit HTTP 401 JSON `error.code === "DEVICE_REVOKED"` MUST wipe all 7 stores & show onboarding + banner!
      nextErrorCode = "DEVICE_REVOKED";
      await pwa.syncNow();

      await vi.waitFor(() => {
        for (const storeName of PWA_ALL_STORES) {
          expect(dbBefore.stores.get(storeName)?.records.size ?? 0).toBe(0);
        }
      });
      expect(root.querySelector('[data-testid="pwa-revoked-banner"]')).not.toBeNull();
      expect(root.querySelector('[data-testid="pwa-pair-input"]')).not.toBeNull();

      // Verify via openPwaDb() directly as well
      const checkDb = await openPwaDb();
      expect(checkDb.objectStoreNames.length).toBe(7);
      checkDb.close();
      expect(lastWs).not.toBeNull();
    } finally {
      pwa.destroy();
      root.remove();
    }
  });

  it("5. Mobile Read-Only PWA refreshes rotated ClipKey via Keys modal (clipRotated === true), clears stale clip_items IDB, and persists new ClipKey", async () => {
    const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
      readFileSync(path: string): Uint8Array;
    };
    initPwaWasmSync(new Uint8Array(fsMod.readFileSync("src/wasm/pkg-pwa/mynote_wasm_bg.wasm")));

    const { factory, databases } = createFakeIdbFactory();
    globalThis.indexedDB = factory;

    const oldClipKid = "01JDF900000000000000000010";
    const newClipKid = "01JDF900000000000000000099";
    const oldClipKey = new Uint8Array(32).fill(0x11);
    const newClipKey = new Uint8Array(32).fill(0x5a);
    const newClipKeyB64 = bytesToB64(newClipKey);
    const smkKid1 = "01JDF900000000000000000001";
    const smkKid2 = "01JDF900000000000000000002";
    const smkB64_1 = bytesToB64(new Uint8Array(32).fill(7));
    const smkB64_2 = bytesToB64(new Uint8Array(32).fill(8));

    const devId = "dev_0123456789abcdef0123";
    const deskDevId = "dev_fedcba98765432100123";
    const validEpoch = "00000000-0000-4000-8000-000000000001";

    const { WasmClipCodec, WasmSyncEngine } = await import("../src/wasm/pwa");
    const oldClipId = "01JDF900000000000000000055";
    const newClipId = "01JDF900000000000000000088";
    const oldCodec = new WasmClipCodec(deskDevId, oldClipKid, oldClipKey);
    const newCodec = new WasmClipCodec(deskDevId, newClipKid, newClipKey);
    const newCreatedAt = Date.now();
    const oldCreatedAt = newCreatedAt - 5_000;
    const oldClipWire = {
      clip_id: oldClipId,
      clip_kid: oldClipKid,
      device_id: deskDevId,
      kind: "text" as const,
      created_at_ms: oldCreatedAt,
      expires_at_ms: oldCreatedAt + 7 * 86_400_000,
      meta_envelope_b64: bytesToB64(
        oldCodec.encryptMeta(
          oldClipId,
          JSON.stringify({
            v: 1,
            kind: "text",
            mime: "text/plain",
            source_mode: "explicit",
            created_at_ms: oldCreatedAt,
            text: "PRE_ROTATE_CLIP_ALPHA",
            blob: null,
          }),
          false,
        ),
      ),
      has_blob: false,
      blob_bytes: null,
    };
    const newClipWire = {
      clip_id: newClipId,
      clip_kid: newClipKid,
      device_id: deskDevId,
      kind: "text" as const,
      created_at_ms: newCreatedAt,
      expires_at_ms: newCreatedAt + 7 * 86_400_000,
      meta_envelope_b64: bytesToB64(
        newCodec.encryptMeta(
          newClipId,
          JSON.stringify({
            v: 1,
            kind: "text",
            mime: "text/plain",
            source_mode: "explicit",
            created_at_ms: newCreatedAt,
            text: "POST_ROTATE_CLIP_BRAVO",
            blob: null,
          }),
          false,
        ),
      ),
      has_blob: false,
      blob_bytes: null,
    };

    await saveCredentials({
      device_id: devId,
      device_token: "mnt_sp_0123456789abcdef-fedcba9876543210_" + "ab".repeat(32),
      sync_url: "https://sync.mynote.example",
      scope: "read+clip",
      smks: [{ smk_kid: smkKid1, smk_b64: smkB64_1 }],
      clip_key: { clip_kid: oldClipKid, clip_key_b64: bytesToB64(oldClipKey) },
    });
    await saveClipItems([oldClipWire]);

    vi.spyOn(WasmSyncEngine, "decryptPairingTicket").mockReturnValue(
      JSON.stringify({
        device_id: devId,
        sync_url: "https://sync.mynote.example",
        smks: [
          { smk_kid: smkKid1, smk_b64: smkB64_1 },
          { smk_kid: smkKid2, smk_b64: smkB64_2 },
        ],
        clip_kid: newClipKid,
        clip_key_b64: newClipKeyB64,
      }),
    );

    class MockWs {
      static OPEN = 1;
      readyState = 1;
      onopen: (() => void) | null = null;
      onmessage: ((ev: { data: string }) => void) | null = null;
      onclose: ((ev: { code: number }) => void) | null = null;
      close() {}
      send() {}
    }
    globalThis.WebSocket = MockWs as unknown as typeof WebSocket;

    let refreshClaimed = false;
    let clearedOldClipsObservedBeforePull = false;
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.endsWith("/v1/devices/pair-claim")) {
        refreshClaimed = true;
        return new Response(
          JSON.stringify({
            ok: true,
            device_id: devId,
            scope: "read+clip",
            kind: "refresh",
            ciphertext_b64: "AAECAw==",
          } satisfies ClaimPairingResponse),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/v1/snapshots/state")) {
        return new Response(
          JSON.stringify({ ok: false, error: { code: "NOT_FOUND", message: "no snapshot", retryable: false } }),
          { status: 404, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/v1/sync/pull")) {
        return new Response(
          JSON.stringify({
            ok: true,
            epoch: validEpoch,
            head_seq: 0,
            has_more: false,
            ops: [],
            keys_digest: "d0",
          } satisfies CloudPullResponse),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/v1/keys")) {
        return new Response(
          JSON.stringify({
            ok: true,
            key_material: { keyring: null, vault_header: null, clip_key: null },
            key_records: [],
            shred_marks: [],
            digest: "d0",
          } satisfies CloudKeysResponse),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.includes("/v1/clip")) {
        const db = databases.get("mynote_pwa_v1")!;
        if (refreshClaimed && (db.stores.get("clip_items")?.records.size ?? 0) === 0) {
          clearedOldClipsObservedBeforePull = true;
        }
        return new Response(
          JSON.stringify({
            ok: true,
            items: refreshClaimed ? [newClipWire] : [oldClipWire],
            has_more: false,
            next_since_id: null,
          } satisfies CloudClipListResponse),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      throw new Error(`unexpected URL: ${url}`);
    }) as unknown as typeof fetch;

    const root = document.createElement("div");
    document.body.appendChild(root);
    const pwa = new MobilePwaApp(root);
    await pwa.start();

    try {
      const db = databases.get("mynote_pwa_v1")!;
      expect(db.stores.get("clip_items")?.records.size).toBe(1);

      root.querySelector<HTMLButtonElement>('[data-testid="pwa-keys-btn"]')!.click();
      const pairObj = {
        u: "https://sync.mynote.example",
        p: "pr_sp_0123456789abcdef-fedcba9876543210_" + "cd".repeat(16),
        k: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
      };
      const b64u = btoa(JSON.stringify(pairObj)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
      const refreshCode = `mynote-pair:v1:${b64u}`;

      const modalInput = root.querySelector<HTMLInputElement>(".modal-card .pwa-pair-input")!;
      modalInput.value = refreshCode;
      modalInput.dispatchEvent(new Event("input", { bubbles: true }));
      root
        .querySelector<HTMLFormElement>(".modal-card .pwa-form")!
        .dispatchEvent(new Event("submit", { cancelable: true }));

      await vi.waitFor(async () => {
        const toastMsg = root.querySelector(".toast")?.textContent ?? "";
        const saved = await loadCredentials();
        expect({ clipKid: saved?.clip_key?.clip_kid, toastMsg }).toEqual({
          clipKid: newClipKid,
          toastMsg: "Keys refreshed — re-syncing…",
        });
        expect(saved?.clip_key?.clip_key_b64).toBe(newClipKeyB64);
        expect(saved?.smks.length).toBe(2);
      });
      expect(clearedOldClipsObservedBeforePull).toBe(true);
      expect(db.stores.get("clip_items")?.records.has(oldClipId)).toBe(false);
      expect(db.stores.get("clip_items")?.records.has(newClipId)).toBe(true);
      root.querySelector<HTMLButtonElement>('[data-testid="pwa-tab-clip"]')!.click();
      expect(root.querySelector('[data-testid="pwa-clip-list"]')?.textContent).toContain("POST_ROTATE_CLIP_BRAVO");
      expect(root.querySelector('[data-testid="pwa-clip-list"]')?.textContent).not.toContain("PRE_ROTATE_CLIP_ALPHA");
    } finally {
      pwa.destroy();
      root.remove();
    }
  });
});
