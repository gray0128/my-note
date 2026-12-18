import type {
  ApiErrorBody,
  BlockDto,
  BlockedTier2OpDto,
  BlockHistoryContentDto,
  BlockHistoryEntryDto,
  BootstrapResponse,
  BufferDto,
  ClipApplyResponse,
  ClipAutoApplyMirrorMode,
  ClipDeleteResponse,
  ClipKind,
  ClipListResponse,
  ClipPromoteResponse,
  ClipPruneInput,
  ClipPruneResponse,
  ClipPushImageInput,
  ClipPushResponse,
  ClipScope,
  ClipUndoResponse,
  ClipWatchResponse,
  DeviceActionCommitResponse,
  DeviceActionPrepareInput,
  DeviceActionPrepareResponse,
  LocalDevicesListResponse,
  LocalSpaceClaimResponse,
  LocalSpaceCreateResponse,
  LocalSpaceRecoverResponse,
  LocalWsFrame,
  PluginDiscoveryReport,
  PluginInvokeInput,
  PluginInvokeResponse,
  PluginOptionsUpdateInput,
  PluginOptionsViewDto,
  PluginUninstallReport,
  SyncStatusDto,
  TrashActionPrepareResponse,
  TrashItemDto,
  VaultHeaderDto,
} from "./types";
import { isAllowedBitmapMime, normalizeMime } from "./clipUtils";

export class LocalApiError extends Error {
  constructor(public status: number, public body: ApiErrorBody) {
    super(body.message || body.code);
  }
}

async function reqJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  if (init.body && !headers.has("content-type")) headers.set("content-type", "application/json");
  const res = await fetch(path, { ...init, headers, credentials: "same-origin", redirect: "manual" });
  if (res.type === "opaqueredirect" || (res.status >= 300 && res.status < 400)) {
    throw new LocalApiError(res.status || 302, {
      code: "REDIRECT_REFUSED",
      message: `Unexpected redirect HTTP ${res.status || 302}; refusing to follow`,
    });
  }
  const text = await res.text();
  let parsed: unknown = null;
  try {
    parsed = text ? JSON.parse(text) : null;
  } catch {
    throw new LocalApiError(res.status, { code: "INVALID_RESPONSE", message: `HTTP ${res.status}` });
  }
  if (!res.ok) {
    const err = (parsed as { error?: ApiErrorBody })?.error ?? { code: "HTTP_ERROR", message: `HTTP ${res.status}` };
    throw new LocalApiError(res.status, err);
  }
  if (parsed && typeof parsed === "object" && "ok" in parsed) {
    const env = parsed as { ok?: unknown; data?: T; error?: ApiErrorBody };
    if (env.ok !== true) {
      throw new LocalApiError(res.status, env.error ?? { code: "INVALID_RESPONSE", message: "API returned ok !== true" });
    }
    return env.data as T;
  }
  return parsed as T;
}

async function reqBlob(path: string): Promise<{ blob: Blob; contentType: string }> {
  const res = await fetch(path, { method: "GET", credentials: "same-origin", redirect: "manual" });
  if (res.type === "opaqueredirect" || (res.status >= 300 && res.status < 400)) {
    throw new LocalApiError(res.status || 302, {
      code: "REDIRECT_REFUSED",
      message: `Unexpected redirect HTTP ${res.status || 302}; refusing to follow`,
    });
  }
  if (!res.ok) {
    let err: ApiErrorBody = { code: "HTTP_ERROR", message: `HTTP ${res.status}` };
    try {
      const parsed = (await res.json()) as { error?: ApiErrorBody };
      if (parsed?.error) err = parsed.error;
    } catch {
      // non-JSON error body
    }
    throw new LocalApiError(res.status, err);
  }
  const contentType = normalizeMime(res.headers.get("content-type"));
  if (contentType && contentType !== "text/plain" && !isAllowedBitmapMime(contentType)) {
    throw new LocalApiError(422, {
      code: "INVALID_ARGUMENT",
      message: `Refused disallowed clipboard blob MIME '${contentType}'`,
    });
  }
  return { blob: await res.blob(), contentType: contentType || "application/octet-stream" };
}

