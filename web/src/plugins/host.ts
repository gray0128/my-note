import { LocalApiError, type LocalApiClient } from "../api";
import type { PluginResult, PluginSlot, PluginSummaryDto } from "../types";
import { parsePluginResult, resolveWorkerMaxPages, validatePluginResultForSlot } from "./sandbox";
import type { WorkerPluginRequest, WorkerPluginResponse } from "./worker";

/** Default wall-clock execution limit per Worker plugin call (`INV-PLUGIN-RESOURCE-BOUND`). */
export const DEFAULT_PLUGIN_WORKER_TIMEOUT_MS = 2_000;

export interface PluginWorkerLike {
  onmessage: ((ev: MessageEvent<WorkerPluginResponse>) => void) | null;
  onerror: ((ev: ErrorEvent) => void) | null;
  onmessageerror?: ((ev: MessageEvent<unknown>) => void) | null;
  postMessage(message: WorkerPluginRequest): void;
  terminate(): void;
}

export interface DesktopPluginHostOptions {
  readonly timeoutMs?: number;
  readonly workerFactory?: () => PluginWorkerLike;
}

export interface Tier2WorkerInvokeParams {
  readonly plugin: PluginSummaryDto;
  readonly slot: PluginSlot;
  readonly action: string;
  readonly plaintext: string;
  readonly lang: string;
  readonly args?: Readonly<Record<string, unknown>>;
}

export interface Tier1DaemonInvokeParams {
  readonly plugin: PluginSummaryDto;
  readonly slot: PluginSlot;
  readonly action: string;
  readonly blockId?: string;
  readonly isBlockLocked?: boolean;
  readonly expectedHeads?: readonly string[];
  readonly args?: Readonly<Record<string, unknown>>;
}

interface PendingWorkerCall {
  readonly id: number;
  readonly timer: ReturnType<typeof setTimeout>;
  readonly resolve: (res: PluginResult) => void;
  readonly reject: (err: LocalApiError) => void;
}

/** Merge non-secret default option values from `plugin.options` with caller-provided overrides. */
export function buildPluginDefaultArgs(
  plugin: PluginSummaryDto,
  callerArgs?: Readonly<Record<string, unknown>>,
): Record<string, unknown> {
  const merged: Record<string, unknown> = {};
  for (const opt of plugin.options) {
    if (opt.kind !== "secret" && opt.default !== undefined) {
      merged[opt.key] = opt.default;
    }
  }
  if (callerArgs) {
    for (const [k, v] of Object.entries(callerArgs)) {
      merged[k] = v;
    }
  }
  return merged;
}

function defaultWorkerFactory(): PluginWorkerLike {
  return new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
}

/**
 * Desktop plugin host controller (`M5-P3`, `SEC-03`, `SEC-10`):
 * - Executes unlocked Tier 2 blocks strictly inside a dedicated `'self'` Web Worker using verified
 *   `.wasm` bytes from `GET /v1/local/plugins/:id/module.wasm` (zero `VKEK` sent to Worker, zero
 *   Tier 2 plaintext ever sent to Daemon `/invoke`!).
 * - Enforces hard wall-clock timeout via `worker.terminate()`, rejecting with `PLUGIN_RESOURCE_EXCEEDED`
 *   and transparently spawning a fresh Worker on subsequent calls.
 * - Destroys the Worker immediately on `scrubTier2State()` (Vault lock / `visibilitychange -> hidden`).
 */
export class DesktopPluginHost {
  private readonly timeoutMs: number;
  private readonly workerFactory: () => PluginWorkerLike;
  private worker: PluginWorkerLike | null = null;
  private workerCompiledIds = new Set<string>();
  private wasmBytesCache = new Map<string, Uint8Array>();
  private wasmFetchInflight = new Map<string, Promise<Uint8Array>>();
  private pending = new Map<number, PendingWorkerCall>();
  private nextCallId = 1;

  constructor(
    private readonly api: LocalApiClient,
    opts: DesktopPluginHostOptions = {},
  ) {
    this.timeoutMs = opts.timeoutMs ?? DEFAULT_PLUGIN_WORKER_TIMEOUT_MS;
    this.workerFactory = opts.workerFactory ?? defaultWorkerFactory;
  }

  private ensureWorker(): PluginWorkerLike {
    if (this.worker) return this.worker;
    const w = this.workerFactory();
    w.onmessage = (ev: MessageEvent<WorkerPluginResponse>) => {
      const msg = ev.data;
      if (!msg || typeof msg.id !== "number") return;
      const entry = this.pending.get(msg.id);
      if (!entry) return;
      this.pending.delete(msg.id);
      clearTimeout(entry.timer);
      if (msg.ok) {
        entry.resolve(msg.result);
      } else {
        entry.reject(
          new LocalApiError(422, {
            code: msg.error.code || "PLUGIN_EXECUTION_FAILED",
            message: msg.error.message || "Plugin execution failed in Web Worker",
          }),
        );
      }
    };
    w.onerror = (ev: ErrorEvent | Event) => {
      const detail = "message" in ev && typeof ev.message === "string" && ev.message ? ev.message : "Worker crashed";
      this.abortWorkerWithError("PLUGIN_EXECUTION_FAILED", `Plugin Web Worker error: ${detail}`);
    };
    if ("onmessageerror" in w) {
      w.onmessageerror = () => {
        this.abortWorkerWithError("PLUGIN_EXECUTION_FAILED", "Plugin Web Worker message deserialization failed");
      };
    }
    this.worker = w;
    this.workerCompiledIds.clear();
    return w;
  }

