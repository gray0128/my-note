import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import {
  CLIENT_VERSION,
  LINUX_UPGRADE_COMMAND,
  MACOS_UPGRADE_COMMAND,
  WINDOWS_UPGRADE_COMMAND,
  cmpSemver,
  getPlatformUpgradeCommand,
  isValidSemver,
  setLocale,
} from "./i18n";
import {
  CloudApiError,
  PWA_CLIENT_VERSION,
  fetchCloudKeys,
  fetchCloudStateSnapshot,
  getCloudClipBlob,
  isClientUpgradeRequiredError,
  postCloudClip,
  pullCloudOps,
  putCloudClipBlob,
} from "./pwa/cloudApi";
import {
  loadCredentials,
  saveCredentials,
  saveEngineState,
  type PwaCredentials,
} from "./pwa/idb";
import { MobilePwaApp } from "./pwa/pwaApp";
import type {
  BlockDto,
  BootstrapResponse,
  BufferDto,
  DeviceInfoDto,
  LocalDevicesListResponse,
  LocalWsFrame,
  SyncStatusDto,
} from "./types";
import { initPwaWasmSync } from "./wasm/pwa";

// ARCH-06: Forbidden UI emoji code points checked via escapes so source has zero forbidden glyphs.
const FORBIDDEN_EMOJIS = ["\u{1F512}", "\u{1F513}", "\u26A1", "\u26A0", "\u{1F5BC}"];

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
      close() {},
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

function makeBaseSyncStatus(overrides: Partial<SyncStatusDto> = {}): SyncStatusDto {
  return {
    sync_state: "synced",
    epoch: "ep_d13_test",
    last_seq: 18,
    pending_ops: 0,
    blocked_ops: 0,
    clock_skew_ms: 0,
    key_self_check: { ok: true, last_run_ms: 1796000000000, blocks_missing_key: 0 },
    trash: { count: 0, pending_confirm_count: 0, next_shred_ms: null },
    recovery_drill_due: false,
    last_recovery_drill_ms: null,
    last_local_backup_ms: null,
    ...overrides,
  };
}