async function reqWasmBytes(path: string): Promise<Uint8Array> {
  const res = await fetch(path, { method: "GET", credentials: "same-origin", redirect: "manual" });
  if (res.type === "opaqueredirect" || (res.status >= 300 && res.status < 400)) {
    throw new LocalApiError(res.status || 302, {
      code: "REDIRECT_REFUSED",
      message: `Unexpected redirect HTTP ${res.status || 302}; refusing to follow`,
    });
  }
  if (!res.ok) {
    let err: ApiErrorBody = { code: "HTTP_ERROR", message: `HTTP ${res.status}` };
    try {
      const parsed = (await res.json()) as { error?: ApiErrorBody };
      if (parsed?.error) err = parsed.error;
    } catch {
      // non-JSON error body
    }
    throw new LocalApiError(res.status, err);
  }
  const contentType = normalizeMime(res.headers.get("content-type"));
  if (contentType && contentType !== "application/wasm" && contentType !== "application/octet-stream") {
    throw new LocalApiError(422, {
      code: "PLUGIN_INVALID_MANIFEST",
      message: `Refused unexpected WASM MIME '${contentType}'`,
    });
  }
  return new Uint8Array(await res.arrayBuffer());
}

export interface Tier2WritePayload {
  op_id: string;
  key_id: string;
  mnb1_b64: string;
  mnw1_b64?: string;
}

export interface LocalApiClient {
  bootstrap(): Promise<BootstrapResponse>;
  getSyncStatus?(): Promise<SyncStatusDto>;
  listBlocks(bufferId: string): Promise<BlockDto[]>;
  createBlock(input: {
    buffer_id: string;
    lang: string;
    content?: string;
    after_id?: string | null;
    block_id?: string;
    op_id?: string;
    key_id?: string;
    mnb1_b64?: string;
    mnw1_b64?: string;
    public_hint?: string | null;
    actor?: string;
    fast_sync?: boolean;
  }): Promise<BlockDto>;
  patchBlock(
    id: string,
    input: {
      expected_heads?: string[];
      content?: string;
      op_id?: string;
      key_id?: string;
      mnb1_b64?: string;
      mnw1_b64?: string;
      public_hint?: string | null;
      lang?: string;
      after_id?: string;
      before_id?: string;
      buffer_id?: string;
      actor?: string;
      fast_sync?: boolean;
    },
    opts?: { keepalive?: boolean },
  ): Promise<BlockDto>;
  resolveBlock(
    id: string,
    input: {
      expected_heads: string[];
      content?: string;
      keep_op_id?: string;
      op_id?: string;
      key_id?: string;
      mnb1_b64?: string;
      mnw1_b64?: string;
    },
  ): Promise<BlockDto>;
  lockBlock?(
    id: string,
    input: {
      expected_heads: string[];
      op_id: string;
      key_id: string;
      mnb1_b64: string;
      mnw1_b64: string;
      public_hint?: string | null;
    },
  ): Promise<BlockDto>;
  unlockBlock?(
    id: string,
    input: { expected_heads: string[]; content: string; lang?: string; shred_old_key?: boolean },
  ): Promise<BlockDto>;
  getTier1LeafPlaintext?(
    blockId: string,
    opId: string,
  ): Promise<{ block_id: string; op_id: string; content: string }>;
  deleteBlock(id: string, expectedHeads: string[]): Promise<{ in_trash: boolean; shred_state: string; shred_not_before_ms: number | null }>;
  createBuffer(input: { name: string; after_id?: string }): Promise<BufferDto>;
  renameBuffer(id: string, name: string): Promise<BufferDto>;
  moveBuffer?(id: string, input: { after_id?: string; before_id?: string }): Promise<BufferDto>;
  deleteBuffer(id: string): Promise<BufferDto>;
  listTrash(): Promise<TrashItemDto[]>;
  getTrashTier2Blob?(id: string): Promise<{ op_id: string; key_id: string; mnb1_b64: string; mnw1_b64: string }>;
  restoreTrash(id: string, tier2?: { op_id: string; key_id: string; mnb1_b64: string; mnw1_b64?: string }): Promise<BlockDto>;
  prepareTrashAction?(input: {
    action: "expedite" | "confirm_pending" | "purge_history";
    block_ids?: string[];
    grace_ms?: number;
  }): Promise<TrashActionPrepareResponse>;
  commitTrashAction?(input: { confirm_nonce: string; tier2?: Tier2WritePayload; expected_heads?: string[] }): Promise<unknown>;
  putVaultHeader?(gen: number, blobB64: string): Promise<VaultHeaderDto>;
  listBlockedOps?(): Promise<BlockedTier2OpDto[]>;
  rekeyBlockedOp?(opId: string, payload: Tier2WritePayload): Promise<BlockDto>;
  getBlockHistory?(id: string, limit?: number): Promise<BlockHistoryEntryDto[]>;
  getBlockHistoryOp?(id: string, opId: string): Promise<BlockHistoryContentDto>;
  revertBlock?(
    id: string,
    input: {
      to_op_id?: string;
      undo_actor?: string;
      expected_heads?: string[];
      op_id?: string;
      key_id?: string;
      mnb1_b64?: string;
      mnw1_b64?: string;
    },
  ): Promise<BlockDto>;
  formatSnippet(input: { content: string; lang: string; action?: string; block_id?: string }): Promise<{ formatted: string }>;
  syncNow(): Promise<SyncStatusDto>;
  listClips?(opts?: { limit?: number; before_id?: string; kind?: ClipKind; q?: string }): Promise<ClipListResponse>;
  pushClipText?(input: { text: string; ephemeral?: boolean }): Promise<ClipPushResponse>;
  pushClipImage?(input: Omit<ClipPushImageInput, "kind">): Promise<ClipPushResponse>;
  getClipBlob?(clipId: string): Promise<{ blob: Blob; contentType: string }>;
  deleteClip?(clipId: string): Promise<ClipDeleteResponse>;
  clearClips?(scope?: ClipScope): Promise<ClipDeleteResponse>;
  pruneClips?(input: ClipPruneInput): Promise<ClipPruneResponse>;
  applyClip?(clipId: string): Promise<ClipApplyResponse>;
  promoteClip?(clipId: string, opts?: { buffer_id?: string; lang?: string }): Promise<ClipPromoteResponse>;
  undoClip?(): Promise<ClipUndoResponse>;
  patchClipWatch?(input: {
    paused?: boolean;
    enabled?: boolean;
    auto_apply_mirror?: ClipAutoApplyMirrorMode;
  }): Promise<ClipWatchResponse>;
  listPlugins?(): Promise<PluginDiscoveryReport>;
  invokePlugin?(id: string, input: PluginInvokeInput): Promise<PluginInvokeResponse>;
  getPluginWasmBytes?(id: string): Promise<Uint8Array>;
  getPluginOptions?(id: string): Promise<PluginOptionsViewDto>;
  putPluginOptions?(id: string, input: PluginOptionsUpdateInput): Promise<PluginOptionsViewDto>;
  uninstallPlugin?(id: string, opts?: { purge_config?: boolean }): Promise<PluginUninstallReport>;
  listDevices?(): Promise<LocalDevicesListResponse>;
  prepareDeviceAction?(input: DeviceActionPrepareInput): Promise<DeviceActionPrepareResponse>;
  commitDeviceAction?(input: { confirm_nonce: string }): Promise<DeviceActionCommitResponse>;
  createSpace?(input: {
    confirm_nonce: string;
    invite_code: string;
    device_name?: string;
  }): Promise<LocalSpaceCreateResponse>;
  claimSpace?(input: { confirm_nonce: string; pairing_code: string }): Promise<LocalSpaceClaimResponse>;
  recoverSpace?(input: {
    confirm_nonce: string;
    space_locator: string;
    recovery_words: string;
    device_name?: string;
    revoke_existing?: boolean;
  }): Promise<LocalSpaceRecoverResponse>;
  connectWs(
    onFrame: (frame: LocalWsFrame) => void,
    onConnChange?: (connected: boolean, reconnected?: boolean) => void,
    onAuthExpired?: () => void,
  ): () => void;
}

