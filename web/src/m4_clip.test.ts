import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { MyNoteApp } from "./app";
import {
  CLIP_DEVICE_NAMES_STORAGE_KEY,
  CLIP_DRAWER_DEFAULT_WIDTH,
  CLIP_DRAWER_MAX_VIEWPORT_RATIO,
  CLIP_DRAWER_MAX_WIDTH,
  CLIP_DRAWER_MIN_WIDTH,
  CLIP_DRAWER_WIDTH_STORAGE_KEY,
  ClipDrawerController,
} from "./components/clipDrawer";
import { formatDeviceName } from "./i18n";
import { MobilePwaApp } from "./pwa/pwaApp";
import { LocalApiError, type LocalApiClient } from "./api";
import type {
  BlockDto,
  BootstrapResponse,
  BufferDto,
  ClipItemDto,
  DeviceInfoDto,
  LocalWsFrame,
  SyncStatusDto,
} from "./types";
import {
  PWA_ALL_STORES,
  clearAllPwaStorage,
  clearClipItemsIdb,
  deleteClipItemIdb,
  getLastClipId,
  loadClipItems,
  loadCredentials,
  openPwaDb,
  saveClipItems,
  saveCredentials,
  setLastClipId,
  type CiphertextClipItem,
  type PwaCredentials,
} from "./pwa/idb";
import {
  SHARE_HANDOFF_CACHE,
  SHARE_HANDOFF_URL,
  consumeShareHandoffCache,
} from "./pwa/shareHandoff";
import {
  deleteCloudClip,
  getCloudClipBlob,
  listCloudClips,
  postCloudClip,
  putCloudClipBlob,
} from "./pwa/cloudApi";
import { WasmClipCodec, bytesToB64, initPwaWasmSync } from "./wasm/pwa";
import { computeSha256Hex, isSafeThumbDataUrl, validateClipImageFile } from "./clipUtils";

// Forbidden UI emoji code points checked without embedding literal glyphs (`ARCH-06`).
const FORBIDDEN_EMOJIS = ["\u{1F512}", "\u{1F513}", "\u26A1", "\u26A0", "\u{1F5BC}"];

// Minimal valid 1x1 PNG (67 bytes) for real binary round-trip tests.
const SAMPLE_PNG_BYTES = new Uint8Array([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
  0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
  0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
  0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
  0x42, 0x60, 0x82,
]);

// --- Lightweight in-memory IDBFactory shim for testing real `web/src/pwa/idb.ts` in happy-dom ---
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
    const obj = arr as unknown as DOMStringList & { contains(v: string): boolean; item(i: number): string | null };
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
              index(idxName: string) {
                const kp = st.indexes.get(idxName);
                if (!kp) throw new Error(`Missing index: ${idxName}`);
                return { name: idxName, keyPath: kp };
              },
              get(key: IDBValidKey) {
                return makeReq(st.records.get(String(key)));
              },
              getAll() {
                return makeReq([...st.records.values()]);
              },
              put(value: unknown, key?: IDBValidKey) {
                let k: string;
                if (st.keyPath && value && typeof value === "object") {
                  k = String((value as Record<string, unknown>)[st.keyPath]);
                } else {
                  k = String(key);
                }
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

interface ShortcutsModule {
  encryptMnc1Meta(opts: {
    clipKey: Uint8Array;
    clipKid: string;
    clipId: string;
    deviceId: string;
    meta: Record<string, unknown> | string;
    ephemeral?: boolean;
  }): Uint8Array;
  decryptMnc1Meta(opts: {
    clipKey: Uint8Array;
    clipKid: string;
    clipId: string;
    deviceId: string;
    envelope: Uint8Array;
    ephemeral?: boolean;
  }): Record<string, unknown>;
  encryptMnc1Blob(opts: {
    clipKey: Uint8Array;
    clipKid: string;
    clipId: string;
    deviceId: string;
    bytes: Uint8Array;
  }): Uint8Array;
  decryptMnc1Blob(opts: {
    clipKey: Uint8Array;
    clipKid: string;
    clipId: string;
    deviceId: string;
    envelope: Uint8Array;
  }): Uint8Array;
  prepareClipUpload(opts: {
    clipKey: Uint8Array;
    clipKid: string;
    deviceId: string;
    kind: "text" | "image";
    mime?: string;
    text?: string | null;
    rawBytes?: Uint8Array | null;
    ephemeral?: boolean;
    width?: number | null;
    height?: number | null;
  }): {
    mode: "inline" | "blob";
    method: "POST" | "PUT";
    path: string;
    clipId: string;
    meta: {
      v: number;
      kind: "text" | "image";
      mime: string;
      source_mode: string;
      created_at_ms: number;
      text: string | null;
      blob: { byte_size: number; sha256_hex: string; width: number | null; height: number | null } | null;
    };
    jsonBody?: {
      clip_id: string;
      clip_kid: string;
      kind: "text";
      ephemeral: boolean;
      meta_envelope_b64: string;
    };
    headers?: Record<string, string>;
    bodyBytes?: Uint8Array;
  };
  validateImageMime(mime: string): string;
  sha256Hex(bytes: Uint8Array): string;
  generateUlid(nowMs?: number): string;
  bytesToBase64(bytes: Uint8Array): string;
  base64ToBytes(b64: string): Uint8Array;
  parsePairingCode(code: string): { sync_url: string; pair_id: string; k_pair_b64u: string };
}

async function loadPwaWasmAndShortcuts(): Promise<ShortcutsModule> {
  const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
    readFileSync(p: string): Uint8Array;
  };
  const pathMod = (await import(/* @vite-ignore */ "node:" + "path")) as {
    resolve(...parts: string[]): string;
  };
  const modMod = (await import(/* @vite-ignore */ "node:" + "module")) as {
    createRequire(base: string): (id: string) => unknown;
  };

  const wasmBytes = fsMod.readFileSync("src/wasm/pkg-pwa/mynote_wasm_bg.wasm");
  initPwaWasmSync(new Uint8Array(wasmBytes));

  const req = modMod.createRequire(import.meta.url);
  const scriptPath = pathMod.resolve("../deploy/ios-shortcuts/mynote-clip-push.js");
  return req(scriptPath) as ShortcutsModule;
}

