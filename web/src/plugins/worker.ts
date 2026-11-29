/**
 * Dedicated `'self'` Web Worker for Tier 2 zero-import Core WASM plugin execution (`M5-P3`, `SEC-03`, `SEC-10`).
 *
 * Security invariants:
 * - Receives ONLY `{ id, pluginId, wasmBytes?, maxPages?, slot, action, plaintext, lang, args }`.
 * - NEVER receives `VKEK`, `VaultHeaderV1`, `MNW1`, `MNB1`, or `WasmVaultSession`.
 * - Enforces `INV-PLUGIN-ZERO-IMPORT` (`WebAssembly.Module.imports(mod).length === 0`) and Section-5
 *   linear memory clamping (`<= 256` pages / `16 MiB`) BEFORE instantiation.
 * - Instantiates a fresh `WebAssembly.Instance` on every single invocation so linear memory is discarded
 *   immediately after each call; host also terminates this Worker whenever the Vault locks.
 */

import type { PluginResult, PluginSlot } from "../types";
import {
  compileZeroImportPluginModule,
  invokeCompiledWasmPlugin,
  PluginSandboxError,
  resolveWorkerMaxPages,
  WORKER_MAX_WASM_PAGES,
  type CompiledZeroImportPlugin,
} from "./sandbox";

export interface WorkerPluginRequest {
  readonly id: number;
  readonly pluginId: string;
  readonly wasmBytes?: Uint8Array;
  readonly maxPages?: number;
  readonly slot: PluginSlot;
  readonly action: string;
  readonly plaintext: string;
  readonly lang: string;
  readonly args: Readonly<Record<string, unknown>>;
}

export type WorkerPluginResponse =
  | {
      readonly id: number;
      readonly ok: true;
      readonly result: PluginResult;
      readonly finalMemoryBytes: number;
    }
  | {
      readonly id: number;
      readonly ok: false;
      readonly error: {
        readonly code: string;
        readonly message: string;
      };
    };

const FORBIDDEN_SECRET_KEYS = [
  "vkek",
  "vkek_b64",
  "vaultSession",
  "vault_session",
  "passphrase",
  "recoveryWords",
  "recovery_words",
  "mnw1",
  "mnw1_b64",
] as const;

const compiledCache = new Map<string, CompiledZeroImportPlugin>();

function isValidSlot(v: unknown): v is PluginSlot {
  return v === "transform" || v === "command" || v === "inspector" || v === "reactor";
}

function validateWorkerMessage(raw: unknown): WorkerPluginRequest {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) {
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "invalid Worker request message");
  }
  const rec = raw as Record<string, unknown>;
  for (const forbidden of FORBIDDEN_SECRET_KEYS) {
    if (forbidden in rec && rec[forbidden] !== undefined) {
      throw new PluginSandboxError(
        "PLUGIN_EXECUTION_FAILED",
        `SEC-10 violation: forbidden key material '${forbidden}' rejected at Worker boundary`,
      );
    }
  }
  if (typeof rec.id !== "number" || !Number.isInteger(rec.id)) {
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "Worker request missing integer 'id'");
  }
  if (typeof rec.pluginId !== "string" || !rec.pluginId) {
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "Worker request missing 'pluginId'");
  }
  if (!isValidSlot(rec.slot)) {
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "Worker request missing valid 'slot'");
  }
  if (typeof rec.action !== "string" || !rec.action) {
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "Worker request missing 'action'");
  }
  if (typeof rec.plaintext !== "string" || typeof rec.lang !== "string") {
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "Worker request missing string 'plaintext' or 'lang'");
  }
  const wasmBytes =
    rec.wasmBytes instanceof Uint8Array
      ? rec.wasmBytes
      : rec.wasmBytes instanceof ArrayBuffer
        ? new Uint8Array(rec.wasmBytes)
        : undefined;
  const maxPages =
    typeof rec.maxPages === "number" && Number.isFinite(rec.maxPages)
      ? Math.max(1, Math.min(WORKER_MAX_WASM_PAGES, Math.floor(rec.maxPages)))
      : WORKER_MAX_WASM_PAGES;
  const args =
    typeof rec.args === "object" && rec.args !== null && !Array.isArray(rec.args)
      ? (rec.args as Readonly<Record<string, unknown>>)
      : {};

  return {
    id: rec.id,
    pluginId: rec.pluginId,
    ...(wasmBytes ? { wasmBytes } : {}),
    maxPages,
    slot: rec.slot,
    action: rec.action,
    plaintext: rec.plaintext,
    lang: rec.lang,
    args,
  };
}

export async function handleWorkerRequest(raw: unknown): Promise<WorkerPluginResponse> {
  let reqId = -1;
  if (typeof raw === "object" && raw !== null && typeof (raw as { id?: unknown }).id === "number") {
    reqId = (raw as { id: number }).id;
  }
  try {
    const req = validateWorkerMessage(raw);
    reqId = req.id;

    let compiled = compiledCache.get(req.pluginId);
    if (req.wasmBytes) {
      if (!compiled || compiled.byteLength !== req.wasmBytes.byteLength || compiled.maxPages !== req.maxPages) {
        compiled = await compileZeroImportPluginModule(req.wasmBytes, req.maxPages);
        compiledCache.set(req.pluginId, compiled);
      }
    }
    if (!compiled) {
      throw new PluginSandboxError(
        "PLUGIN_INVALID_MANIFEST",
        `WASM module for plugin '${req.pluginId}' is not loaded in Worker`,
      );
    }

    const out = await invokeCompiledWasmPlugin(compiled, {
      pluginId: req.pluginId,
      slot: req.slot,
      action: req.action,
      plaintext: req.plaintext,
      lang: req.lang,
      args: req.args,
    });

    return {
      id: reqId,
      ok: true,
      result: out.result,
      finalMemoryBytes: out.finalMemoryBytes,
    };
  } catch (err) {
    if (err instanceof PluginSandboxError) {
      return {
        id: reqId,
        ok: false,
        error: { code: err.code, message: err.message },
      };
    }
    const msg = err instanceof Error ? err.message : String(err);
    return {
      id: reqId,
      ok: false,
      error: { code: "PLUGIN_EXECUTION_FAILED", message: msg },
    };
  }
}

interface DedicatedWorkerScope {
  onmessage: ((ev: MessageEvent<unknown>) => void) | null;
  postMessage(message: WorkerPluginResponse): void;
}

const workerScope = globalThis as unknown as Partial<DedicatedWorkerScope>;
if (typeof workerScope.postMessage === "function" && typeof document === "undefined") {
  workerScope.onmessage = (ev: MessageEvent<unknown>) => {
    void handleWorkerRequest(ev.data).then((resp) => {
      (workerScope as DedicatedWorkerScope).postMessage(resp);
    });
  };
}