const REAL_HTTP_API_CLIENTS = new WeakSet<LocalApiClient>();

export function isHttpBackedLocalApiClient(api: LocalApiClient): boolean {
  return REAL_HTTP_API_CLIENTS.has(api);
}

export function createLocalApiClient(): LocalApiClient {
  const client: LocalApiClient = {
    bootstrap: () => reqJson<BootstrapResponse>("/v1/local/bootstrap"),
    getSyncStatus: () => reqJson<SyncStatusDto>("/v1/local/sync/status"),
    listBlocks: (bufferId) => reqJson<BlockDto[]>(`/v1/local/blocks?buffer_id=${encodeURIComponent(bufferId)}`),
    createBlock: (input) => reqJson<BlockDto>("/v1/local/blocks", { method: "POST", body: JSON.stringify(input) }),
    patchBlock: (id, input, opts) =>
      reqJson<BlockDto>(`/v1/local/blocks/${encodeURIComponent(id)}`, {
        method: "PATCH",
        body: JSON.stringify(input),
        keepalive: opts?.keepalive,
      }),
    resolveBlock: (id, input) => reqJson<BlockDto>(`/v1/local/blocks/${encodeURIComponent(id)}/resolve`, { method: "POST", body: JSON.stringify(input) }),
    lockBlock: (id, input) => reqJson<BlockDto>(`/v1/local/blocks/${encodeURIComponent(id)}/lock`, { method: "POST", body: JSON.stringify(input) }),
    unlockBlock: (id, input) => reqJson<BlockDto>(`/v1/local/blocks/${encodeURIComponent(id)}/unlock`, { method: "POST", body: JSON.stringify(input) }),
    getTier1LeafPlaintext: (blockId, opId) =>
      reqJson<{ block_id: string; op_id: string; content: string }>(
        `/v1/local/blocks/${encodeURIComponent(blockId)}/tier1-leaf/${encodeURIComponent(opId)}`,
      ),
    deleteBlock: (id, expectedHeads) =>
      reqJson(`/v1/local/blocks/${encodeURIComponent(id)}`, { method: "DELETE", body: JSON.stringify({ expected_heads: expectedHeads }) }),
    createBuffer: (input) => reqJson<BufferDto>("/v1/local/buffers", { method: "POST", body: JSON.stringify(input) }),
    renameBuffer: (id, name) => reqJson<BufferDto>(`/v1/local/buffers/${encodeURIComponent(id)}`, { method: "PATCH", body: JSON.stringify({ name }) }),
    moveBuffer: (id, input) => reqJson<BufferDto>(`/v1/local/buffers/${encodeURIComponent(id)}`, { method: "PATCH", body: JSON.stringify(input) }),
    deleteBuffer: (id) => reqJson<BufferDto>(`/v1/local/buffers/${encodeURIComponent(id)}`, { method: "DELETE" }),
    listTrash: () => reqJson<TrashItemDto[]>("/v1/local/trash"),
    getTrashTier2Blob: (id) => reqJson(`/v1/local/trash/${encodeURIComponent(id)}/tier2-blob`),
    restoreTrash: (id, tier2) =>
      reqJson<BlockDto>(`/v1/local/trash/${encodeURIComponent(id)}/restore`, {
        method: "POST",
        body: tier2 ? JSON.stringify(tier2) : undefined,
      }),
    prepareTrashAction: (input) =>
      reqJson<TrashActionPrepareResponse>("/v1/local/trash/actions/prepare", { method: "POST", body: JSON.stringify(input) }),
    commitTrashAction: (input) =>
      reqJson("/v1/local/trash/actions/commit", { method: "POST", body: JSON.stringify(input) }),
    putVaultHeader: (gen, blob_b64) =>
      reqJson<VaultHeaderDto>("/v1/local/vault/header", { method: "PUT", body: JSON.stringify({ gen, blob_b64 }) }),
    listBlockedOps: () => reqJson<BlockedTier2OpDto[]>("/v1/local/blocked-ops"),
    rekeyBlockedOp: (opId, payload) =>
      reqJson<BlockDto>(`/v1/local/blocked-ops/${encodeURIComponent(opId)}/rekey`, {
        method: "POST",
        body: JSON.stringify(payload),
      }),
    getBlockHistory: (id, limit) => {
      const q = limit !== undefined ? `?limit=${encodeURIComponent(String(limit))}` : "";
      return reqJson<BlockHistoryEntryDto[]>(`/v1/local/blocks/${encodeURIComponent(id)}/history${q}`);
    },
    getBlockHistoryOp: (id, opId) =>
      reqJson<BlockHistoryContentDto>(
        `/v1/local/blocks/${encodeURIComponent(id)}/history/${encodeURIComponent(opId)}`,
      ),
    revertBlock: (id, input) =>
      reqJson<BlockDto>(`/v1/local/blocks/${encodeURIComponent(id)}/revert`, {
        method: "POST",
        body: JSON.stringify(input),
      }),
    formatSnippet: (input) => reqJson<{ formatted: string }>("/v1/local/format", { method: "POST", body: JSON.stringify(input) }),
    syncNow: () => reqJson<SyncStatusDto>("/v1/local/sync/now", { method: "POST" }),
    listClips: (opts) => {
      const params = new URLSearchParams();
      params.set("limit", String(opts?.limit ?? 50));
      if (opts?.before_id) params.set("before_id", opts.before_id);
      if (opts?.kind) params.set("kind", opts.kind);
      if (opts?.q && opts.q.trim()) params.set("q", opts.q.trim());
      return reqJson<ClipListResponse>(`/v1/local/clip?${params.toString()}`);
    },
    pushClipText: (input) =>
      reqJson<ClipPushResponse>("/v1/local/clip", {
        method: "POST",
        body: JSON.stringify({
          kind: "text",
          text: input.text,
          ...(input.ephemeral !== undefined ? { ephemeral: input.ephemeral } : {}),
        }),
      }),
    pushClipImage: (input) =>
      reqJson<ClipPushResponse>("/v1/local/clip", {
        method: "POST",
        body: JSON.stringify({ kind: "image", ...input }),
      }),
    getClipBlob: (clipId) => reqBlob(`/v1/local/clip/${encodeURIComponent(clipId)}/blob`),
    deleteClip: (clipId) => reqJson<ClipDeleteResponse>(`/v1/local/clip/${encodeURIComponent(clipId)}`, { method: "DELETE" }),
    clearClips: (scope) => {
      const qs = scope ? `?scope=${encodeURIComponent(scope)}` : "";
      return reqJson<ClipDeleteResponse>(`/v1/local/clip${qs}`, { method: "DELETE" });
    },
    pruneClips: (input) =>
      reqJson<ClipPruneResponse>("/v1/local/clip/prune", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    applyClip: (clipId) => reqJson<ClipApplyResponse>(`/v1/local/clip/${encodeURIComponent(clipId)}/apply`, { method: "POST" }),
    promoteClip: (clipId, opts) =>
      reqJson<ClipPromoteResponse>(`/v1/local/clip/${encodeURIComponent(clipId)}/promote`, {
        method: "POST",
        body: JSON.stringify(opts ?? {}),
      }),
    undoClip: () => reqJson<ClipUndoResponse>("/v1/local/clip/undo", { method: "POST" }),
    patchClipWatch: (input) =>
      reqJson<ClipWatchResponse>("/v1/local/clip/watch", {
        method: "PATCH",
        body: JSON.stringify(input),
      }),
    listPlugins: () => reqJson<PluginDiscoveryReport>("/v1/local/plugins"),
    invokePlugin: (id, input) =>
      reqJson<PluginInvokeResponse>(`/v1/local/plugins/${encodeURIComponent(id)}/invoke`, {
        method: "POST",
        body: JSON.stringify(input),
      }),
    getPluginWasmBytes: (id) => reqWasmBytes(`/v1/local/plugins/${encodeURIComponent(id)}/module.wasm`),
    getPluginOptions: (id) => reqJson<PluginOptionsViewDto>(`/v1/local/plugins/${encodeURIComponent(id)}/options`),
    putPluginOptions: async (id, input) => {
      const out = await reqJson<PluginOptionsViewDto>(`/v1/local/plugins/${encodeURIComponent(id)}/options`, {
        method: "PUT",
        body: JSON.stringify(input),
      });
      if (id === "piclist" && typeof window !== "undefined") {
        window.dispatchEvent(new CustomEvent("mynote:piclist-options-mutated"));
      }
      return out;
    },
    uninstallPlugin: async (id, opts) => {
      const out = await reqJson<PluginUninstallReport>(
        `/v1/local/plugins/${encodeURIComponent(id)}${opts?.purge_config ? "?purge_config=true" : ""}`,
        { method: "DELETE" },
      );
      if (id === "piclist" && typeof window !== "undefined") {
        window.dispatchEvent(new CustomEvent("mynote:piclist-options-mutated"));
      }
      return out;
    },
    listDevices: () => reqJson<LocalDevicesListResponse>("/v1/local/devices"),
    prepareDeviceAction: (input) =>
      reqJson<DeviceActionPrepareResponse>("/v1/local/devices/actions/prepare", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    commitDeviceAction: (input) =>
      reqJson<DeviceActionCommitResponse>("/v1/local/devices/actions/commit", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    createSpace: (input) =>
      reqJson<LocalSpaceCreateResponse>("/v1/local/space/create", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    claimSpace: (input) =>
      reqJson<LocalSpaceClaimResponse>("/v1/local/space/claim", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    recoverSpace: (input) =>
      reqJson<LocalSpaceRecoverResponse>("/v1/local/space/recover", {
        method: "POST",
        body: JSON.stringify(input),
      }),
    connectWs(onFrame, onConnChange, onAuthExpired) {
      let closed = false;
      let hasConnectedOnce = false;
      let retryMs = 500;
      let ws: WebSocket | null = null;
      let timer: number | null = null;

      const scheduleReconnect = () => {
        if (closed) return;
        timer = window.setTimeout(open, retryMs);
        retryMs = Math.min(10_000, retryMs * 2);
      };

      const open = () => {
        if (closed) return;
        const proto = location.protocol === "https:" ? "wss:" : "ws:";
        ws = new WebSocket(`${proto}//${location.host}/v1/local/ws`);
        ws.onopen = () => {
          const reconnected = hasConnectedOnce;
          hasConnectedOnce = true;
          retryMs = 500;
          onConnChange?.(true, reconnected);
        };
        ws.onmessage = (ev) => {
          try {
            onFrame(JSON.parse(String(ev.data)) as LocalWsFrame);
          } catch {
            // ignore non-JSON frame
          }
        };
        ws.onclose = () => {
          onConnChange?.(false, false);
          if (closed) return;
          // Distinguish 401 session expiration from transient daemon/network disconnect
          void fetch("/v1/local/sync/status", { credentials: "same-origin", redirect: "manual" })
            .then((res) => {
              if (res.status === 401) {
                closed = true;
                onAuthExpired?.();
              } else {
                scheduleReconnect();
              }
            })
            .catch(() => {
              scheduleReconnect();
            });
        };
      };

      open();
      return () => {
        closed = true;
        if (timer !== null) window.clearTimeout(timer);
        ws?.close();
      };
    },
  };
  REAL_HTTP_API_CLIENTS.add(client);
  return client;
}

export interface PiclistClientConfig {
  readonly installed: boolean;
  readonly endpoint: string;
  readonly auto_upload_paste: boolean;
  readonly trusted_image_hosts: readonly string[];
  readonly picbed: string;
  readonly config_name: string;
  readonly server_key_configured: boolean;
}

export interface PiclistUploadInput {
  readonly block_id: string;
  readonly lang: string;
  readonly filename?: string;
  readonly mime?: string;
  readonly data_b64: string;
}

export interface PiclistUploadResult {
  readonly url: string;
  readonly mime: string;
  readonly byte_size: number;
  readonly host: string;
}

export async function getPiclistConfig(): Promise<PiclistClientConfig> {
  return reqJson<PiclistClientConfig>("/v1/local/piclist/config");
}

export async function uploadPiclistImage(input: PiclistUploadInput): Promise<PiclistUploadResult> {
  return reqJson<PiclistUploadResult>("/v1/local/piclist/upload", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export async function blobToStandardBase64(blob: Blob): Promise<string> {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  const chunkSize = 0x8000;
  const chunks: string[] = [];
  for (let offset = 0; offset < bytes.length; offset += chunkSize) {
    const slice = bytes.subarray(offset, Math.min(offset + chunkSize, bytes.length));
    chunks.push(String.fromCharCode(...slice));
  }
  return btoa(chunks.join(""));
}

function piclistHostMatchesPattern(hostOnly: string, hostPort: string, rawPattern: string): boolean {
  const pat = rawPattern.trim().replace(/[./]+$/g, "").toLowerCase();
  if (!pat) return false;
  if (pat.startsWith("*.")) {
    const suffix = pat.slice(2);
    return suffix.length > 0 && (hostOnly === suffix || hostOnly.endsWith(`.${suffix}`));
  }
  if (pat.includes(":") && !pat.endsWith("]")) {
    return hostPort === pat;
  }
  return hostOnly === pat || hostPort === pat;
}

export function isPiclistTrustedImageUrl(
  rawUrl: string,
  trustedPatterns: readonly string[],
): boolean {
  if (!rawUrl || trustedPatterns.length === 0) return false;
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return false;
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return false;
  if (parsed.username || parsed.password) return false;
  const lowerPath = parsed.pathname.toLowerCase();
  if (lowerPath.endsWith(".svg") || lowerPath.endsWith(".svgz")) return false;
  const hostRaw = parsed.hostname.trim().replace(/\.+$/g, "").toLowerCase();
  if (!hostRaw) return false;
  const hostOnly = hostRaw.replace(/^\[|\]$/g, "");
  const bracketed = hostOnly.includes(":") ? `[${hostOnly}]` : hostOnly;
  const hostPort = parsed.port ? `${bracketed}:${parsed.port}` : bracketed;
  return trustedPatterns.some((pat) => piclistHostMatchesPattern(hostOnly, hostPort, pat));
}

export function buildPiclistProxyImageUrl(externalUrl: string): string {
  return `/v1/local/piclist/image?url=${encodeURIComponent(externalUrl)}`;
}