describe("D13: Client Version Negotiation, 426 Hard Gate, Upgrade Command Helper & Non-Destructive UI", () => {
  const origIdb = globalThis.indexedDB;
  const origFetch = globalThis.fetch;
  const origWebSocket = globalThis.WebSocket;
  const origServiceWorker = navigator.serviceWorker;

  beforeEach(() => {
    setLocale("en");
  });

  afterEach(() => {
    globalThis.indexedDB = origIdb;
    globalThis.fetch = origFetch;
    globalThis.WebSocket = origWebSocket;
    Object.defineProperty(navigator, "serviceWorker", {
      value: origServiceWorker,
      configurable: true,
    });
    vi.restoreAllMocks();
  });

  it("1. SemVer comparison & getPlatformUpgradeCommand match Section 1 & Section 4 of the D13 contract", () => {
    expect(CLIENT_VERSION).toBe("0.7.16");
    expect(PWA_CLIENT_VERSION).toBe("0.7.16");

    expect(getPlatformUpgradeCommand("macos")).toBe(
      "curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh",
    );
    expect(getPlatformUpgradeCommand("darwin")).toBe(MACOS_UPGRADE_COMMAND);
    expect(getPlatformUpgradeCommand("windows")).toBe(
      'powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\\mynote-task\\upgrade.ps1"',
    );
    expect(getPlatformUpgradeCommand("Win32")).toBe(WINDOWS_UPGRADE_COMMAND);
    expect(getPlatformUpgradeCommand("linux")).toBe(
      "curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh",
    );
    expect(getPlatformUpgradeCommand(undefined)).toBe(LINUX_UPGRADE_COMMAND);
    expect(getPlatformUpgradeCommand("")).toBe(LINUX_UPGRADE_COMMAND);

    expect(isValidSemver("0.6.0")).toBe(true);
    expect(isValidSemver(" v0.6.0-rc.1+build.42 ")).toBe(true);
    expect(isValidSemver("01.6.0")).toBe(false);
    expect(isValidSemver("0.6")).toBe(false);
    expect(isValidSemver("not-semver")).toBe(false);

    expect(cmpSemver("0.6.0", "0.6.0")).toBe(0);
    expect(cmpSemver("v0.6.0+abc", "0.6.0+def")).toBe(0);
    expect(cmpSemver("0.6.0", "0.6.0-rc.1")).toBe(1);
    expect(cmpSemver("0.6.0-rc.2", "0.6.0-rc.10")).toBe(-1);
    expect(cmpSemver("0.6.0-1", "0.6.0-alpha")).toBe(-1);
    expect(cmpSemver("0.6.0-alpha", "0.6.0-alpha.1")).toBe(-1);
    expect(cmpSemver("invalid", "0.6.0")).toBeNull();
  });

  it("2. cloudApi attaches X-MyNote-Client-Version: 0.6.0 with redirect:manual and classifies 426 CLIENT_UPGRADE_REQUIRED", async () => {
    expect(isClientUpgradeRequiredError(new CloudApiError(426, "HTTP_426", "Upgrade Required"))).toBe(true);
    expect(
      isClientUpgradeRequiredError(
        new CloudApiError(400, "CLIENT_UPGRADE_REQUIRED", "Upgrade Required"),
      ),
    ).toBe(true);
    expect(isClientUpgradeRequiredError(new CloudApiError(401, "DEVICE_REVOKED", "Revoked"))).toBe(false);
    expect(isClientUpgradeRequiredError(new Error("CLIENT_UPGRADE_REQUIRED"))).toBe(false);
    expect(isClientUpgradeRequiredError(null)).toBe(false);

    const seenCalls: Array<{ url: string; headers: Headers; redirect?: RequestRedirect }> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = String(input);
      const headers = new Headers(init?.headers);
      seenCalls.push({ url, headers, redirect: init?.redirect });
      return new Response(
        JSON.stringify({
          ok: false,
          error: {
            code: "CLIENT_UPGRADE_REQUIRED",
            message: "Upgrade mynote to >= 0.7.0",
            retryable: false,
            details: { min_version: "0.7.0", latest_version: "0.7.1" },
          },
        }),
        {
          status: 426,
          headers: {
            "content-type": "application/json",
            "x-mynote-min-version": "0.7.0",
            "x-mynote-latest-version": "0.7.1",
          },
        },
      );
    });

    const fns: Array<() => Promise<unknown>> = [
      () => fetchCloudKeys("https://sync.example.com", "tok_1"),
      () => pullCloudOps("https://sync.example.com", "tok_1", 0),
      () => fetchCloudStateSnapshot("https://sync.example.com", "tok_1"),
      () =>
        postCloudClip("https://sync.example.com", "tok_1", {
          clip_id: "01CLIP00000000000000000001",
          clip_kid: "01CKID00000000000000000001",
          kind: "text",
          meta_envelope_b64: "AAAA",
        }),
      () =>
        putCloudClipBlob(
          "https://sync.example.com",
          "tok_1",
          {
            clipId: "01CLIP00000000000000000001",
            clipKid: "01CKID00000000000000000001",
            kind: "image",
            metaEnvelopeB64: "AAAA",
          },
          new Uint8Array([1, 2, 3]),
        ),
      () => getCloudClipBlob("https://sync.example.com", "tok_1", "01CLIP00000000000000000001"),
    ];

    for (const call of fns) {
      let caught: unknown = null;
      try {
        await call();
      } catch (e) {
        caught = e;
      }
      expect(isClientUpgradeRequiredError(caught)).toBe(true);
      expect((caught as CloudApiError).status).toBe(426);
      expect((caught as CloudApiError).code).toBe("CLIENT_UPGRADE_REQUIRED");
      expect((caught as CloudApiError).details?.min_version).toBe("0.7.0");
      expect((caught as CloudApiError).details?.latest_version).toBe("0.7.1");
    }

    expect(seenCalls.length).toBe(6);
    for (const c of seenCalls) {
      expect(c.headers.get("X-MyNote-Client-Version")).toBe("0.7.16");
      expect(c.redirect).toBe("manual");
    }
  });

  it("4. Mobile Read-Only PWA halts sync/WS non-destructively on 426, triggers SW update(), preserves IndexedDB, and reloads on tap", async () => {
    const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
      readFileSync(p: string): Uint8Array;
    };
    initPwaWasmSync(new Uint8Array(fsMod.readFileSync("src/wasm/pkg-pwa/mynote_wasm_bg.wasm")));

    const { factory } = createFakeIdbFactory();
    globalThis.indexedDB = factory;

    const creds: PwaCredentials = {
      device_id: "dev_iphone_d13",
      device_token: "mnt_sp_test_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      sync_url: "https://sync.example.com",
      smks: [],
      scope: "read",
      clip_key: null,
    };
    await saveCredentials(creds);
    await saveEngineState({ journal_epoch: "ep_pwa_1", last_seq: 5 }, "dig_pwa_1");

    let wsClosedCount = 0;
    let wsOpenedCount = 0;
    class FakeWs {
      static OPEN = 1;
      readyState = 1;
      onopen: (() => void) | null = null;
      onmessage: ((ev: { data: string }) => void) | null = null;
      onclose: ((ev: { code: number }) => void) | null = null;
      constructor() {
        wsOpenedCount += 1;
        queueMicrotask(() => this.onopen?.());
      }
      send() {}
      close() {
        wsClosedCount += 1;
        this.readyState = 3;
      }
    }
    globalThis.WebSocket = FakeWs as unknown as typeof WebSocket;

    let swUpdateCalls = 0;
    Object.defineProperty(navigator, "serviceWorker", {
      value: {
        getRegistration: vi.fn(async () => ({
          update: vi.fn(async () => {
            swUpdateCalls += 1;
          }),
        })),
        addEventListener: vi.fn(),
      },
      configurable: true,
    });

    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      fetchCalls += 1;
      const h = new Headers(init?.headers);
      expect(h.get("X-MyNote-Client-Version")).toBe("0.7.16");
      return new Response(
        JSON.stringify({
          ok: false,
          error: {
            code: "CLIENT_UPGRADE_REQUIRED",
            message: "Client upgrade required",
            retryable: false,
            details: { min_version: "0.7.0", latest_version: "0.7.0" },
          },
        }),
        { status: 426, headers: { "content-type": "application/json" } },
      );
    });

    const reloadSpy = vi.fn();
    const origLocation = window.location;
    Object.defineProperty(window, "location", {
      value: { ...origLocation, search: "", reload: reloadSpy },
      configurable: true,
    });

    const pwaRoot = document.createElement("div");
    document.body.appendChild(pwaRoot);
    const pwa = new MobilePwaApp(pwaRoot);
    try {
      await pwa.start();
      await new Promise((r) => setTimeout(r, 20));

      // WS closed, SW update() invoked, IndexedDB credentials preserved (NON-DESTRUCTIVE!)
      expect(wsOpenedCount).toBe(1);
      expect(wsClosedCount).toBeGreaterThanOrEqual(1);
      expect(swUpdateCalls).toBe(1);
      const savedCreds = await loadCredentials();
      expect(savedCreds?.device_id).toBe("dev_iphone_d13");

      const banner = pwaRoot.querySelector<HTMLElement>('[data-testid="pwa-upgrade-required-banner"]')!;
      expect(banner).not.toBeNull();
      expect(banner.textContent).toContain(">= v0.7.0");
      const reloadBtn = banner.querySelector<HTMLButtonElement>('[data-testid="pwa-upgrade-reload-btn"]')!;
      expect(reloadBtn.textContent).toBe("Reload to Update App");

      // Background online/pageshow events MUST NOT spin extra network requests while upgradeRequired
      const callsAfterGate = fetchCalls;
      window.dispatchEvent(new Event("online"));
      window.dispatchEvent(new Event("pageshow"));
      await new Promise((r) => setTimeout(r, 20));
      expect(fetchCalls).toBe(callsAfterGate);
      expect(wsOpenedCount).toBe(1);

      // Switch locale to zh-CN and verify localized button & zero forbidden emojis
      setLocale("zh-CN");
      const zhReloadBtn = pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-upgrade-reload-btn"]')!;
      expect(zhReloadBtn.textContent).toBe("刷新以更新应用");
      for (const emoji of FORBIDDEN_EMOJIS) {
        expect(pwaRoot.textContent ?? "").not.toContain(emoji);
      }

      zhReloadBtn.click();
      expect(reloadSpy).toHaveBeenCalledTimes(1);
    } finally {
      Object.defineProperty(window, "location", { value: origLocation, configurable: true });
      pwa.destroy();
      pwaRoot.remove();
      setLocale("en");
    }
  });

  it("5. iOS Shortcut mynote-clip-push.js preserves Scriptable lines 1-3 verbatim and sends X-MyNote-Client-Version: 0.6.0 on /v1/clip and /v1/clip/blob", async () => {
    const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
      readFileSync(p: string, enc: string): string;
    };
    const pathMod = (await import(/* @vite-ignore */ "node:" + "path")) as {
      resolve(p: string): string;
    };
    const vmMod = (await import(/* @vite-ignore */ "node:" + "vm")) as {
      runInNewContext(code: string, sandbox: Record<string, unknown>): unknown;
    };

    const scriptPath = pathMod.resolve("../deploy/ios-shortcuts/mynote-clip-push.js");
    const source = fsMod.readFileSync(scriptPath, "utf8");
    const firstThreeLines = source.split("\n").slice(0, 3);
    expect(firstThreeLines).toEqual([
      "// Variables used by Scriptable.",
      "// These must be at the very top of the file. Do not edit.",
      "// icon-color: blue; icon-glyph: clipboard;",
    ]);

    const clipKeyB64 = btoa(String.fromCharCode(...Array.from(new Uint8Array(32).fill(0x33))));
    const credsJson = JSON.stringify({
      sync_url: "https://sync.example.com",
      device_id: "dev_ios_d13",
      device_token: "mnt_ios_tok",
      clip_kid: "01JCK000000000000000000099",
      clip_key_b64: clipKeyB64,
    });

    const sentRequests: Array<{ url: string; method: string; headers: Record<string, string> }> = [];
    const runShortcutWithParam = async (shortcutParameter: unknown) => {
      await new Promise<void>((resolveDone) => {
        class MockRequest {
          url: string;
          method = "GET";
          headers: Record<string, string> = {};
          body: unknown = null;
          constructor(url: string) {
            this.url = url;
          }
          async loadJSON() {
            sentRequests.push({ url: this.url, method: this.method, headers: { ...this.headers } });
            return { ok: true };
          }
        }
        const sandbox: Record<string, unknown> = {
          module: { filename: scriptPath, exports: {} },
          config: { runsInApp: false },
          args: { shortcutParameter, fileURLs: [], images: [], plainTexts: [], urls: [] },
          Request: MockRequest,
          Data: { fromBytes: (arr: number[]) => new Uint8Array(arr) },
          UUID: { string: () => globalThis.crypto.randomUUID() },
          Keychain: {
            contains: () => true,
            get: () => credsJson,
            set: () => {},
          },
          Script: {
            setShortcutOutput: () => {},
            complete: () => resolveDone(),
          },
          console,
          Uint8Array,
          Int8Array,
          Uint32Array,
          ArrayBuffer,
          DataView,
          TextEncoder,
          TextDecoder,
        };
        sandbox.globalThis = sandbox;
        vmMod.runInNewContext(source, sandbox);
      });
    };

    await runShortcutWithParam("short inline clip text");
    await runShortcutWithParam("BLOB_PAYLOAD_".repeat(6000)); // > 64 KiB -> PUT /v1/clip/blob

    expect(sentRequests.length).toBe(2);
    expect(sentRequests[0]?.url).toBe("https://sync.example.com/v1/clip");
    expect(sentRequests[0]?.method).toBe("POST");
    expect(sentRequests[0]?.headers["X-MyNote-Client-Version"]).toBe("0.7.16");

    expect(sentRequests[1]?.url).toBe("https://sync.example.com/v1/clip/blob");
    expect(sentRequests[1]?.method).toBe("PUT");
    expect(sentRequests[1]?.headers["X-MyNote-Client-Version"]).toBe("0.7.16");
  });
});