  private abortWorkerWithError(code: string, message: string): void {
    const active = this.worker;
    this.worker = null;
    this.workerCompiledIds.clear();
    if (active) {
      try {
        active.onmessage = null;
        active.onerror = null;
        active.terminate();
      } catch {
        // ignore termination errors
      }
    }
    const entries = [...this.pending.values()];
    this.pending.clear();
    for (const entry of entries) {
      clearTimeout(entry.timer);
      entry.reject(new LocalApiError(422, { code, message }));
    }
  }

  private async loadVerifiedWasmBytes(pluginId: string): Promise<Uint8Array> {
    const cached = this.wasmBytesCache.get(pluginId);
    if (cached) return cached;
    const existing = this.wasmFetchInflight.get(pluginId);
    if (existing) return existing;
    if (!this.api.getPluginWasmBytes) {
      throw new LocalApiError(501, {
        code: "PLUGIN_INVALID_MANIFEST",
        message: "Local daemon does not support GET /v1/local/plugins/:id/module.wasm",
      });
    }
    const p = this.api
      .getPluginWasmBytes(pluginId)
      .then((bytes) => {
        this.wasmBytesCache.set(pluginId, bytes);
        this.wasmFetchInflight.delete(pluginId);
        return bytes;
      })
      .catch((err) => {
        this.wasmFetchInflight.delete(pluginId);
        throw err;
      });
    this.wasmFetchInflight.set(pluginId, p);
    return p;
  }

  /**
   * Execute a `tier2_capable = true` zero-import `.wasm` plugin on unlocked Tier 2 plaintext
   * strictly inside the isolated `'self'` Web Worker (`0` Daemon `/invoke` requests, `0` `VKEK` exposure).
   */
  async invokeTier2Wasm(params: Tier2WorkerInvokeParams): Promise<PluginResult> {
    const { plugin, slot, action, plaintext, lang } = params;
    if (plugin.runtime !== "wasm" || !plugin.tier2_capable) {
      throw new LocalApiError(423, {
        code: "BLOCK_LOCKED",
        message: `Plugin '${plugin.id}' is not Tier 2 capable and cannot inspect or modify Vault blocks`,
      });
    }

    const wasmBytes = await this.loadVerifiedWasmBytes(plugin.id);
    const worker = this.ensureWorker();
    const id = this.nextCallId++;
    const needsModuleTransfer = !this.workerCompiledIds.has(plugin.id);
    const maxPages = resolveWorkerMaxPages(plugin.memory_limit_bytes);
    const mergedArgs = buildPluginDefaultArgs(plugin, params.args);

    return new Promise<PluginResult>((resolve, reject) => {
      const timer = setTimeout(() => {
        if (!this.pending.has(id)) return;
        this.abortWorkerWithError(
          "PLUGIN_RESOURCE_EXCEEDED",
          `Plugin '${plugin.id}' exceeded ${this.timeoutMs} ms execution limit; Worker terminated cleanly`,
        );
      }, this.timeoutMs);

      this.pending.set(id, {
        id,
        timer,
        resolve: (res) => {
          this.workerCompiledIds.add(plugin.id);
          resolve(res);
        },
        reject,
      });

      const req: WorkerPluginRequest = {
        id,
        pluginId: plugin.id,
        ...(needsModuleTransfer ? { wasmBytes: wasmBytes.slice() } : {}),
        maxPages,
        slot,
        action,
        plaintext,
        lang,
        args: mergedArgs,
      };

      try {
        worker.postMessage(req);
      } catch (err) {
        this.pending.delete(id);
        clearTimeout(timer);
        const msg = err instanceof Error ? err.message : String(err);
        reject(new LocalApiError(422, { code: "PLUGIN_EXECUTION_FAILED", message: msg }));
      }
    });
  }

  /**
   * Execute a Tier 1 plugin via Daemon `POST /v1/local/plugins/:id/invoke`.
   * Client-side `SEC-03` / `SEC-10` hard guard: refuses any call where `isBlockLocked === true` before
   * issuing any network request!
   */
  async invokeTier1Daemon(params: Tier1DaemonInvokeParams) {
    if (params.isBlockLocked) {
      throw new LocalApiError(423, {
        code: "BLOCK_LOCKED",
        message: "SEC-10 guard: locked Vault blocks must never be sent to Daemon /v1/local/plugins/:id/invoke",
      });
    }
    if (!this.api.invokePlugin) {
      throw new LocalApiError(501, {
        code: "PLUGIN_EXECUTION_FAILED",
        message: "Plugin API is unavailable on this daemon",
      });
    }
    const resp = await this.api.invokePlugin(params.plugin.id, {
      slot: params.slot,
      action_or_command_id: params.action,
      ...(params.blockId ? { block_id: params.blockId } : {}),
      ...(params.expectedHeads && params.expectedHeads.length > 0
        ? { expected_heads: [...params.expectedHeads] }
        : {}),
      args: buildPluginDefaultArgs(params.plugin, params.args),
    });
    const validated = validatePluginResultForSlot(parsePluginResult(resp.result), resp.slot, false);
    return {
      ...resp,
      result: validated,
    };
  }

  /** Terminate active Worker immediately so zero decrypted Tier 2 plaintext lingers in Worker memory (`SEC-03`). */
  scrubTier2State(): void {
    if (this.worker || this.pending.size > 0) {
      this.abortWorkerWithError("BLOCK_LOCKED", "Vault locked — Tier 2 plugin Worker terminated");
    }
  }

  invalidateWasmCache(pluginId?: string): void {
    if (pluginId) {
      this.wasmBytesCache.delete(pluginId);
      this.workerCompiledIds.delete(pluginId);
    } else {
      this.wasmBytesCache.clear();
      this.workerCompiledIds.clear();
    }
  }

  destroy(): void {
    this.scrubTier2State();
    this.wasmBytesCache.clear();
    this.wasmFetchInflight.clear();
  }
}