function makeDesktopClipMockApi(initialClips: ClipItemDto[] = []) {
  const buffers: BufferDto[] = [
    { id: "01BUF000000000000000000001", name: "scratch", position: "a0", updated_at_ms: 1000 },
  ];
  const blocks: BlockDto[] = [
    {
      id: "01BLK000000000000000000001",
      buffer_id: buffers[0].id,
      position: "a0",
      lang: "text",
      is_locked: false,
      has_unlocked_concurrent_version: false,
      public_hint: null,
      head_op_ids: ["01OP0000000000000000000001"],
      display_op_id: "01OP0000000000000000000001",
      has_conflict: false,
      content: "hello",
      versions: [
        {
          op_id: "01OP0000000000000000000001",
          hlc: "000000000001000-00000-dev_mac0000000001",
          device_id: "dev_mac0000000001",
          actor: "human",
          is_display: true,
          is_locked: false,
          key_id: "01KEY000000000000000000001",
          content: "hello",
        },
      ],
      updated_at_ms: 1000,
    },
  ];
  let clips: ClipItemDto[] = [...initialClips];
  let hasUndo = false;
  let watchEnabled = false;
  let watchPaused = false;
  let autoApplyMirror: "inbox-only" | "auto-apply" = "inbox-only";
  let wsListener: ((frame: LocalWsFrame) => void) | null = null;
  let seq = 1;

  const calls = {
    pushText: [] as Array<{ text: string; ephemeral?: boolean }>,
    pushImage: [] as Array<{ mime: string; data_b64: string }>,
    getBlob: [] as string[],
    apply: [] as string[],
    promote: [] as Array<{ clipId: string; bufferId?: string }>,
    del: [] as string[],
    clear: 0,
    undo: 0,
    patchWatch: [] as Array<{ paused?: boolean; enabled?: boolean; auto_apply_mirror?: string }>,
  };

  const status: SyncStatusDto = {
    sync_state: "synced",
    epoch: "00000000-0000-4000-8000-000000000001",
    last_seq: 1,
    pending_ops: 0,
    blocked_ops: 0,
    clock_skew_ms: 0,
    key_self_check: { ok: true, last_run_ms: 1000, blocks_missing_key: 0 },
    trash: { count: 0, pending_confirm_count: 0, next_shred_ms: null },
    recovery_drill_due: false,
    last_recovery_drill_ms: 1000,
    last_local_backup_ms: 1000,
  };

  const api: LocalApiClient = {
    async bootstrap(): Promise<BootstrapResponse> {
      return {
        buffers: [...buffers],
        initial_buffer_id: buffers[0].id,
        blocks: [...blocks],
        sync_status: { ...status },
        vault_header: null,
        trash_count: 0,
        device_id: "dev_mac0000000001",
        last_hlc: null,
        sync_url: "https://sync.example.com",
      };
    },
    async listBlocks(bufferId) {
      return blocks.filter((b) => b.buffer_id === bufferId);
    },
    async createBlock(input) {
      seq++;
      const textContent = input.content ?? "";
      const created: BlockDto = {
        id: `01BLK00000000000000000000${seq}`,
        buffer_id: input.buffer_id,
        position: "z0",
        lang: input.lang ?? "text",
        is_locked: false,
        has_unlocked_concurrent_version: false,
        public_hint: null,
        head_op_ids: [`01OP000000000000000000000${seq}`],
        display_op_id: `01OP000000000000000000000${seq}`,
        has_conflict: false,
        content: textContent,
        versions: [
          {
            op_id: `01OP000000000000000000000${seq}`,
            hlc: `00000000000${seq}000-00000-dev_mac0000000001`,
            device_id: "dev_mac0000000001",
            actor: "human",
            is_display: true,
            is_locked: false,
            key_id: `01KEY00000000000000000000${seq}`,
            content: textContent,
          },
        ],
        updated_at_ms: Date.now(),
      };
      blocks.push(created);
      return created;
    },
    async patchBlock(id, input) {
      const found = blocks.find((b) => b.id === id)!;
      if (input.content !== undefined) found.content = input.content;
      return found;
    },
    async deleteBlock() {
      return { in_trash: true, shred_state: "scheduled", shred_not_before_ms: null };
    },
    async resolveBlock(id) {
      return blocks.find((b) => b.id === id)!;
    },
    async formatSnippet(input) {
      return { formatted: input.content };
    },
    async createBuffer(input) {
      const b: BufferDto = {
        id: `01BUF00000000000000000000${++seq}`,
        name: input.name,
        position: "z0",
        updated_at_ms: Date.now(),
      };
      buffers.push(b);
      return b;
    },
    async renameBuffer(id, name) {
      const b = buffers.find((x) => x.id === id)!;
      b.name = name;
      return b;
    },
    async deleteBuffer(id) {
      return buffers.find((x) => x.id === id) ?? buffers[0];
    },
    async syncNow() {
      return { ...status };
    },
    async listTrash() {
      return [];
    },
    async restoreTrash() {
      return blocks[0];
    },
    async getBlockHistory() {
      return [];
    },
    async getBlockHistoryOp() {
      throw new Error("not used");
    },
    async revertBlock() {
      return blocks[0];
    },
    async putVaultHeader(gen, blob_b64) {
      return { gen, blob_b64, updated_at_ms: Date.now() };
    },
    async lockBlock(id) {
      return blocks.find((b) => b.id === id)!;
    },
    async unlockBlock(id) {
      return blocks.find((b) => b.id === id)!;
    },
    async listClips(params) {
      const limit = params?.limit ?? 50;
      let filtered = params?.kind ? clips.filter((c) => c.kind === params.kind) : clips;
      if (params?.q && params.q.trim()) {
        const needle = params.q.trim().toLowerCase();
        filtered = filtered.filter(
          (c) =>
            (c.text_preview ?? "").toLowerCase().includes(needle) ||
            c.mime.toLowerCase().includes(needle) ||
            c.clip_id.toLowerCase().includes(needle),
        );
      }
      const total_count = filtered.length;
      if (params?.before_id) {
        const idx = filtered.findIndex((c) => c.clip_id === params.before_id);
        filtered = idx >= 0 ? filtered.slice(idx + 1) : [];
      }
      const page = filtered.slice(0, limit);
      return {
        items: page,
        has_more: filtered.length > limit,
        total_count,
        local_blob_bytes: 1024,
        cloud_quota: {
          used_bytes: 4_300_000_000,
          limit_bytes: 5 * 1024 * 1024 * 1024,
          item_count: total_count,
          item_limit: 1000,
        },
        has_undo: hasUndo,
        watch_enabled: watchEnabled,
        watch_paused: watchPaused,
        auto_apply_mirror: autoApplyMirror,
      };
    },
    async pushClipText(input) {
      calls.pushText.push({ text: input.text, ephemeral: input.ephemeral });
      const clip_id = `01CLIPTEXT000000000000000${++seq}`;
      if (input.ephemeral) {
        return { clip_id, ephemeral: true, delivered_to: 1, item: null };
      }
      const item: ClipItemDto = {
        clip_id,
        clip_kid: "01CKID00000000000000000001",
        device_id: "dev_mac0000000001",
        kind: "text",
        mime: "text/plain",
        source_mode: "explicit",
        created_at_ms: Date.now(),
        expires_at_ms: Date.now() + 7 * 86_400_000,
        text_preview: input.text,
        has_blob: false,
        blob_bytes: null,
        blob_sha256: null,
        width: null,
        height: null,
        thumb_mime: null,
        thumb_data_url: null,
        cached_locally: true,
      };
      clips = [item, ...clips];
      return { clip_id, ephemeral: false, item };
    },
    async pushClipImage(input) {
      calls.pushImage.push({ mime: input.mime, data_b64: input.data_b64 });
      const clip_id = `01CLIPIMG0000000000000000${++seq}`;
      const item: ClipItemDto = {
        clip_id,
        clip_kid: "01CKID00000000000000000001",
        device_id: "dev_mac0000000001",
        kind: "image",
        mime: input.mime,
        source_mode: "explicit",
        created_at_ms: Date.now(),
        expires_at_ms: Date.now() + 7 * 86_400_000,
        text_preview: null,
        has_blob: true,
        blob_bytes: SAMPLE_PNG_BYTES.length,
        blob_sha256: "a".repeat(64),
        width: input.width ?? 1,
        height: input.height ?? 1,
        thumb_mime: input.thumb_mime ?? "image/png",
        thumb_data_url: input.thumb_b64 ? `data:${input.thumb_mime ?? "image/png"};base64,${input.thumb_b64}` : null,
        cached_locally: true,
      };
      clips = [item, ...clips];
      return { clip_id, ephemeral: false, item };
    },
    async getClipBlob(clipId) {
      calls.getBlob.push(clipId);
      return {
        blob: new Blob([SAMPLE_PNG_BYTES], { type: "image/png" }),
        contentType: "image/png",
      };
    },
    async deleteClip(clipId) {
      calls.del.push(clipId);
      const before = clips.length;
      clips = clips.filter((c) => c.clip_id !== clipId);
      return { deleted_count: before - clips.length };
    },
    async clearClips(scope) {
      calls.clear++;
      const count = clips.length;
      if (scope !== "cloud") {
        clips = [];
      }
      return {
        deleted_count: count,
        scope: scope ?? "all",
        freed_bytes: 1024,
        cloud_quota: { used_bytes: 0, limit_bytes: 5 * 1024 * 1024 * 1024, item_count: 0, item_limit: 1000 },
      };
    },
    async pruneClips(input) {
      const matched = input.kind ? clips.filter((c) => c.kind === input.kind) : clips;
      if (!input.dry_run && input.scope !== "cloud") {
        clips = clips.filter((c) => !matched.includes(c));
      }
      return {
        dry_run: Boolean(input.dry_run),
        scope: input.scope,
        matched_count: matched.length,
        deleted_count: input.dry_run ? 0 : matched.length,
        freed_bytes: matched.length * 1024,
        cloud_quota: { used_bytes: 0, limit_bytes: 5 * 1024 * 1024 * 1024, item_count: clips.length, item_limit: 1000 },
      };
    },
    async applyClip(clipId) {
      calls.apply.push(clipId);
      hasUndo = true;
      return { applied: true, clip_id: clipId, has_undo: true };
    },
    async promoteClip(clipId, input) {
      calls.promote.push({ clipId, bufferId: input?.buffer_id });
      const target = clips.find((c) => c.clip_id === clipId);
      const promoted = await api.createBlock({
        buffer_id: input?.buffer_id ?? buffers[0].id,
        content: target?.text_preview ?? "",
        lang: input?.lang ?? "text",
      });
      return { block: promoted };
    },
    async undoClip() {
      calls.undo++;
      hasUndo = false;
      return { restored: true };
    },
    async patchClipWatch(input) {
      calls.patchWatch.push({ ...input });
      if (input.paused !== undefined) watchPaused = input.paused;
      if (input.enabled !== undefined) watchEnabled = input.enabled;
      if (input.auto_apply_mirror !== undefined) autoApplyMirror = input.auto_apply_mirror;
      return {
        watch_enabled: watchEnabled,
        watch_paused: watchPaused,
        auto_apply_mirror: autoApplyMirror,
      };
    },
    connectWs(onFrame) {
      wsListener = onFrame;
      return () => {
        wsListener = null;
      };
    },
  };

  return {
    api,
    calls,
    pushWs(frame: LocalWsFrame) {
      wsListener?.(frame);
    },
  };
}

