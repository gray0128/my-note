import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { LocalApiError, type LocalApiClient } from "../src/api";
import { MyNoteApp } from "../src/app";
import { sanitizeQrSvgElement } from "../src/components/devicesModal";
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

  it("1. sanitizeQrSvgElement strictly strips scripts, inline style=, event handlers, and non-hex fills", () => {
    const hostileSvg = [
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 29 29" onload="alert(1)" style="background:red">',
      "<script>window.__xss = 1;</script>",
      "<style>svg { fill: red; }</style>",
      '<foreignObject><div>evil</div></foreignObject>',
      '<rect width="100%" height="100%" fill="#ffffff" style="fill:red" onclick="evil()"/>',
      '<rect x="1" y="1" width="5" height="5" fill="url(#tracker)"/>',
      '<path d="M4 4h1v1zM6 4h1v1z" fill="#111111" onmouseover="steal()"/>',
      "</svg>",
    ].join("");

    const safe = sanitizeQrSvgElement(hostileSvg);
    expect(safe).not.toBeNull();
    expect(safe!.tagName.toLowerCase()).toBe("svg");
    expect(safe!.getAttribute("style")).toBeNull();
    expect(safe!.getAttribute("onload")).toBeNull();
    expect(safe!.querySelector("script")).toBeNull();
    expect(safe!.querySelector("style")).toBeNull();
    expect(safe!.querySelector("foreignObject")).toBeNull();
    expect(safe!.querySelectorAll("[style]").length).toBe(0);
    const rects = safe!.querySelectorAll("rect");
    expect(rects.length).toBe(2);
    expect(rects[0]?.getAttribute("fill")).toBe("#ffffff");
    expect(rects[0]?.getAttribute("onclick")).toBeNull();
    // `url(#tracker)` fill MUST be rejected
    expect(rects[1]?.getAttribute("fill")).toBeNull();
    const path = safe!.querySelector("path");
    expect(path?.getAttribute("d")).toBe("M4 4h1v1zM6 4h1v1z");
    expect(path?.getAttribute("onmouseover")).toBeNull();

    expect(sanitizeQrSvgElement("<div>not svg</div>")).toBeNull();
    expect(sanitizeQrSvgElement('<svg viewBox="javascript:1"><rect width="1" height="1"/></svg>')).toBeNull();
  });

  it("2. Desktop Devices & Sync modal opens from sync-pill & Cmd+K, manages add/QR/rename/cancel/two-step revoke, and scrubs QR on hide", async () => {
    const wsRef: { onFrame?: (frame: LocalWsFrame) => void } = {};
    const devices: DeviceInfoDto[] = [
      {
        device_id: "dev_desk_a001",
        device_name: "MacBook-Pro",
        scope: "read-write",
        status: "active",
        online: true,
        is_current: true,
        pending_ticket_expires_at_ms: null,
        last_pulled_seq: 12,
        last_seen_at_ms: 1795000000000,
        created_at_ms: 1794000000000,
        claimed_at_ms: 1794000000000,
        revoked_at_ms: null,
      },
      {
        device_id: "dev_iphone_002",
        device_name: "iPhone-16",
        scope: "read+clip",
        status: "active",
        online: false,
        is_current: false,
        pending_ticket_expires_at_ms: null,
        last_pulled_seq: 10,
        last_seen_at_ms: 1794990000000,
        created_at_ms: 1794100000000,
        claimed_at_ms: 1794100001000,
        revoked_at_ms: null,
      },
      {
        device_id: "dev_pending_003",
        device_name: "Pending-iPad",
        scope: "read",
        status: "pending_claim",
        online: false,
        is_current: false,
        pending_ticket_expires_at_ms: 1795000600000,
        last_pulled_seq: 0,
        last_seen_at_ms: null,
        created_at_ms: 1795000000000,
        claimed_at_ms: null,
        revoked_at_ms: null,
      },
    ];

    const nonces = new Map<string, DeviceActionPrepareInput>();
    let nonceSeq = 0;

    const api: LocalApiClient = {
      bootstrap: async (): Promise<BootstrapResponse> => ({
        buffers: [{ id: "buf_1", name: "scratch", position: "a0", updated_at_ms: 1 }],
        initial_buffer_id: "buf_1",
        blocks: [],
        sync_status: makeBaseSyncStatus("synced"),
        vault_header: null,
        trash_count: 0,
        device_id: "dev_desk_a001",
        last_hlc: null,
      }),
      listBlocks: async () => [],
      createBlock: async () => {
        throw new Error("unused");
      },
      patchBlock: async () => {
        throw new Error("unused");
      },
      resolveBlock: async () => {
        throw new Error("unused");
      },
      deleteBlock: async () => ({ in_trash: true, shred_state: "scheduled", shred_not_before_ms: null }),
      createBuffer: async () => ({ id: "b", name: "b", position: "a1", updated_at_ms: 1 }),
      renameBuffer: async () => ({ id: "b", name: "b", position: "a1", updated_at_ms: 1 }),
      deleteBuffer: async () => ({ id: "b", name: "b", position: "a1", updated_at_ms: 1 }),
      listTrash: async () => [],
      restoreTrash: async () => {
        throw new Error("unused");
      },
      formatSnippet: async ({ content }) => ({ formatted: content }),
      syncNow: async () => makeBaseSyncStatus("synced"),
      listDevices: async (): Promise<LocalDevicesListResponse> => ({
        current_device_id: "dev_desk_a001",
        space_id: "primary",
        space_locator: null,
        sync_url: "https://sync.mynote.example",
        sync_state: "synced",
        unclaimed_fresh: false,
        devices: devices.map((d) => ({ ...d })),
        space_quota: {
          active_devices: devices.filter((d) => d.status !== "revoked").length,
          max_devices: null,
          ops_bytes_used: 8192,
          ops_bytes_limit: null,
          clip_bytes_used: 2048,
          clip_bytes_limit: 5368709120,
        },
      }),
      prepareDeviceAction: async (input) => {
        const nonce = `nonce_${++nonceSeq}`;
        nonces.set(nonce, input);
        return {
          confirm_nonce: nonce,
          expires_in_ms: 60000,
          expires_at_ms: 1795000060000,
          summary: { action: input.action, description: `Prepared ${input.action}` },
        };
      },
      commitDeviceAction: async ({ confirm_nonce }): Promise<DeviceActionCommitResponse> => {
        const pending = nonces.get(confirm_nonce);
        if (!pending) {
          throw new LocalApiError(428, {
            code: "UI_CONFIRMATION_REQUIRED",
            message: "missing or expired confirm_nonce",
          });
        }
        nonces.delete(confirm_nonce);
        if (pending.action === "add") {
          return {
            action: "add",
            device_id: "dev_new_004",
            scope: pending.scope,
            expires_at_ms: 1795000600000,
            pairing_code: "mynote-pair:v1:eyJzeW5jX3VybCI6Imh0dHBzOi8vc3luYy5leGFtcGxlIn0",
            qr_svg:
              '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 29 29" shape-rendering="crispEdges"><rect width="100%" height="100%" fill="#ffffff"/><path d="M4 4h1v1z" fill="#111111" style="fill:red"/></svg>',
          };
        }
        if (pending.action === "rename") {
          const target = devices.find((d) => d.device_id === pending.device_id);
          if (target) {
            (target as { device_name: string }).device_name = pending.device_name;
          }
          return {
            action: "rename",
            device_id: pending.device_id,
            device_name: pending.device_name,
          };
        }
        if (pending.action === "cancel_ticket") {
          const idx = devices.findIndex((d) => d.device_id === pending.device_id);
          if (idx >= 0) devices.splice(idx, 1);
          return {
            action: "cancel_ticket",
            device_id: pending.device_id,
            cancelled_pending_claim: true,
            revoked_at_ms: null,
            recommended_followup: "none",
          };
        }
        if (pending.action === "revoke") {
          const target = devices.find((d) => d.device_id === pending.device_id);
          if (target) {
            (target as { status: DeviceInfoDto["status"]; revoked_at_ms: number }).status = "revoked";
            (target as { revoked_at_ms: number }).revoked_at_ms = 1795000100000;
          }
          return {
            action: "revoke",
            device_id: pending.device_id,
            cancelled_pending_claim: false,
            revoked_at_ms: 1795000100000,
            recommended_followup: pending.reason === "lost_or_stolen" ? "both" : "none",
          };
        }
        if (pending.action === "refresh") {
          return {
            action: "refresh",
            device_id: pending.device_id,
            scope: pending.scope ?? "read+clip",
            expires_at_ms: 1795000600000,
            pairing_code: "mynote-pair:v1:refresh_secret",
            qr_svg:
              '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 29 29"><rect width="100%" height="100%" fill="#ffffff"/><path d="M4 4h1v1z" fill="#111111"/></svg>',
          };
        }
        throw new Error(`unexpected commit action: ${pending.action}`);
      },
      connectWs: (onFrame, onConn) => {
        wsRef.onFrame = onFrame;
        onConn?.(true, false);
        return () => {};
      },
    };

    const root = document.createElement("div");
    document.body.appendChild(root);
    const app = new MyNoteApp(root, api);
    await app.start();

    try {
      // Open via Cmd+K Command Palette first
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true }));
      const cmdItem = root.querySelector<HTMLElement>('[data-testid="cmd-item-builtin-devices-sync"]');
      expect(cmdItem).not.toBeNull();
      cmdItem!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="devices-space-quota"]')).not.toBeNull();
      });

      const dialog = root.querySelector<HTMLDialogElement>('[data-testid="devices-modal"]')!;
      expect(dialog.hasAttribute("open") || dialog.open).toBe(true);
      expect(root.querySelector('[data-testid="device-current-badge-dev_desk_a001"]')).not.toBeNull();
      expect(root.querySelector('[data-testid="device-online-dev_desk_a001"]')?.getAttribute("data-online")).toBe("true");
      expect(root.querySelector('[data-testid="device-online-dev_iphone_002"]')?.getAttribute("data-online")).toBe(
        "false",
      );

      // Close and re-open via topbar sync-pill
      root.querySelector<HTMLButtonElement>('[data-testid="devices-modal-close"]')!.click();
      root.querySelector<HTMLButtonElement>('[data-testid="sync-pill"]')!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="devices-list"]')).not.toBeNull();
      });

      // Inline rename on iPhone
      root.querySelector<HTMLButtonElement>('[data-testid="device-rename-dev_iphone_002"]')!.click();
      const renameInp = root.querySelector<HTMLInputElement>('[data-testid="device-rename-input-dev_iphone_002"]')!;
      renameInp.value = "iPhone-Pro-Max";
      renameInp.dispatchEvent(new Event("input", { bubbles: true }));
      root.querySelector<HTMLButtonElement>('[data-testid="device-rename-save-dev_iphone_002"]')!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="device-row-dev_iphone_002"]')?.textContent).toContain(
          "iPhone-Pro-Max",
        );
      });

      // Cancel pending_claim ticket
      root.querySelector<HTMLButtonElement>('[data-testid="device-cancel-dev_pending_003"]')!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="device-row-dev_pending_003"]')).toBeNull();
      });

      // Add Device -> generates sanitized SVG QR with zero [style] attributes
      root.querySelector<HTMLButtonElement>('[data-testid="devices-add-btn"]')!.click();
      const addName = root.querySelector<HTMLInputElement>('[data-testid="devices-add-name"]')!;
      addName.value = "Omarchy-Linux";
      addName.dispatchEvent(new Event("input", { bubbles: true }));
      root.querySelector<HTMLButtonElement>('[data-testid="devices-add-submit"]')!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="devices-qr-panel"]')).not.toBeNull();
      });
      const qrHost = root.querySelector<HTMLElement>('[data-testid="devices-qr-svg-host"]')!;
      expect(qrHost.querySelector("svg.devices-qr-svg")).not.toBeNull();
      expect(qrHost.querySelectorAll("[style]").length).toBe(0);

      // Two-step revoke (lost_or_stolen) -> surfaces rotation guidance
      root.querySelector<HTMLButtonElement>('[data-testid="devices-qr-done-btn"]')!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="device-revoke-dev_iphone_002"]')).not.toBeNull();
      });
      root.querySelector<HTMLButtonElement>('[data-testid="device-revoke-dev_iphone_002"]')!.click();
      const lostRadio = root.querySelector<HTMLInputElement>(
        '[data-testid="revoke-reason-lost"] input[type="radio"]',
      )!;
      lostRadio.checked = true;
      lostRadio.dispatchEvent(new Event("change", { bubbles: true }));
      root.querySelector<HTMLButtonElement>('[data-testid="devices-revoke-prepare-btn"]')!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="devices-revoke-commit-btn"]')).not.toBeNull();
      });
      root.querySelector<HTMLButtonElement>('[data-testid="devices-revoke-commit-btn"]')!.click();
      await vi.waitFor(() => {
        const banner = root.querySelector('[data-testid="devices-followup-banner"]');
        expect(banner).not.toBeNull();
        expect(banner?.textContent).toContain("mynote keyring rotate");
        expect(banner?.textContent).toContain("mynote clip rotate-key");
      });

      // Zero forbidden emojis & zero inline styles across both locales
      for (const loc of ["en", "zh-CN"] as const) {
        setLocale(loc);
        const fullText = dialog.textContent ?? "";
        for (const glyph of FORBIDDEN_EMOJIS) {
          expect(fullText.includes(glyph)).toBe(false);
        }
        expect(dialog.querySelectorAll("[style]").length).toBe(0);
      }

      // Live WS transition to device_revoked renders persistent top alert banner & sync-pill state
      wsRef.onFrame?.({ type: "sync_status", state: "device_revoked", last_seq: 12 });
      expect(root.querySelector('[data-testid="sync-pill"]')?.getAttribute("data-state")).toBe("device_revoked");
      expect(root.querySelector('.alert-banner[data-code="DEVICE_REVOKED"]')).not.toBeNull();
    } finally {
      app.destroy();
      root.remove();
    }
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

  it("renders M6-4 unconfigured 3-tab space onboarding, dirty-store warning, locator card, and scrubs secrets on hide", async () => {
    let bound = false;
    let unclaimedFresh = false;
    let lastCreateInvite = "";
    const api: LocalApiClient = {
      bootstrap: async () => ({
        buffers: [{ id: "01JDF9000000000000000000B1", name: "scratch", position: "a0", updated_at_ms: 1 }],
        initial_buffer_id: "01JDF9000000000000000000B1",
        blocks: [],
        sync_status: {
          sync_state: bound ? "synced" : "unconfigured",
          epoch: bound ? "ep-1" : null,
          last_seq: 0,
          pending_ops: 0,
          blocked_ops: 0,
          clock_skew_ms: 0,
          key_self_check: { ok: true, last_run_ms: 1, blocks_missing_key: 0 },
          trash: { count: 0, pending_confirm_count: 0, next_shred_ms: null },
          recovery_drill_due: false,
          last_recovery_drill_ms: null,
          last_local_backup_ms: null,
        },
        vault_header: null,
        trash_count: 0,
        device_id: "dev_local_01",
        last_hlc: null,
      }),
      getSyncStatus: async () => ({
        sync_state: bound ? "synced" : "unconfigured",
        epoch: bound ? "ep-1" : null,
        last_seq: 0,
        pending_ops: 0,
        blocked_ops: 0,
        clock_skew_ms: 0,
        key_self_check: { ok: true, last_run_ms: 1, blocks_missing_key: 0 },
        trash: { count: 0, pending_confirm_count: 0, next_shred_ms: null },
        recovery_drill_due: false,
        last_recovery_drill_ms: null,
        last_local_backup_ms: null,
      }),
      listBlocks: async () => [],
      createBlock: async () => {
        throw new Error("unused");
      },
      patchBlock: async () => {
        throw new Error("unused");
      },
      resolveBlock: async () => {
        throw new Error("unused");
      },
      deleteBlock: async () => ({ in_trash: true, shred_state: "unscheduled", shred_not_before_ms: null }),
      createBuffer: async () => ({ id: "b2", name: "n", position: "a1", updated_at_ms: 1 }),
      renameBuffer: async (_id, name) => ({ id: _id, name, position: "a0", updated_at_ms: 1 }),
      deleteBuffer: async (id) => ({ id, name: "scratch", position: "a0", updated_at_ms: 1 }),
      listTrash: async () => [],
      restoreTrash: async () => {
        throw new Error("unused");
      },
      formatSnippet: async ({ content }) => ({ formatted: content }),
      syncNow: async () => ({
        sync_state: "synced",
        epoch: "ep-1",
        last_seq: 1,
        pending_ops: 0,
        blocked_ops: 0,
        clock_skew_ms: 0,
        key_self_check: { ok: true, last_run_ms: 1, blocks_missing_key: 0 },
        trash: { count: 0, pending_confirm_count: 0, next_shred_ms: null },
        recovery_drill_due: false,
        last_recovery_drill_ms: null,
        last_local_backup_ms: null,
      }),
      listDevices: async () => {
        if (!bound) {
          throw new LocalApiError(503, {
            code: "SYNC_OFFLINE",
            message: "unconfigured",
            details: {
              current_device_id: "dev_local_01",
              space_id: "primary",
              space_locator: null,
              sync_state: "unconfigured",
              unclaimed_fresh: unclaimedFresh,
            },
          });
        }
        return {
          current_device_id: "dev_local_01",
          space_id: "sp_0123456789abcdef-fedcba9876543210",
          space_locator: "mynote-space:v1:eyJ2IjoxfQ",
          sync_url: "https://sync.example.com",
          sync_state: "synced",
          unclaimed_fresh: false,
          devices: [
            {
              device_id: "dev_local_01",
              device_name: "Studio Mac",
              scope: "read-write",
              status: "active",
              online: true,
              is_current: true,
              pending_ticket_expires_at_ms: null,
              last_pulled_seq: 1,
              last_seen_at_ms: 1795000000000,
              created_at_ms: 1795000000000,
              claimed_at_ms: 1795000000000,
              revoked_at_ms: null,
            },
          ],
          space_quota: {
            active_devices: 1,
            max_devices: 12,
            ops_bytes_used: 128,
            ops_bytes_limit: 268435456,
            clip_bytes_used: 0,
            clip_bytes_limit: 536870912,
          },
        };
      },
      prepareDeviceAction: async (input) => ({
        confirm_nonce: `nonce_${input.action}`,
        expires_in_ms: 60000,
        expires_at_ms: 1795000060000,
        summary: { action: input.action },
      }),
      createSpace: async ({ confirm_nonce, invite_code, device_name }) => {
        expect(confirm_nonce).toBe("nonce_space_create");
        lastCreateInvite = invite_code;
        bound = true;
        return {
          space_id: "sp_0123456789abcdef-fedcba9876543210",
          space_locator: "mynote-space:v1:eyJ2IjoxfQ",
          device_id: "dev_local_01",
          scope: "read-write",
          epoch: "ep-1",
          sync_url: "https://sync.example.com",
          recovery_words:
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art",
          space_quota: {
            active_devices: 1,
            max_devices: 12,
            ops_bytes_used: 0,
            ops_bytes_limit: 268435456,
            clip_bytes_used: 0,
            clip_bytes_limit: 536870912,
          },
          ...(device_name ? {} : {}),
        };
      },
      connectWs: (_onFrame, onConn) => {
        onConn?.(true, false);
        return () => {};
      },
    };

    const root = document.createElement("div");
    document.body.appendChild(root);
    const app = new MyNoteApp(root, api);
    await app.start();

    try {
      root.querySelector<HTMLButtonElement>('[data-testid="sync-pill"]')!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="devices-unconfigured-callout"]')).not.toBeNull();
      });

      // Switch to Claim tab -> must display dirty-store warning when unclaimed_fresh == false
      root.querySelector<HTMLButtonElement>('[data-testid="space-tab-claim"]')!.click();
      expect(root.querySelector('[data-testid="space-dirty-warning"]')).not.toBeNull();

      // Switch to Recover tab -> scrub check on close
      root.querySelector<HTMLButtonElement>('[data-testid="space-tab-recover"]')!.click();
      const wordsArea = root.querySelector<HTMLTextAreaElement>('[data-testid="space-recover-words"]')!;
      wordsArea.value = "abandon abandon abandon";
      wordsArea.dispatchEvent(new Event("input", { bubbles: true }));
      root.querySelector<HTMLButtonElement>('[data-testid="devices-modal-close"]')!.click();

      // Re-open -> recovery words must have been scrubbed on dialog close
      unclaimedFresh = true;
      root.querySelector<HTMLButtonElement>('[data-testid="sync-pill"]')!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="space-recover-words"]')).not.toBeNull();
      });
      expect(root.querySelector<HTMLTextAreaElement>('[data-testid="space-recover-words"]')!.value).toBe("");

      // Switch to Create tab -> submit invite -> transitions to ready state & shows locator card
      root.querySelector<HTMLButtonElement>('[data-testid="space-tab-create"]')!.click();
      const invInp = root.querySelector<HTMLInputElement>('[data-testid="space-create-invite"]')!;
      invInp.value = "mynote-invite:v1:test_invite";
      invInp.dispatchEvent(new Event("input", { bubbles: true }));
      root.querySelector<HTMLButtonElement>('[data-testid="space-create-submit"]')!.click();

      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="space-locator-card"]')).not.toBeNull();
      });
      expect(lastCreateInvite).toBe("mynote-invite:v1:test_invite");
      expect(root.querySelector('[data-testid="space-locator-value"]')?.textContent).toBe(
        "mynote-space:v1:eyJ2IjoxfQ",
      );
      expect(root.querySelector('[data-testid="space-recovery-words-value"]')?.textContent).toContain("abandon");
      expect(root.querySelector('[data-testid="space-recovery-words-copy-btn"]')).not.toBeNull();
      for (const loc of ["en", "zh-CN"] as const) {
        setLocale(loc);
        const modalText = root.querySelector('[data-testid="devices-modal"]')?.textContent ?? "";
        for (const glyph of FORBIDDEN_EMOJIS) {
          expect(modalText.includes(glyph)).toBe(false);
        }
        expect(root.querySelector('[data-testid="devices-modal"]')?.querySelectorAll("[style]").length).toBe(0);
      }

      // SEC-03: Tab hide (`visibilitychange` -> `scrubSensitiveState`) MUST wipe one-time 24 words from DOM & memory
      Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
      Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
      expect(root.querySelector('[data-testid="space-recovery-words-value"]')).toBeNull();
      expect(root.querySelector('[data-testid="devices-modal"]')?.textContent ?? "").not.toContain(
        "abandon abandon",
      );

      // Re-opening Devices & Sync keeps non-secret locator chip, never re-exposes recovery words
      root.querySelector<HTMLButtonElement>('[data-testid="sync-pill"]')!.click();
      await vi.waitFor(() => {
        expect(root.querySelector('[data-testid="devices-space-quota"]')).not.toBeNull();
      });
      expect(root.querySelector('[data-testid="space-recovery-words-value"]')).toBeNull();
      root.querySelector<HTMLButtonElement>('[data-testid="space-locator-dismiss-btn"]')?.click();
      expect(root.querySelector('[data-testid="space-locator-card"]')).toBeNull();
    } finally {
      app.destroy();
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

  it("6. Native <dialog> modals avoid WebKit WKWebView fit-content + flex:1 zero-height collapse", async () => {
    const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
      readFileSync(path: string, encoding: string): string;
    };
    const css = fsMod.readFileSync("src/styles.css", "utf8");
    const extractBlock = (selector: string): string => {
      const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      const m = css.match(new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`));
      expect(m, `missing CSS rule for ${selector}`).not.toBeNull();
      return m![1];
    };

    for (const dialogSel of ["dialog.devices-modal", "dialog.plugins-modal"]) {
      const rule = extractBlock(dialogSel);
      expect(rule, `${dialogSel} must opt out of UA inset-block-end: 0`).toMatch(/inset-block-end:\s*auto\s*;/);
      expect(rule, `${dialogSel} must use height: auto instead of UA fit-content`).toMatch(/(?:^|[\s;])height:\s*auto\s*;/);
    }

    for (const bodySel of [".devices-modal-body", ".plugins-modal-body", ".plugins-split"]) {
      const rule = extractBlock(bodySel);
      expect(rule, `${bodySel} must use flex: 1 1 auto (not bare flex: 1 / 0% basis)`).toMatch(/flex:\s*1\s+1\s+auto\s*;/);
      expect(rule, `${bodySel} must not use bare flex: 1`).not.toMatch(/flex:\s*1\s*;/);
    }

    expect(extractBlock(".devices-modal-body > *")).toMatch(/flex-shrink:\s*0\s*;/);
  });
});