describe("M4a-4: Desktop Clipboard UI, Mobile PWA Clipboard/IDB v2/ShareTarget, and iOS Scriptable Interop", () => {
  beforeEach(() => {
    document.body.innerHTML = '<div id="app"></div>';
    try {
      localStorage.clear();
    } catch {
      // happy-dom/node fallback
    }
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("1. Bidirectional wire interop: real Rust WasmClipCodec <-> deploy/ios-shortcuts/mynote-clip-push.js (meta, ephemeral, blob, SHA-256, SVG rejection)", async () => {
    const shortcuts = await loadPwaWasmAndShortcuts();
    const clipKey = new Uint8Array(32);
    for (let i = 0; i < 32; i++) clipKey[i] = (i * 17 + 11) & 0xff;
    const clipKid = "01JCK000000000000000000001";
    const iosDeviceId = "dev_iphone_shortcuts_01";
    const pwaDeviceId = "dev_pwa_iphone_00000002";

    const pwaCodec = new WasmClipCodec(pwaDeviceId, clipKid, clipKey);
    const iosCodec = new WasmClipCodec(iosDeviceId, clipKid, clipKey);

    try {
      // 1a. JS prepareClipUpload (inline short text, UTF-8 + CJK) -> Rust WasmClipCodec.decryptMeta
      const textUpload = shortcuts.prepareClipUpload({
        clipKey,
        clipKid,
        deviceId: iosDeviceId,
        kind: "text",
        text: "Hello my-note M4a-4 跨端剪贴板测试",
        ephemeral: false,
      });
      expect(textUpload.mode).toBe("inline");
      expect(textUpload.method).toBe("POST");
      expect(textUpload.path).toBe("/v1/clip");
      const metaEnvBytes = shortcuts.base64ToBytes(textUpload.jsonBody!.meta_envelope_b64);
      const decodedByWasm = JSON.parse(
        pwaCodec.decryptMeta(textUpload.clipId, iosDeviceId, false, metaEnvBytes),
      ) as { kind: string; mime: string; text?: string; source_mode: string };
      expect(decodedByWasm.kind).toBe("text");
      expect(decodedByWasm.mime).toBe("text/plain");
      expect(decodedByWasm.text).toBe("Hello my-note M4a-4 跨端剪贴板测试");
      expect(decodedByWasm.source_mode).toBe("explicit");

      // 1b. Ephemeral text: decrypts with ephemeral=true, MUST fail cross-channel replay with ephemeral=false
      const ephUpload = shortcuts.prepareClipUpload({
        clipKey,
        clipKid,
        deviceId: iosDeviceId,
        kind: "text",
        text: "ONE_TIME_OTP_998877",
        ephemeral: true,
      });
      expect(ephUpload.mode).toBe("inline");
      expect(ephUpload.jsonBody!.ephemeral).toBe(true);
      const ephEnvBytes = shortcuts.base64ToBytes(ephUpload.jsonBody!.meta_envelope_b64);
      const ephDecoded = JSON.parse(
        pwaCodec.decryptMeta(ephUpload.clipId, iosDeviceId, true, ephEnvBytes),
      ) as { text?: string };
      expect(ephDecoded.text).toBe("ONE_TIME_OTP_998877");
      expect(() => pwaCodec.decryptMeta(ephUpload.clipId, iosDeviceId, false, ephEnvBytes)).toThrow();

      // 1c. Reverse direction: Rust WasmClipCodec.encryptMeta -> JS decryptMnc1Meta
      const revClipId = shortcuts.generateUlid();
      const revMeta = {
        v: 1,
        kind: "text",
        mime: "text/plain",
        source_mode: "explicit",
        created_at_ms: 1764200000000,
        text: "From Rust WASM to iOS Scriptable",
        blob: null,
      };
      const wasmMetaEnv = pwaCodec.encryptMeta(revClipId, JSON.stringify(revMeta), false);
      const jsDecodedMeta = shortcuts.decryptMnc1Meta({
        clipKey,
        clipKid,
        clipId: revClipId,
        deviceId: pwaDeviceId,
        envelope: wasmMetaEnv,
        ephemeral: false,
      });
      expect(jsDecodedMeta.text).toBe("From Rust WASM to iOS Scriptable");

      // 1d. Long text (> 64 KiB) switches automatically to streaming PUT /v1/clip/blob + 240-char preview + SHA-256
      const longText = "LONG_CLIP_LINE_".repeat(5000); // 75,000 bytes > 65,536
      const longUpload = shortcuts.prepareClipUpload({
        clipKey,
        clipKid,
        deviceId: iosDeviceId,
        kind: "text",
        text: longText,
      });
      expect(longUpload.mode).toBe("blob");
      expect(longUpload.method).toBe("PUT");
      expect(longUpload.path).toBe("/v1/clip/blob");
      const longMetaEnv = shortcuts.base64ToBytes(longUpload.headers!["X-Clip-Meta-B64"]);
      const longMeta = JSON.parse(
        pwaCodec.decryptMeta(longUpload.clipId, iosDeviceId, false, longMetaEnv),
      ) as { text: string; blob: { sha256_hex: string; byte_size: number } };
      expect(longMeta.text.length).toBeLessThanOrEqual(240);
      expect(longMeta.blob.byte_size).toBe(longText.length);
      const longPlainBytes = pwaCodec.decryptBlob(longUpload.clipId, iosDeviceId, longUpload.bodyBytes!);
      expect(new TextDecoder().decode(longPlainBytes)).toBe(longText);
      expect(await computeSha256Hex(longPlainBytes)).toBe(longMeta.blob.sha256_hex);

      // 1e. Binary PNG image: JS prepareClipUpload -> Rust decryptBlob & reverse Rust encryptBlob -> JS decryptMnc1Blob
      const imgUpload = shortcuts.prepareClipUpload({
        clipKey,
        clipKid,
        deviceId: iosDeviceId,
        kind: "image",
        mime: "image/png",
        rawBytes: SAMPLE_PNG_BYTES,
        width: 1,
        height: 1,
      });
      expect(imgUpload.mode).toBe("blob");
      expect(imgUpload.headers!["X-Clip-Kind"]).toBe("image");
      expect(imgUpload.headers!["Content-Type"]).toBe("application/octet-stream");
      const decodedImgBytes = pwaCodec.decryptBlob(imgUpload.clipId, iosDeviceId, imgUpload.bodyBytes!);
      expect(Array.from(decodedImgBytes)).toEqual(Array.from(SAMPLE_PNG_BYTES));
      expect(await computeSha256Hex(decodedImgBytes)).toBe(imgUpload.meta.blob!.sha256_hex);

      const wasmBlobEnv = iosCodec.encryptBlob(revClipId, SAMPLE_PNG_BYTES);
      const jsDecodedBlob = shortcuts.decryptMnc1Blob({
        clipKey,
        clipKid,
        clipId: revClipId,
        deviceId: iosDeviceId,
        envelope: wasmBlobEnv,
      });
      expect(Array.from(jsDecodedBlob)).toEqual(Array.from(SAMPLE_PNG_BYTES));

      // 1f. SVG strictly blocked on BOTH iOS Scriptable JS and Rust WasmClipCodec (`SEC-09`)
      expect(() =>
        shortcuts.prepareClipUpload({
          clipKey,
          clipKid,
          deviceId: iosDeviceId,
          kind: "image",
          mime: "image/svg+xml",
          rawBytes: new TextEncoder().encode("<svg onload=alert(1)/>"),
        }),
      ).toThrow();
      expect(() =>
        pwaCodec.encryptMeta(
          revClipId,
          JSON.stringify({
            v: 1,
            kind: "image",
            mime: "image/svg+xml",
            source_mode: "explicit",
            created_at_ms: 1764200000000,
          }),
          false,
        ),
      ).toThrow();

      // 1g. Pairing code parser check (matches Rust WasmSyncEngine.parsePairingCode!) + WasmClipCodec.zeroize()
      const pairPayloadB64u = bytesToB64(
        new TextEncoder().encode(
          JSON.stringify({
            u: "https://sync.example.com",
            p: "01ARZ3NDEKTSV4RRFFQ69G5FAV",
            k: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
          }),
        ),
      )
        .replace(/\+/g, "-")
        .replace(/\//g, "_")
        .replace(/=+$/g, "");
      const pairCode = `mynote-pair:v1:${pairPayloadB64u}`;
      const parsedPair = shortcuts.parsePairingCode(pairCode);
      expect(parsedPair.sync_url).toBe("https://sync.example.com");
      expect(parsedPair.pair_id).toBe("01ARZ3NDEKTSV4RRFFQ69G5FAV");
      expect(parsedPair.k_pair_b64u).toBe("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");

      pwaCodec.zeroize();
      expect(pwaCodec.isZeroized()).toBe(true);
      expect(() => pwaCodec.encryptBlob(revClipId, SAMPLE_PNG_BYTES)).toThrow();
    } finally {
      pwaCodec.free();
      iosCodec.free();
    }
  });

  it("2. Desktop ClipDrawer & MyNoteApp: 100-item list, SVG block, bitmap preview/revokeObjectURL, promote/apply/undo/watch, WS clip_changed & CLIP_SECRET_BLOCKED, zero emojis/inline styles", async () => {
    const validPngThumb = `data:image/png;base64,${bytesToB64(SAMPLE_PNG_BYTES)}`;
    const maliciousSvgThumb = `data:image/svg+xml;base64,${btoa("<svg onload=alert(1)/>")}`;

    const initialClips: ClipItemDto[] = [
      {
        clip_id: "01CLIP00000000000000000001",
        clip_kid: "01CKID00000000000000000001",
        device_id: "dev_mac0000000001",
        kind: "text",
        mime: "text/plain",
        source_mode: "explicit",
        created_at_ms: 1764200005000,
        expires_at_ms: 1764804805000,
        text_preview: "Pinned desktop clip note",
        has_blob: false,
        blob_bytes: null,
        blob_sha256: null,
        width: null,
        height: null,
        thumb_mime: null,
        thumb_data_url: null,
        cached_locally: true,
      },
      {
        clip_id: "01CLIP00000000000000000002",
        clip_kid: "01CKID00000000000000000001",
        device_id: "dev_iphone00000001",
        kind: "image",
        mime: "image/png",
        source_mode: "explicit",
        created_at_ms: 1764200004000,
        expires_at_ms: 1764804804000,
        text_preview: null,
        has_blob: true,
        blob_bytes: SAMPLE_PNG_BYTES.length,
        blob_sha256: "b".repeat(64),
        width: 1,
        height: 1,
        thumb_mime: "image/png",
        thumb_data_url: validPngThumb,
        cached_locally: true,
      },
      {
        clip_id: "01CLIP00000000000000000003",
        clip_kid: "01CKID00000000000000000001",
        device_id: "dev_bad00000000001",
        kind: "image",
        mime: "image/png",
        source_mode: "explicit",
        created_at_ms: 1764200003000,
        expires_at_ms: 1764804803000,
        text_preview: null,
        has_blob: true,
        blob_bytes: 120,
        blob_sha256: "c".repeat(64),
        width: 10,
        height: 10,
        thumb_mime: "image/svg+xml",
        thumb_data_url: maliciousSvgThumb,
        cached_locally: false,
      },
    ];

    expect(isSafeThumbDataUrl(validPngThumb)).toBe(true);
    expect(isSafeThumbDataUrl(maliciousSvgThumb)).toBe(false);
    expect(validateClipImageFile("image/svg+xml", 100)).toEqual({
      ok: false,
      reason: "svg",
      mime: "image/svg+xml",
    });

    const createdUrls: string[] = [];
    const revokedUrls: string[] = [];
    vi.spyOn(URL, "createObjectURL").mockImplementation(() => {
      const u = `blob:test-clip-${createdUrls.length + 1}`;
      createdUrls.push(u);
      return u;
    });
    vi.spyOn(URL, "revokeObjectURL").mockImplementation((u) => {
      revokedUrls.push(u);
    });

    const { api, calls, pushWs } = makeDesktopClipMockApi(initialClips);
    const root = document.getElementById("app")!;
    const app = new MyNoteApp(root, api);
    await app.start();
    await new Promise((r) => setTimeout(r, 20));

    // Startup hydrates clipboard badge count and visible label before opening the drawer
    const inboxBtn = root.querySelector<HTMLButtonElement>('[data-testid="clip-inbox-btn"]')!;
    expect(inboxBtn).not.toBeNull();
    expect(inboxBtn.querySelector(".btn-label")?.textContent).toBeTruthy();
    expect(inboxBtn.querySelector(".trash-badge-num")?.textContent).toBe("3");

    // Quiet shortcut hints render below stream-add-block and open the Shortcuts modal
    const streamHints = root.querySelector<HTMLElement>('[data-testid="stream-shortcut-hints"]');
    expect(streamHints).not.toBeNull();
    root.querySelector<HTMLButtonElement>('[data-testid="stream-shortcuts-btn"]')!.click();
    const shortcutsBackdrop = root.querySelector<HTMLElement>('[data-testid="shortcuts-modal-backdrop"]')!;
    expect(shortcutsBackdrop.classList.contains("hidden")).toBe(false);
    expect(root.querySelector('[data-testid="shortcuts-modal"]')?.textContent).toContain("Switch to previous / next block");
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "/", code: "Slash", metaKey: true }));
    expect(shortcutsBackdrop.classList.contains("hidden")).toBe(true);

    // Mod+\ toggles the Clipboard drawer open
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "\\", code: "Backslash", metaKey: true }));
    await new Promise((r) => setTimeout(r, 30));

    const drawer = root.querySelector<HTMLElement>('[data-testid="clip-drawer"]')!;
    expect(drawer.classList.contains("hidden")).toBe(false);

    // Bitmap thumbnail renders; malicious SVG data URL thumbnail MUST NOT render <img>
    const validCard = drawer.querySelector<HTMLElement>('[data-clip-id="01CLIP00000000000000000002"]')!;
    expect(validCard.querySelector<HTMLImageElement>("img.clip-thumb-img")?.src).toBe(validPngThumb);
    const badThumbCard = drawer.querySelector<HTMLElement>('[data-clip-id="01CLIP00000000000000000003"]')!;
    expect(badThumbCard.querySelector("img")).toBeNull();

    // Promote button exists on text item, ABSENT on image item
    expect(drawer.querySelector('[data-testid="clip-promote-01CLIP00000000000000000001"]')).not.toBeNull();
    expect(drawer.querySelector('[data-testid="clip-promote-01CLIP00000000000000000002"]')).toBeNull();

    // Promote text item -> calls promoteClip
    drawer.querySelector<HTMLButtonElement>('[data-testid="clip-promote-01CLIP00000000000000000001"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(calls.promote.length).toBe(1);
    expect(calls.promote[0].clipId).toBe("01CLIP00000000000000000001");

    // Apply -> enables Undo -> click Undo
    drawer.querySelector<HTMLButtonElement>('[data-testid="clip-apply-01CLIP00000000000000000001"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(calls.apply).toEqual(["01CLIP00000000000000000001"]);
    const undoBtn = drawer.querySelector<HTMLButtonElement>('[data-testid="clip-undo-btn"]')!;
    expect(undoBtn.disabled).toBe(false);
    undoBtn.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(calls.undo).toBe(1);

    // Preview Full Image -> fetches on-demand blob -> creates objectURL -> closing revokes objectURL
    drawer.querySelector<HTMLButtonElement>('[data-testid="clip-preview-01CLIP00000000000000000002"]')!.click();
    await new Promise((r) => setTimeout(r, 30));
    expect(calls.getBlob).toContain("01CLIP00000000000000000002");
    const previewModal = root.querySelector<HTMLElement>('[data-testid="clip-preview-modal"]')!;
    expect(previewModal).not.toBeNull();
    expect(previewModal.querySelector<HTMLImageElement>("img")?.src).toBe("blob:test-clip-1");
    previewModal.querySelector<HTMLButtonElement>('[data-testid="clip-preview-close"]')!.click();
    expect(revokedUrls).toContain("blob:test-clip-1");

    // Save As downloads blob and revokes URL
    drawer.querySelector<HTMLButtonElement>('[data-testid="clip-save-01CLIP00000000000000000002"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(revokedUrls.length).toBeGreaterThanOrEqual(2);

    // Send ephemeral text
    const textInput = drawer.querySelector<HTMLTextAreaElement>('[data-testid="clip-send-text"]')!;
    const ephCheck = drawer.querySelector<HTMLInputElement>('[data-testid="clip-send-ephemeral"]')!;
    textInput.value = "Quick send from desktop";
    ephCheck.checked = true;
    drawer.querySelector<HTMLButtonElement>('[data-testid="clip-send-submit"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(calls.pushText).toEqual([{ text: "Quick send from desktop", ephemeral: true }]);

    // Reject SVG upload via file picker -> visible error notice, ZERO pushClipImage calls
    const fileInput = drawer.querySelector<HTMLInputElement>('[data-testid="clip-send-image"]')!;
    const svgFile = new File(["<svg onload=alert(1)/>"], "evil.svg", { type: "image/svg+xml" });
    Object.defineProperty(fileInput, "files", { value: [svgFile], configurable: true });
    fileInput.dispatchEvent(new Event("change"));
    await new Promise((r) => setTimeout(r, 20));
    const errEl = drawer.querySelector<HTMLElement>('[data-testid="clip-error"]')!;
    expect(errEl.classList.contains("hidden")).toBe(false);
    expect(calls.pushImage.length).toBe(0);

    // Reject SVG paste too -> ZERO pushClipImage calls
    const pasteEv = new Event("paste", { bubbles: true, cancelable: true }) as ClipboardEvent;
    Object.defineProperty(pasteEv, "clipboardData", {
      value: {
        items: [{ kind: "file", type: "image/svg+xml", getAsFile: () => svgFile }],
      },
    });
    textInput.dispatchEvent(pasteEv);
    await new Promise((r) => setTimeout(r, 20));
    expect(calls.pushImage.length).toBe(0);

    // Auto-Watch defaults OFF (secondary pause/mode controls hidden until enabled)
    const watchBtn = drawer.querySelector<HTMLButtonElement>('[data-testid="clip-watch-toggle"]')!;
    const watchPauseBtn = drawer.querySelector<HTMLButtonElement>('[data-testid="clip-watch-pause"]')!;
    const watchModeBtn = drawer.querySelector<HTMLButtonElement>('[data-testid="clip-watch-mode"]')!;
    expect(watchBtn.getAttribute("aria-pressed")).toBe("false");
    expect(watchPauseBtn.classList.contains("hidden")).toBe(true);
    expect(watchModeBtn.classList.contains("hidden")).toBe(true);

    // Enable Auto-Watch -> pause & mode controls appear -> toggle pause & switch to auto-apply -> disable
    watchBtn.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(watchBtn.getAttribute("aria-pressed")).toBe("true");
    expect(watchPauseBtn.classList.contains("hidden")).toBe(false);
    expect(watchModeBtn.classList.contains("hidden")).toBe(false);

    watchPauseBtn.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(watchPauseBtn.getAttribute("aria-pressed")).toBe("true");

    watchModeBtn.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(watchModeBtn.dataset.mode).toBe("auto-apply");

    watchBtn.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(watchBtn.getAttribute("aria-pressed")).toBe("false");
    expect(watchPauseBtn.classList.contains("hidden")).toBe(true);

    expect(calls.patchWatch).toEqual([
      { enabled: true, paused: false },
      { paused: true },
      { auto_apply_mirror: "auto-apply" },
      { enabled: false, paused: false },
    ]);

    // Delete single clip & Clear All
    drawer.querySelector<HTMLButtonElement>('[data-testid="clip-delete-01CLIP00000000000000000003"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(calls.del).toEqual(["01CLIP00000000000000000003"]);

    // WS clip_changed live update with 105 items retains ALL 105 items (unbounded desktop archive, D8′)
    const manyItems: ClipItemDto[] = Array.from({ length: 105 }, (_, idx) => ({
      clip_id: `01CLIPBULK${String(idx).padStart(16, "0")}`,
      clip_kid: "01CKID00000000000000000001",
      device_id: "dev_mac0000000001",
      kind: "text",
      mime: "text/plain",
      source_mode: "explicit",
      created_at_ms: 1764201000000 + idx,
      expires_at_ms: 1764900000000,
      text_preview: `Item #${idx}`,
      has_blob: false,
      blob_bytes: null,
      blob_sha256: null,
      width: null,
      height: null,
      thumb_mime: null,
      thumb_data_url: null,
      cached_locally: true,
    }));
    pushWs({
      type: "clip_changed",
      upserted: manyItems,
      deleted_ids: [],
      cleared: true,
      watch_paused: false,
    });
    expect(drawer.querySelectorAll('[data-testid="clip-list"] > .clip-item').length).toBe(105);

    // D8′ storage & 5 GiB cloud quota bar (>= 80% shows warning, ZERO inline style attributes)
    const quotaMeter = drawer.querySelector<HTMLProgressElement>('[data-testid="clip-quota-meter"]');
    expect(quotaMeter).not.toBeNull();
    expect(quotaMeter!.classList.contains("is-warn")).toBe(true);
    expect(drawer.querySelector('[data-testid="clip-quota-warn"]')).not.toBeNull();

    // D8′ manual cleanup panel: open -> preview -> run
    drawer.querySelector<HTMLButtonElement>('[data-testid="clip-cleanup-btn"]')!.click();
    const cleanupPanel = drawer.querySelector<HTMLElement>('[data-testid="clip-cleanup-panel"]')!;
    expect(cleanupPanel.classList.contains("hidden")).toBe(false);
    drawer.querySelector<HTMLButtonElement>('[data-testid="clip-cleanup-preview-btn"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(drawer.querySelector<HTMLElement>('[data-testid="clip-cleanup-preview"]')!.classList.contains("hidden")).toBe(false);

    // Clear All button
    drawer.querySelector<HTMLButtonElement>('[data-testid="clip-clear-btn"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(calls.clear).toBe(1);
    expect(drawer.querySelectorAll('[data-testid="clip-list"] > .clip-item').length).toBe(0);

    // WS alert CLIP_SECRET_BLOCKED displays alert banner
    pushWs({
      type: "alert",
      code: "CLIP_SECRET_BLOCKED",
      details: { reason: "Blocked secret pattern" },
    });
    const alertBanner = root.querySelector<HTMLElement>('.alert-banner[data-code="CLIP_SECRET_BLOCKED"]')!;
    expect(alertBanner).not.toBeNull();
    expect(alertBanner.textContent?.toLowerCase()).toContain("secret");

    // Strict CSP & emoji hygiene: ZERO inline style attributes & ZERO forbidden UI emojis inside clip drawer
    expect(drawer.querySelectorAll("[style]").length).toBe(0);
    for (const emoji of FORBIDDEN_EMOJIS) {
      expect(root.textContent ?? "").not.toContain(emoji);
    }

    app.destroy();
  });

  it("3. Mobile PWA IndexedDB v2 (7 stores + ciphertext-only clip_items + 100-item cap + clearAllPwaStorage) & share_target handoff cleanup", async () => {
    const { factory, databases } = createFakeIdbFactory();
    const origIdb = globalThis.indexedDB;
    Object.defineProperty(globalThis, "indexedDB", { value: factory, configurable: true });

    try {
      // 3a. Open DB v2 -> exact 7 object stores & clip_items by_created index
      const db = await openPwaDb();
      const storeNames = Array.from(db.objectStoreNames).sort();
      expect(storeNames).toEqual([...PWA_ALL_STORES].sort());
      expect(storeNames.length).toBe(7);
      const tx = db.transaction("clip_items", "readonly");
      const idx = tx.objectStore("clip_items").index("by_created");
      expect(idx.keyPath).toEqual(["created_at_ms", "clip_id"]);
      db.close();

      // 3b. PwaCredentials with scope="read+clip" & clip_key stored encrypted inside creds_wrapped (non-extractable key)
      const creds: PwaCredentials = {
        device_id: "dev_pwa_01",
        device_token: "SECRET_DEVICE_TOKEN_NEVER_PLAINTEXT",
        sync_url: "https://sync.example.com",
        smks: [{ smk_kid: "01SMK1", smk_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }],
        scope: "read+clip",
        clip_key: {
          clip_kid: "01CKID1",
          clip_key_b64: "SECRET_CLIP_KEY_NEVER_PLAINTEXT_0123456789==",
          gen: 2,
        },
      };
      await saveCredentials(creds);
      const loadedCreds = await loadCredentials();
      expect(loadedCreds).toEqual(creds);

      // Verify raw IDB dump does NOT contain plaintext token or ClipKey and CryptoKey is non-extractable
      const rawDb = databases.get("mynote_pwa_v1")!;
      const wrapKey = rawDb.stores.get("device_keystore")!.records.get("device_wrap_key") as CryptoKey;
      expect(wrapKey.extractable).toBe(false);
      const rawMetaDump = JSON.stringify([...rawDb.stores.get("meta")!.records.entries()]);
      expect(rawMetaDump).not.toContain("SECRET_DEVICE_TOKEN_NEVER_PLAINTEXT");
      expect(rawMetaDump).not.toContain("SECRET_CLIP_KEY_NEVER_PLAINTEXT");

      // 3c. saveClipItems strips any tainted plaintext/thumbnail/blob fields (`SEC-08`) and incrementally retains up to 200 unexpired items
      const future = Date.now() + 86_400_000;
      const taintedBatch = Array.from({ length: 205 }, (_, i) => ({
        clip_id: `01CLIPIDB${String(i).padStart(17, "0")}`,
        clip_kid: "01CKID1",
        device_id: "dev_mac",
        kind: "text" as const,
        created_at_ms: 1764200000000 + i,
        expires_at_ms: future,
        meta_envelope_b64: "TU5DMV9DSVBIRVJURVhU",
        has_blob: false,
        blob_bytes: null,
        // Deliberately inject disallowed plaintext fields to prove they are stripped before IDB write!
        plaintext: `LEAKED_PLAINTEXT_${i}`,
        text_preview: `LEAKED_PREVIEW_${i}`,
        thumb_data_url: "data:image/png;base64,LEAKED_THUMB",
        blob_raw: new Uint8Array([1, 2, 3]),
      })) as unknown as CiphertextClipItem[];

      const saved = await saveClipItems(taintedBatch);
      expect(saved.length).toBe(200);
      const loaded = await loadClipItems();
      expect(loaded.length).toBe(200);
      // Sorted newest first
      expect(loaded[0].created_at_ms).toBe(1764200000204);
      const clipDump = JSON.stringify([...rawDb.stores.get("clip_items")!.records.values()]);
      expect(clipDump).not.toContain("LEAKED_PLAINTEXT");
      expect(clipDump).not.toContain("LEAKED_PREVIEW");
      expect(clipDump).not.toContain("LEAKED_THUMB");
      expect(clipDump).not.toContain("blob_raw");

      // Delete single clip, last_clip_id cursor, clearClipItemsIdb, and clearAllPwaStorage
      await deleteClipItemIdb(loaded[0].clip_id);
      expect((await loadClipItems()).length).toBe(199);
      await setLastClipId(loaded[1].clip_id);
      expect(await getLastClipId()).toBe(loaded[1].clip_id);
      await clearClipItemsIdb();
      expect((await loadClipItems()).length).toBe(0);

      await saveClipItems(taintedBatch.slice(0, 3));
      expect((await loadClipItems()).length).toBe(3);
      await clearAllPwaStorage();
      for (const storeName of PWA_ALL_STORES) {
        expect(rawDb.stores.get(storeName)!.records.size).toBe(0);
      }
    } finally {
      Object.defineProperty(globalThis, "indexedDB", { value: origIdb, configurable: true });
    }

    // 3d. share_target handoff cache consumption ALWAYS deletes transient cache (`SEC-08`)
    const cacheMap = new Map<string, Map<string, Response>>();
    const deletedCaches: string[] = [];
    const fakeCaches = {
      async has(name: string) {
        return cacheMap.has(name);
      },
      async open(name: string) {
        if (!cacheMap.has(name)) cacheMap.set(name, new Map());
        const store = cacheMap.get(name)!;
        return {
          async match(key: string) {
            return store.get(key);
          },
          async put(key: string, res: Response) {
            store.set(key, res);
          },
          async delete(key: string) {
            return store.delete(key);
          },
        };
      },
      async delete(name: string) {
        deletedCaches.push(name);
        return cacheMap.delete(name);
      },
    };
    const origCaches = globalThis.caches;
    Object.defineProperty(globalThis, "caches", { value: fakeCaches, configurable: true });
    try {
      // Text handoff
      const c1 = await fakeCaches.open(SHARE_HANDOFF_CACHE);
      await c1.put(
        SHARE_HANDOFF_URL,
        new Response(JSON.stringify({ kind: "text", text: "Shared from Android" }), {
          headers: { "content-type": "application/json", "x-share-kind": "text" },
        }),
      );
      const res1 = await consumeShareHandoffCache();
      expect(res1).toEqual({ kind: "text", text: "Shared from Android" });
      expect(deletedCaches).toContain(SHARE_HANDOFF_CACHE);
      expect(cacheMap.has(SHARE_HANDOFF_CACHE)).toBe(false);

      // Bitmap image handoff
      const c2 = await fakeCaches.open(SHARE_HANDOFF_CACHE);
      await c2.put(
        SHARE_HANDOFF_URL,
        new Response(SAMPLE_PNG_BYTES, {
          headers: {
            "content-type": "image/png",
            "x-share-kind": "image",
            "x-share-filename": "photo.png",
          },
        }),
      );
      const res2 = await consumeShareHandoffCache();
      expect(res2?.kind).toBe("image");
      if (res2?.kind === "image") {
        expect(res2.mime).toBe("image/png");
        expect(Array.from(res2.bytes)).toEqual(Array.from(SAMPLE_PNG_BYTES));
      }
      expect(cacheMap.has(SHARE_HANDOFF_CACHE)).toBe(false);

      // SVG error handoff still wipes cache
      const c3 = await fakeCaches.open(SHARE_HANDOFF_CACHE);
      await c3.put(
        SHARE_HANDOFF_URL,
        new Response(JSON.stringify({ kind: "error", code: "DISALLOWED_MIME", mime: "image/svg+xml" }), {
          headers: { "content-type": "application/json", "x-share-kind": "error" },
        }),
      );
      const res3 = await consumeShareHandoffCache();
      expect(res3).toEqual({ kind: "error", code: "DISALLOWED_MIME", mime: "image/svg+xml" });
      expect(cacheMap.has(SHARE_HANDOFF_CACHE)).toBe(false);
    } finally {
      Object.defineProperty(globalThis, "caches", { value: origCaches, configurable: true });
    }

    // 3e. Static checks on manifest.webmanifest & sw.js
    const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
      readFileSync(p: string, enc: string): string;
    };
    const manifest = JSON.parse(fsMod.readFileSync("public-pwa/manifest.webmanifest", "utf8")) as {
      share_target: {
        action: string;
        method: string;
        enctype: string;
        params: { files: Array<{ name: string; accept: string[] }> };
      };
    };
    expect(manifest.share_target.action).toBe("/clip-share");
    expect(manifest.share_target.method).toBe("POST");
    expect(manifest.share_target.enctype).toBe("multipart/form-data");
    expect(manifest.share_target.params.files[0].accept).toContain("image/png");
    expect(manifest.share_target.params.files[0].accept).not.toContain("image/svg+xml");

    const swJs = fsMod.readFileSync("public-pwa/sw.js", "utf8");
    expect(swJs).toContain('CACHE_NAME = "mynote-pwa-shell-v5"');
    expect(swJs).toContain("mynote-share-handoff");
    expect(swJs).toContain('url.pathname === "/clip-share"');
    expect(swJs).toContain('url.pathname.startsWith("/v1/")');
  });

  it("4. cloudApi.ts clip routes enforce redirect:'manual' (ARCH-05) and reject 302 redirects", async () => {
    const fetchCalls: Array<{ url: string; init: RequestInit | undefined }> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      fetchCalls.push({ url, init });
      if (url.includes("/302-test")) {
        return new Response("", { status: 302, headers: { location: "https://captive.invalid" } });
      }
      if (url.endsWith("/blob") && init?.method === "GET") {
        return new Response(new Uint8Array([0x4d, 0x4e, 0x43, 0x31]), {
          status: 200,
          headers: { "content-type": "application/octet-stream" },
        });
      }
      return new Response(JSON.stringify({ ok: true, items: [], deleted_count: 1, clip_id: "01C1", created_at_ms: 1, expires_at_ms: 2, ephemeral: false }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    await listCloudClips("https://sync.example.com", "tok", "01SINCE", 50);
    await postCloudClip("https://sync.example.com", "tok", {
      clip_id: "01C1",
      clip_kid: "01CK1",
      kind: "text",
      meta_envelope_b64: "AAA",
      ephemeral: false,
    });
    await putCloudClipBlob(
      "https://sync.example.com",
      "tok",
      {
        clipId: "01C2",
        clipKid: "01CK1",
        kind: "image",
        metaEnvelopeB64: "BBB",
      },
      new Uint8Array([1, 2, 3]),
    );
    const blobRes = await getCloudClipBlob("https://sync.example.com", "tok", "01C2");
    expect(Array.from(blobRes.bytes)).toEqual([0x4d, 0x4e, 0x43, 0x31]);
    await deleteCloudClip("https://sync.example.com", "tok", "01C2");
    await deleteCloudClip("https://sync.example.com", "tok");

    expect(fetchCalls.length).toBe(6);
    for (const c of fetchCalls) {
      expect(c.init?.redirect).toBe("manual");
    }

    await expect(listCloudClips("https://sync.example.com/302-test", "tok")).rejects.toMatchObject({
      code: "REDIRECT_REFUSED",
    });
  });

  it("5. MobilePwaApp Clipboard tab: Notes strictly read-only (.ro-block textarea/contenteditable == 0) + iOS synchronous ClipboardItem Promise<Blob> PNG copy with WasmClipCodec & SHA-256 verification", async () => {
    await loadPwaWasmAndShortcuts();

    const clipKey = new Uint8Array(32).fill(7);
    const clipKid = "01CK00PWA00000000000000001";
    const devId = "dev_iphone_pwa_001";
    const codec = new WasmClipCodec(devId, clipKid, clipKey);
    const imgClipId = "01C000MG0PWA00000000000001";
    const txtClipId = "01C000TX0PWA00000000000002";
    const pngSha = await computeSha256Hex(SAMPLE_PNG_BYTES);
    const encryptedPngBlob = codec.encryptBlob(imgClipId, SAMPLE_PNG_BYTES);

    const pwaRoot = document.createElement("div");
    pwaRoot.className = "pwa-shell";
    document.body.appendChild(pwaRoot);

    const pwa = new MobilePwaApp(pwaRoot);
    const internals = pwa as unknown as {
      creds: PwaCredentials;
      buffers: Array<{ id: string; name: string; position: string; state: string; updated_at_ms: number }>;
      blocks: Array<Record<string, unknown>>;
      activeBufferId: string;
      clipCodec: WasmClipCodec | null;
      clipItemsCipher: CiphertextClipItem[];
      decryptClipsInRam(): void;
      render(): void;
    };

    internals.creds = {
      device_id: devId,
      device_token: "tok_pwa",
      sync_url: "https://sync.example.com",
      smks: [],
      scope: "read+clip",
      clip_key: { clip_kid: clipKid, clip_key_b64: bytesToB64(clipKey) },
    };
    internals.buffers = [{ id: "01BUF1", name: "notes", position: "a0", state: "active", updated_at_ms: 1000 }];
    internals.activeBufferId = "01BUF1";
    internals.blocks = [
      {
        id: "01BLK_RO",
        buffer_id: "01BUF1",
        position: "a0",
        lang: "text",
        public_hint: null,
        state: "active",
        is_locked: false,
        has_unlocked_concurrent_version: false,
        display_op_id: "01OP1",
        updated_at_ms: 1000,
        versions: [
          {
            op_id: "01OP1",
            hlc: "000000000001000-00000-dev_mac",
            device_id: "dev_mac",
            actor: "human",
            is_display: true,
            is_locked: false,
            key_id: "01K1",
            content: "Strictly read-only note body",
            mnb1_b64: null,
            mnw1_b64: null,
            body_state: "ok",
          },
        ],
      },
    ];
    const txtMetaEnv = codec.encryptMeta(
      txtClipId,
      JSON.stringify({
        v: 1,
        kind: "text",
        mime: "text/plain",
        source_mode: "explicit",
        created_at_ms: 1764200002000,
        text: "Decrypted RAM-only text clip",
        blob: null,
      }),
      false,
    );
    const imgMetaEnv = codec.encryptMeta(
      imgClipId,
      JSON.stringify({
        v: 1,
        kind: "image",
        mime: "image/png",
        source_mode: "explicit",
        created_at_ms: 1764200001000,
        text: null,
        blob: {
          byte_size: SAMPLE_PNG_BYTES.length,
          sha256_hex: pngSha,
          width: 1,
          height: 1,
          thumb_mime: "image/png",
          thumb_b64: bytesToB64(SAMPLE_PNG_BYTES),
        },
      }),
      false,
    );
    internals.clipCodec = codec;
    internals.clipItemsCipher = [
      {
        clip_id: txtClipId,
        clip_kid: clipKid,
        device_id: devId,
        kind: "text",
        created_at_ms: 1764200002000,
        expires_at_ms: 1764900000000,
        meta_envelope_b64: bytesToB64(txtMetaEnv),
        has_blob: false,
        blob_bytes: null,
      },
      {
        clip_id: imgClipId,
        clip_kid: clipKid,
        device_id: devId,
        kind: "image",
        created_at_ms: 1764200001000,
        expires_at_ms: 1764900000000,
        meta_envelope_b64: bytesToB64(imgMetaEnv),
        has_blob: true,
        blob_bytes: SAMPLE_PNG_BYTES.length,
      },
    ];
    internals.decryptClipsInRam();
    internals.render();

    // Notes tab is default and strictly read-only
    expect(pwaRoot.querySelectorAll(".ro-block textarea, .ro-block [contenteditable]").length).toBe(0);

    // Switch to Clipboard tab
    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-tab-clip"]')!.click();
    const clipView = pwaRoot.querySelector<HTMLElement>('[data-testid="pwa-clip-view"]')!;
    expect(clipView).not.toBeNull();
    expect(clipView.textContent).toContain("Decrypted RAM-only text clip");
    expect(clipView.querySelectorAll("[style]").length).toBe(0);
    for (const emoji of FORBIDDEN_EMOJIS) {
      expect(pwaRoot.textContent ?? "").not.toContain(emoji);
    }

    // Prepare deferred fetch & mock ClipboardItem / navigator.clipboard.write to prove SYNCHRONOUS invocation inside click
    let resolveFetch!: (res: Response) => void;
    const fetchPromise = new Promise<Response>((res) => {
      resolveFetch = res;
    });
    vi.spyOn(globalThis, "fetch").mockImplementation(() => fetchPromise);

    let capturedItems: Array<Record<string, Blob | Promise<Blob>>> = [];
    let writeCalledSynchronously = false;
    class FakeClipboardItem {
      data: Record<string, Blob | Promise<Blob>>;
      constructor(data: Record<string, Blob | Promise<Blob>>) {
        this.data = data;
      }
    }
    const origClipboardItem = globalThis.ClipboardItem;
    Object.defineProperty(globalThis, "ClipboardItem", { value: FakeClipboardItem, configurable: true });
    Object.defineProperty(navigator, "clipboard", {
      value: {
        write: vi.fn((items: FakeClipboardItem[]) => {
          writeCalledSynchronously = true;
          capturedItems = items.map((x) => x.data);
          return Promise.resolve();
        }),
        writeText: vi.fn(() => Promise.resolve()),
      },
      configurable: true,
    });

    try {
      // Click Copy on the image clip item — MUST invoke navigator.clipboard.write BEFORE fetch resolves!
      const copyImgBtn = clipView.querySelector<HTMLButtonElement>(`[data-testid="pwa-clip-copy-${imgClipId}"]`)!;
      copyImgBtn.click();
      expect(writeCalledSynchronously).toBe(true);
      expect(capturedItems.length).toBe(1);
      expect(capturedItems[0]["image/png"]).toBeInstanceOf(Promise);

      // Now settle the network response with encrypted MNC1 PNG blob
      resolveFetch(
        new Response(new Blob([new Uint8Array(encryptedPngBlob)]), {
          status: 200,
          headers: { "content-type": "application/octet-stream" },
        }),
      );
      const resolvedPngBlob = await capturedItems[0]["image/png"];
      expect(resolvedPngBlob).toBeInstanceOf(Blob);
      expect(resolvedPngBlob.type).toBe("image/png");
      const outBytes = new Uint8Array(await resolvedPngBlob.arrayBuffer());
      expect(Array.from(outBytes)).toEqual(Array.from(SAMPLE_PNG_BYTES));

      // SVG file upload rejected in PWA Clipboard composer with zero network calls
      const fetchMock = vi.spyOn(globalThis, "fetch");
      fetchMock.mockClear();
      const fileInput = clipView.querySelector<HTMLInputElement>('[data-testid="pwa-clip-file"]')!;
      const svgFile = new File(["<svg/>"], "x.svg", { type: "image/svg+xml" });
      Object.defineProperty(fileInput, "files", { value: [svgFile], configurable: true });
      fileInput.dispatchEvent(new Event("change"));
      await new Promise((r) => setTimeout(r, 20));
      expect(pwaRoot.querySelector<HTMLElement>('[data-testid="pwa-clip-error"]')?.classList.contains("hidden")).toBe(
        false,
      );
      expect(fetchMock).not.toHaveBeenCalled();
    } finally {
      Object.defineProperty(globalThis, "ClipboardItem", { value: origClipboardItem, configurable: true });
      pwa.destroy();
      pwaRoot.remove();
    }
  });

  it("11. Real Scriptable iOS runtime simulation: runs even when module.exports exists, handles interactive setup, and streams image file paths from args.shortcutParameter", async () => {
    const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
      readFileSync(p: string, enc?: string): string;
    };
    const pathMod = (await import(/* @vite-ignore */ "node:" + "path")) as {
      resolve(p: string): string;
    };
    const vmMod = (await import(/* @vite-ignore */ "node:" + "vm")) as {
      runInNewContext(code: string, sandbox: Record<string, unknown>): unknown;
    };

    const scriptSource = fsMod.readFileSync(pathMod.resolve("../deploy/ios-shortcuts/mynote-clip-push.js"), "utf8");
    const clipKeyB64 = btoa(String.fromCharCode(...Array.from(new Uint8Array(32).fill(0x5a))));
    const credsJson = JSON.stringify({
      sync_url: "https://note.example.com",
      device_id: "dev_iphone_sc_01",
      device_token: "mnt_test_clip_write_token",
      clip_kid: "01JCK000000000000000000099",
      clip_key_b64: clipKeyB64,
    });

    const keychainStore = new Map<string, string>();
    const alertsShown: string[] = [];
    const requestsSent: Array<{ url: string; method: string; body: unknown }> = [];
    let shortcutOutput: string | null = null;
    let scriptCompletedCount = 0;

    // Run 1: Inside Scriptable App (config.runsInApp = true, module.exports present!), empty Keychain -> interactive setup ONLY
    await new Promise<void>((resolveDone) => {
      class MockAlert {
        title = "";
        message = "";
        private fieldVal = credsJson;
        addTextField(_ph: string, _val: string) {}
        addAction(_t: string) {}
        addDestructiveAction(_t: string) {}
        addCancelAction(_t: string) {}
        textFieldValue(_i: number) {
          return this.fieldVal;
        }
        async presentAlert() {
          alertsShown.push(this.title);
          return 1; // "使用输入框内容保存"
        }
      }
      class MockRequest {
        url: string;
        method = "GET";
        headers: Record<string, string> = {};
        body: unknown = null;
        constructor(url: string) {
          this.url = url;
        }
        async loadJSON() {
          requestsSent.push({ url: this.url, method: this.method, body: this.body });
          return { ok: true };
        }
      }
      const sandbox: Record<string, unknown> = {
        module: { filename: "/iCloud/Scriptable/mynote-clip-push.js", exports: {} },
        config: { runsInApp: true },
        args: { shortcutParameter: null, fileURLs: [], images: [], plainTexts: [], urls: [] },
        Alert: MockAlert,
        Request: MockRequest,
        Pasteboard: { pasteString: () => "", copyString: () => {} },
        Keychain: {
          contains: (k: string) => keychainStore.has(k),
          get: (k: string) => keychainStore.get(k)!,
          set: (k: string, v: string) => keychainStore.set(k, v),
          remove: (k: string) => keychainStore.delete(k),
        },
        Script: {
          setShortcutOutput: (v: string) => {
            shortcutOutput = v;
          },
          complete: () => {
            scriptCompletedCount += 1;
            resolveDone();
          },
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
      vmMod.runInNewContext(scriptSource, sandbox);
    });

    expect(alertsShown).toEqual(["my-note 剪贴板配对", "配对成功"]);
    expect(keychainStore.has("mynote.clip.credentials.v1")).toBe(true);
    expect(requestsSent.length).toBe(0); // Setup MUST NOT upload clipboard text!
    expect(scriptCompletedCount).toBe(1);

    // Run 2: Invoked headless from iOS Shortcuts (`runsInApp = false`) with `args.shortcutParameter` = converted PNG file path
    alertsShown.length = 0;
    shortcutOutput = null;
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
          requestsSent.push({ url: this.url, method: this.method, body: this.body });
          return { ok: true };
        }
      }
      const tmpImgPath = "/private/var/mobile/Containers/Data/PluginKitPlugin/Converted.png";
      const sandbox: Record<string, unknown> = {
        module: { filename: "/iCloud/Scriptable/mynote-clip-push.js", exports: {} },
        config: { runsInApp: false },
        args: { shortcutParameter: tmpImgPath, fileURLs: [], images: [], plainTexts: [], urls: [] },
        Request: MockRequest,
        FileManager: {
          local: () => ({
            fileExists: (p: string) => p === tmpImgPath,
            read: () => ({ getBytes: () => Array.from(SAMPLE_PNG_BYTES) }),
          }),
        },
        Data: {
          fromFile: (p: string) => (p === tmpImgPath ? { getBytes: () => Array.from(SAMPLE_PNG_BYTES) } : null),
          fromBytes: (arr: number[]) => new Uint8Array(arr),
        },
        Image: {
          fromFile: () => ({ size: { width: 1, height: 1 } }),
        },
        UUID: {
          string: () => globalThis.crypto.randomUUID(),
        },
        Keychain: {
          contains: (k: string) => keychainStore.has(k),
          get: (k: string) => keychainStore.get(k)!,
          set: (k: string, v: string) => keychainStore.set(k, v),
        },
        Script: {
          setShortcutOutput: (v: string) => {
            shortcutOutput = v;
          },
          complete: () => {
            scriptCompletedCount += 1;
            resolveDone();
          },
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
      vmMod.runInNewContext(scriptSource, sandbox);
    });

    expect(alertsShown).toEqual([]); // Zero interactive alerts in headless Shortcut mode
    expect(requestsSent.length).toBe(1);
    expect(requestsSent[0].method).toBe("PUT");
    expect(requestsSent[0].url).toBe("https://note.example.com/v1/clip/blob");
    expect(shortcutOutput).toMatch(/^已发送 image\/png \(/);
  });

  it("12. ClipDrawer resizable width (#119): pointer drag, min/max viewport clamping, keyboard & dblclick reset, localStorage persistence, and zero inline [style] attributes", async () => {
    const origInnerWidth = window.innerWidth;
    Object.defineProperty(window, "innerWidth", {
      value: 1400,
      configurable: true,
      writable: true,
    });

    try {
      const { api } = makeDesktopClipMockApi([]);
      const standalone = new ClipDrawerController(api, {
        getActiveBufferId: () => null,
        onBlockPromoted: () => {},
        onFeedback: () => {},
        onError: () => {},
      });
      document.body.appendChild(standalone.element);
      await standalone.open();

      const resizer = standalone.element.querySelector<HTMLButtonElement>(
        '[data-testid="clip-drawer-resizer"]',
      )!;
      expect(resizer).not.toBeNull();
      expect(standalone.element.firstElementChild).toBe(resizer);
      expect(resizer.getAttribute("aria-label")).toBeTruthy();
      expect(resizer.title).toBeTruthy();
      expect(standalone.getDrawerWidth()).toBe(CLIP_DRAWER_DEFAULT_WIDTH);
      expect(standalone.element.dataset.drawerWidth).toBe("400");

      // Pointer drag left from 400 -> 540 (startX=900 -> clientX=760 => delta=+140)
      resizer.dispatchEvent(
        new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 900, pointerId: 1 }),
      );
      expect(standalone.element.classList.contains("is-resizing")).toBe(true);
      expect(resizer.classList.contains("is-resizing")).toBe(true);

      window.dispatchEvent(
        new PointerEvent("pointermove", { bubbles: true, clientX: 760, pointerId: 1 }),
      );
      expect(standalone.getDrawerWidth()).toBe(540);
      expect(standalone.element.dataset.drawerWidth).toBe("540");

      window.dispatchEvent(
        new PointerEvent("pointerup", { bubbles: true, clientX: 760, pointerId: 1 }),
      );
      expect(standalone.element.classList.contains("is-resizing")).toBe(false);
      expect(resizer.classList.contains("is-resizing")).toBe(false);
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("540");

      // Clamp at min width (360) when dragging far right
      resizer.dispatchEvent(
        new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 760, pointerId: 2 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointermove", { bubbles: true, clientX: 1200, pointerId: 2 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointerup", { bubbles: true, clientX: 1200, pointerId: 2 }),
      );
      expect(standalone.getDrawerWidth()).toBe(CLIP_DRAWER_MIN_WIDTH);
      expect(standalone.element.dataset.drawerWidth).toBe("360");
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("360");

      // Clamp at viewport max (Math.min(860, Math.floor(1000 * 0.65)) === 650)
      Object.defineProperty(window, "innerWidth", {
        value: 1000,
        configurable: true,
        writable: true,
      });
      resizer.dispatchEvent(
        new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 800, pointerId: 3 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointermove", { bubbles: true, clientX: 100, pointerId: 3 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointerup", { bubbles: true, clientX: 100, pointerId: 3 }),
      );
      const expectedViewportCap = Math.min(
        CLIP_DRAWER_MAX_WIDTH,
        Math.floor(1000 * CLIP_DRAWER_MAX_VIEWPORT_RATIO),
      );
      expect(expectedViewportCap).toBe(650);
      expect(standalone.getDrawerWidth()).toBe(650);
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("650");

      // Wide viewport clamps at hard max (860)
      Object.defineProperty(window, "innerWidth", {
        value: 1600,
        configurable: true,
        writable: true,
      });
      resizer.dispatchEvent(
        new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 900, pointerId: 4 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointermove", { bubbles: true, clientX: 200, pointerId: 4 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointerup", { bubbles: true, clientX: 200, pointerId: 4 }),
      );
      expect(standalone.getDrawerWidth()).toBe(CLIP_DRAWER_MAX_WIDTH);

      // Shrinking window re-clamps live width on window resize
      Object.defineProperty(window, "innerWidth", {
        value: 900,
        configurable: true,
        writable: true,
      });
      window.dispatchEvent(new Event("resize"));
      expect(standalone.getDrawerWidth()).toBe(Math.floor(900 * CLIP_DRAWER_MAX_VIEWPORT_RATIO));

      // Shrink-then-expand roundtrip preserves preferredDrawerWidth (680px on 1440px -> 390px on 600px -> 680px on 1440px)
      Object.defineProperty(window, "innerWidth", {
        value: 1440,
        configurable: true,
        writable: true,
      });
      window.dispatchEvent(new Event("resize"));
      resizer.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
      expect(standalone.getDrawerWidth()).toBe(CLIP_DRAWER_DEFAULT_WIDTH);
      resizer.dispatchEvent(
        new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 900, pointerId: 6 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointermove", { bubbles: true, clientX: 620, pointerId: 6 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointerup", { bubbles: true, clientX: 620, pointerId: 6 }),
      );
      expect(standalone.getDrawerWidth()).toBe(680);
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("680");

      Object.defineProperty(window, "innerWidth", {
        value: 600,
        configurable: true,
        writable: true,
      });
      window.dispatchEvent(new Event("resize"));
      expect(standalone.getDrawerWidth()).toBe(390);
      expect(standalone.element.dataset.drawerWidth).toBe("390");
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("680");

      Object.defineProperty(window, "innerWidth", {
        value: 1440,
        configurable: true,
        writable: true,
      });
      window.dispatchEvent(new Event("resize"));
      expect(standalone.getDrawerWidth()).toBe(680);
      expect(standalone.element.dataset.drawerWidth).toBe("680");

      // Booting while narrow (600px) clamps rendered width to 390px without clobbering persisted 680px,
      // restores 680px on expand, and anchors keyboard step deltas at current clamped drawerWidth
      Object.defineProperty(window, "innerWidth", {
        value: 600,
        configurable: true,
        writable: true,
      });
      const narrowBoot = new ClipDrawerController(api, {
        getActiveBufferId: () => null,
        onBlockPromoted: () => {},
        onFeedback: () => {},
        onError: () => {},
      });
      expect(narrowBoot.getDrawerWidth()).toBe(390);
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("680");

      Object.defineProperty(window, "innerWidth", {
        value: 1440,
        configurable: true,
        writable: true,
      });
      window.dispatchEvent(new Event("resize"));
      expect(narrowBoot.getDrawerWidth()).toBe(680);

      Object.defineProperty(window, "innerWidth", {
        value: 600,
        configurable: true,
        writable: true,
      });
      window.dispatchEvent(new Event("resize"));
      expect(narrowBoot.getDrawerWidth()).toBe(390);
      const narrowResizer = narrowBoot.element.querySelector<HTMLButtonElement>(
        '[data-testid="clip-drawer-resizer"]',
      )!;
      narrowResizer.dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }),
      );
      expect(narrowBoot.getDrawerWidth()).toBe(366);
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("366");
      narrowBoot.destroy();

      // Double-click resets width to default 400
      Object.defineProperty(window, "innerWidth", {
        value: 1400,
        configurable: true,
        writable: true,
      });
      window.dispatchEvent(new Event("resize"));
      resizer.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
      expect(standalone.getDrawerWidth()).toBe(CLIP_DRAWER_DEFAULT_WIDTH);
      expect(standalone.element.dataset.drawerWidth).toBe("400");
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("400");

      // Closing mid-drag cleans up .is-resizing, persists dragged width, and detaches window pointer listeners
      resizer.dispatchEvent(
        new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 900, pointerId: 7 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointermove", { bubbles: true, clientX: 740, pointerId: 7 }),
      );
      expect(standalone.getDrawerWidth()).toBe(560);
      expect(standalone.element.classList.contains("is-resizing")).toBe(true);
      expect(resizer.classList.contains("is-resizing")).toBe(true);

      standalone.close();
      expect(standalone.element.classList.contains("is-resizing")).toBe(false);
      expect(resizer.classList.contains("is-resizing")).toBe(false);
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("560");

      window.dispatchEvent(
        new PointerEvent("pointermove", { bubbles: true, clientX: 500, pointerId: 7 }),
      );
      expect(standalone.getDrawerWidth()).toBe(560);

      await standalone.open();
      resizer.dispatchEvent(new MouseEvent("dblclick", { bubbles: true, cancelable: true }));
      expect(standalone.getDrawerWidth()).toBe(CLIP_DRAWER_DEFAULT_WIDTH);

      // Keyboard ArrowLeft (+24), ArrowRight (-24), and Home (reset to 400)
      resizer.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true, cancelable: true }));
      resizer.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true, cancelable: true }));
      expect(standalone.getDrawerWidth()).toBe(448);
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("448");

      resizer.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }));
      expect(standalone.getDrawerWidth()).toBe(424);
      expect(localStorage.getItem(CLIP_DRAWER_WIDTH_STORAGE_KEY)).toBe("424");

      resizer.dispatchEvent(new KeyboardEvent("keydown", { key: "Home", bubbles: true, cancelable: true }));
      expect(standalone.getDrawerWidth()).toBe(400);

      // Persist custom width (520) and verify fresh MyNoteApp & ClipDrawerController restore it with ZERO [style]
      resizer.dispatchEvent(
        new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: 800, pointerId: 5 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointermove", { bubbles: true, clientX: 680, pointerId: 5 }),
      );
      window.dispatchEvent(
        new PointerEvent("pointerup", { bubbles: true, clientX: 680, pointerId: 5 }),
      );
      expect(standalone.getDrawerWidth()).toBe(520);
      expect(standalone.element.querySelectorAll("[style]").length).toBe(0);
      standalone.destroy();
      standalone.element.remove();

      const reloaded = new ClipDrawerController(api, {
        getActiveBufferId: () => null,
        onBlockPromoted: () => {},
        onFeedback: () => {},
        onError: () => {},
      });
      expect(reloaded.getDrawerWidth()).toBe(520);
      expect(reloaded.element.dataset.drawerWidth).toBe("520");
      reloaded.destroy();

      const root = document.getElementById("app")!;
      const app = new MyNoteApp(root, api);
      await app.start();
      root.querySelector<HTMLButtonElement>('[data-testid="clip-inbox-btn"]')!.click();
      await new Promise((r) => setTimeout(r, 20));

      const appDrawer = root.querySelector<HTMLElement>('[data-testid="clip-drawer"]')!;
      expect(appDrawer.classList.contains("hidden")).toBe(false);
      expect(appDrawer.dataset.drawerWidth).toBe("520");
      expect(appDrawer.querySelectorAll("[style]").length).toBe(0);
      expect(
        Array.from(root.querySelectorAll("[style]")).filter((el) => !el.closest(".cm-editor")).length,
      ).toBe(0);
      expect(root.querySelectorAll("style").length).toBe(0);

      app.destroy();
    } finally {
      Object.defineProperty(window, "innerWidth", {
        value: origInnerWidth,
        configurable: true,
        writable: true,
      });
    }
  });

  it("13. ClipDrawer device name display & hover tooltips (#119): known device names, unknown fallback, separate raw device_id & ISO time tooltips, live rename sync, and unpaired/offline guards", async () => {
    const t1 = 1764200010000;
    const t2 = 1764200009000;
    const t3 = 1764200008000;
    const initialClips: ClipItemDto[] = [
      {
        clip_id: "01CLIPDEV00000000000000001",
        clip_kid: "01CKID00000000000000000001",
        device_id: "xvynjks39zwvpd8x",
        kind: "text",
        mime: "text/plain",
        source_mode: "explicit",
        created_at_ms: t1,
        expires_at_ms: t1 + 86_400_000,
        text_preview: "Copied from MacMini",
        has_blob: false,
        blob_bytes: null,
        blob_sha256: null,
        width: null,
        height: null,
        thumb_mime: null,
        thumb_data_url: null,
        cached_locally: true,
      },
      {
        clip_id: "01CLIPDEV00000000000000002",
        clip_kid: "01CKID00000000000000000001",
        device_id: "dev_iphone00000001",
        kind: "text",
        mime: "text/plain",
        source_mode: "explicit",
        created_at_ms: t2,
        expires_at_ms: t2 + 86_400_000,
        text_preview: "Copied from iPhone",
        has_blob: false,
        blob_bytes: null,
        blob_sha256: null,
        width: null,
        height: null,
        thumb_mime: null,
        thumb_data_url: null,
        cached_locally: true,
      },
      {
        clip_id: "01CLIPDEV00000000000000003",
        clip_kid: "01CKID00000000000000000001",
        device_id: "unknown_dev_xyz123",
        kind: "text",
        mime: "text/plain",
        source_mode: "explicit",
        created_at_ms: t3,
        expires_at_ms: t3 + 86_400_000,
        text_preview: "Copied from unlisted device",
        has_blob: false,
        blob_bytes: null,
        blob_sha256: null,
        width: null,
        height: null,
        thumb_mime: null,
        thumb_data_url: null,
        cached_locally: true,
      },
    ];

    let devicesList: DeviceInfoDto[] = [
      {
        device_id: "xvynjks39zwvpd8x",
        device_name: "MacMini",
        scope: "read-write",
        status: "active",
        online: true,
        is_current: true,
        pending_ticket_expires_at_ms: null,
        last_pulled_seq: 1,
        last_seen_at_ms: t1,
        created_at_ms: t1 - 10_000,
        claimed_at_ms: t1 - 10_000,
        revoked_at_ms: null,
      },
      {
        device_id: "dev_iphone00000001",
        device_name: "iPhone 16 Pro",
        scope: "read+clip",
        status: "active",
        online: false,
        is_current: false,
        pending_ticket_expires_at_ms: null,
        last_pulled_seq: 1,
        last_seen_at_ms: t2,
        created_at_ms: t2 - 10_000,
        claimed_at_ms: t2 - 10_000,
        revoked_at_ms: null,
      },
    ];

    let listDevicesCalls = 0;
    const { api } = makeDesktopClipMockApi(initialClips);
    api.listDevices = async () => {
      listDevicesCalls++;
      return {
        current_device_id: "xvynjks39zwvpd8x",
        space_id: "sp_test119",
        space_locator: null,
        sync_url: "https://sync.example.com",
        sync_state: "synced",
        unclaimed_fresh: false,
        devices: [...devicesList],
        space_quota: null,
      };
    };
    api.prepareDeviceAction = async () => ({
      confirm_nonce: "nonce_rename_119",
      expires_in_ms: 60_000,
      expires_at_ms: Date.now() + 60_000,
      summary: { description: "Rename device" },
    });
    api.commitDeviceAction = async () => {
      devicesList = devicesList.map((d) =>
        d.device_id === "xvynjks39zwvpd8x" ? { ...d, device_name: "MacMini Studio" } : d,
      );
      return {
        action: "rename",
        device_id: "xvynjks39zwvpd8x",
        device_name: "MacMini Studio",
      };
    };

    const errors: unknown[] = [];
    const standalone = new ClipDrawerController(api, {
      getActiveBufferId: () => null,
      onBlockPromoted: () => {},
      onFeedback: () => {},
      onError: (err) => errors.push(err),
    });
    document.body.appendChild(standalone.element);
    await standalone.open();
    await new Promise((r) => setTimeout(r, 15));

    expect(listDevicesCalls).toBe(1);
    expect(errors.length).toBe(0);

    const devEl1 = standalone.element.querySelector<HTMLElement>(
      '[data-testid="clip-item-device-01CLIPDEV00000000000000001"]',
    )!;
    const devEl2 = standalone.element.querySelector<HTMLElement>(
      '[data-testid="clip-item-device-01CLIPDEV00000000000000002"]',
    )!;
    const devEl3 = standalone.element.querySelector<HTMLElement>(
      '[data-testid="clip-item-device-01CLIPDEV00000000000000003"]',
    )!;

    expect(devEl1.textContent).toBe("MacMini");
    expect(devEl1.title).toBe("xvynjks39zwvpd8x");
    expect(devEl2.textContent).toBe("iPhone 16 Pro");
    expect(devEl2.title).toBe("dev_iphone00000001");
    expect(devEl3.textContent).toBe(formatDeviceName("unknown_dev_xyz123"));
    expect(devEl3.title).toBe("unknown_dev_xyz123");

    const timeEl1 = standalone.element.querySelector<HTMLTimeElement>(
      '[data-testid="clip-item-time-01CLIPDEV00000000000000001"]',
    )!;
    const iso1 = new Date(t1).toISOString();
    expect(timeEl1.tagName.toLowerCase()).toBe("time");
    expect(timeEl1.dateTime).toBe(iso1);
    expect(timeEl1.title).toBe(iso1);

    const origin1 = devEl1.parentElement!;
    expect(origin1.classList.contains("clip-meta-origin")).toBe(true);
    expect(origin1.title).toBe("");
    expect(origin1.textContent).toBe(`MacMini · ${timeEl1.textContent}`);

    // Direct updateDeviceNames immediately updates rendered label & persists to localStorage
    standalone.updateDeviceNames([{ device_id: "dev_iphone00000001", device_name: "Work iPhone" }]);
    expect(
      standalone.element.querySelector<HTMLElement>(
        '[data-testid="clip-item-device-01CLIPDEV00000000000000002"]',
      )!.textContent,
    ).toBe("Work iPhone");
    expect(JSON.parse(localStorage.getItem(CLIP_DEVICE_NAMES_STORAGE_KEY) ?? "{}")).toMatchObject({
      xvynjks39zwvpd8x: "MacMini",
      dev_iphone00000001: "Work iPhone",
    });

    standalone.destroy();
    standalone.element.remove();

    // Full MyNoteApp integration: DevicesModal rename updates open ClipDrawer immediately
    const root = document.getElementById("app")!;
    const app = new MyNoteApp(root, api);
    await app.start();
    root.querySelector<HTMLButtonElement>('[data-testid="clip-inbox-btn"]')!.click();
    await new Promise((r) => setTimeout(r, 20));

    expect(
      root.querySelector<HTMLElement>(
        '[data-testid="clip-item-device-01CLIPDEV00000000000000001"]',
      )!.textContent,
    ).toBe("MacMini");

    app.openDevicesModal();
    await new Promise((r) => setTimeout(r, 20));
    root.querySelector<HTMLButtonElement>('[data-testid="device-rename-xvynjks39zwvpd8x"]')!.click();
    const renameInput = root.querySelector<HTMLInputElement>(
      '[data-testid="device-rename-input-xvynjks39zwvpd8x"]',
    )!;
    renameInput.value = "MacMini Studio";
    renameInput.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector<HTMLButtonElement>('[data-testid="device-rename-save-xvynjks39zwvpd8x"]')!.click();
    await new Promise((r) => setTimeout(r, 30));

    const renamedDevEl = root.querySelector<HTMLElement>(
      '[data-testid="clip-item-device-01CLIPDEV00000000000000001"]',
    )!;
    expect(renamedDevEl.textContent).toBe("MacMini Studio");
    expect(renamedDevEl.title).toBe("xvynjks39zwvpd8x");
    expect(
      Array.from(root.querySelectorAll("[style]")).filter((el) => !el.closest(".cm-editor")).length,
    ).toBe(0);
    app.destroy();

    // Unpaired / --no-cloud-sync desktop with >= 1 local block has sync_state="pending_offline" & sync_url=null:
    // opening ClipDrawer in MyNoteApp MUST NOT call GET /v1/local/devices (avoids HTTP 503 SYNC_OFFLINE spam)
    localStorage.removeItem(CLIP_DEVICE_NAMES_STORAGE_KEY);
    let unpairedDevicesCalls = 0;
    let unpairedSyncUrl: string | null = null;
    const unpairedBase = makeDesktopClipMockApi(initialClips);
    const unpairedApi: LocalApiClient = {
      ...unpairedBase.api,
      async bootstrap() {
        const boot = await unpairedBase.api.bootstrap();
        return {
          ...boot,
          sync_url: unpairedSyncUrl,
          sync_status: {
            ...boot.sync_status,
            sync_state: "pending_offline",
            epoch: null,
            last_seq: 0,
            pending_ops: 1,
          },
        };
      },
      async listDevices() {
        unpairedDevicesCalls++;
        if (unpairedSyncUrl === null) {
          throw new LocalApiError(503, {
            code: "SYNC_OFFLINE",
            message: "sync relay is not configured on this device",
          });
        }
        return {
          current_device_id: "xvynjks39zwvpd8x",
          space_id: "sp_test119",
          space_locator: null,
          sync_url: unpairedSyncUrl,
          sync_state: "pending_offline",
          unclaimed_fresh: false,
          devices: [...devicesList],
          space_quota: null,
        };
      },
    };
    const unpairedApp = new MyNoteApp(root, unpairedApi);
    await unpairedApp.start();
    root.querySelector<HTMLButtonElement>('[data-testid="clip-inbox-btn"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(unpairedDevicesCalls).toBe(0);
    expect(
      root.querySelector<HTMLElement>(
        '[data-testid="clip-item-device-01CLIPDEV00000000000000001"]',
      )!.textContent,
    ).toBe(formatDeviceName("xvynjks39zwvpd8x"));

    // Once paired (sync_url populated via device refresh), syncUrl updates and ClipDrawer resolves device names
    unpairedSyncUrl = "https://sync.example.com";
    unpairedApp.openDevicesModal();
    await new Promise((r) => setTimeout(r, 20));
    expect(unpairedDevicesCalls).toBe(1);
    expect(
      root.querySelector<HTMLElement>(
        '[data-testid="clip-item-device-01CLIPDEV00000000000000001"]',
      )!.textContent,
    ).toBe("MacMini Studio");
    unpairedApp.destroy();

    // Unpaired / local-only / 426 gate skips listDevices, and offline failure never triggers onError
    localStorage.removeItem(CLIP_DEVICE_NAMES_STORAGE_KEY);
    let gatedCalls = 0;
    const failingApi: LocalApiClient = {
      ...api,
      async listDevices() {
        gatedCalls++;
        throw new Error("offline");
      },
    };
    const gatedErrors: unknown[] = [];
    const gated = new ClipDrawerController(failingApi, {
      getActiveBufferId: () => null,
      onBlockPromoted: () => {},
      onFeedback: () => {},
      onError: (err) => gatedErrors.push(err),
      canFetchDevices: () => false,
    });
    await gated.open();
    await new Promise((r) => setTimeout(r, 15));
    expect(gatedCalls).toBe(0);
    gated.destroy();

    const offlineDrawer = new ClipDrawerController(failingApi, {
      getActiveBufferId: () => null,
      onBlockPromoted: () => {},
      onFeedback: () => {},
      onError: (err) => gatedErrors.push(err),
      canFetchDevices: () => true,
    });
    await offlineDrawer.open();
    await new Promise((r) => setTimeout(r, 15));
    expect(gatedCalls).toBe(1);
    expect(gatedErrors.length).toBe(0);
    expect(
      offlineDrawer.element.querySelector<HTMLElement>(
        '[data-testid="clip-item-device-01CLIPDEV00000000000000001"]',
      )!.textContent,
    ).toBe(formatDeviceName("xvynjks39zwvpd8x"));
    offlineDrawer.destroy();
  });
});
