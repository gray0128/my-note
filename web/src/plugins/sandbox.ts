import type {
  DeclarativeView,
  GutterAnnotation,
  KvEntry,
  PluginResult,
  PluginSlot,
  ToastLevel,
} from "../types";

export const WASM_PAGE_BYTES = 65_536;
/** Hard 16 MiB (256 pages) linear-memory ceiling inside desktop Web Worker (`S-Plugin-1`, `INV-PLUGIN-RESOURCE-BOUND`). */
export const WORKER_MAX_WASM_PAGES = 256;
export const PLUGIN_WASM_ABI_VERSION = 1;
const ZERO_LEN_SENTINEL_PTR = 1;

export type PluginErrorCode =
  | "PLUGIN_INVALID_MANIFEST"
  | "PLUGIN_RESOURCE_EXCEEDED"
  | "PLUGIN_EXECUTION_FAILED"
  | "BLOCK_LOCKED";

export class PluginSandboxError extends Error {
  constructor(
    public readonly code: PluginErrorCode,
    message: string,
  ) {
    super(message);
    this.name = "PluginSandboxError";
  }
}

export interface CompiledZeroImportPlugin {
  readonly module: WebAssembly.Module;
  readonly maxPages: number;
  readonly byteLength: number;
}

export interface SandboxInvokeInput {
  readonly pluginId: string;
  readonly slot: PluginSlot;
  readonly action: string;
  readonly plaintext: string;
  readonly lang: string;
  readonly args: Readonly<Record<string, unknown>>;
}

export interface SandboxInvokeOutput {
  readonly result: PluginResult;
  readonly finalMemoryBytes: number;
}

interface GuestExports {
  readonly memory: WebAssembly.Memory;
  readonly mynote_abi_version: () => number;
  readonly mynote_alloc: (len: number) => number;
  readonly mynote_invoke: (ptr: number, len: number) => bigint;
  readonly mynote_dealloc?: (ptr: number, len: number) => void;
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function readUleb128(bytes: Uint8Array, start: number, maxEnd: number): [value: number, nextOffset: number] {
  let result = 0;
  let shift = 0;
  let pos = start;
  for (let i = 0; i < 5; i++) {
    if (pos >= maxEnd) {
      throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "truncated ULEB128 integer in WASM binary");
    }
    const byte = bytes[pos++];
    if (i === 4 && (byte & 0xf0) !== 0) {
      throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "ULEB128 u32 overflow in WASM binary");
    }
    result |= (byte & 0x7f) << shift;
    if ((byte & 0x80) === 0) {
      return [result >>> 0, pos];
    }
    shift += 7;
  }
  throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "overlong ULEB128 integer in WASM binary");
}

function encodeUleb128(value: number): number[] {
  if (!Number.isInteger(value) || value < 0) {
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", `invalid unsigned LEB128 value: ${value}`);
  }
  let v = value >>> 0;
  const out: number[] = [];
  do {
    let byte = v & 0x7f;
    v >>>= 7;
    if (v !== 0) byte |= 0x80;
    out.push(byte);
  } while (v !== 0);
  return out;
}

export function resolveWorkerMaxPages(memoryLimitBytes?: number): number {
  if (memoryLimitBytes === undefined || !Number.isFinite(memoryLimitBytes) || memoryLimitBytes <= 0) {
    return WORKER_MAX_WASM_PAGES;
  }
  const pages = Math.floor(memoryLimitBytes / WASM_PAGE_BYTES);
  return Math.max(1, Math.min(WORKER_MAX_WASM_PAGES, pages));
}

/**
 * Parse WASM binary sections before `WebAssembly.compile` (`docs/spikes/s-plugin-1-wasmi.md` §3.1):
 * 1. Verifies `\0asm` version-1 header and well-formed section framing;
 * 2. Rejects any Import section (`secId === 2`) with `importCount > 0` (`INV-PLUGIN-ZERO-IMPORT`);
 * 3. Validates & clamps Memory section (`secId === 5`) so `maximum <= maxPages` (`<= 256` pages / `16 MiB`),
 *    rejecting multi-memory (`count > 1`), shared/memory64 flags (`flags & ~0x01`), `declMax < minPages`,
 *    and initial `minPages > maxPages` (`PLUGIN_RESOURCE_EXCEEDED`).
 */
export function enforceSection5MemoryCap(
  rawBytes: Uint8Array,
  maxPages = WORKER_MAX_WASM_PAGES,
): { patchedBytes: Uint8Array; effectiveMaxPages: number } {
  const cappedMaxPages = Math.max(1, Math.min(WORKER_MAX_WASM_PAGES, Math.floor(maxPages)));
  if (
    rawBytes.byteLength < 8 ||
    rawBytes[0] !== 0x00 ||
    rawBytes[1] !== 0x61 ||
    rawBytes[2] !== 0x73 ||
    rawBytes[3] !== 0x6d ||
    rawBytes[4] !== 0x01 ||
    rawBytes[5] !== 0x00 ||
    rawBytes[6] !== 0x00 ||
    rawBytes[7] !== 0x00
  ) {
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "invalid WASM binary header (expected \\0asm v1)");
  }

  const chunks: Uint8Array[] = [rawBytes.subarray(0, 8)];
  let offset = 8;
  let effectiveMaxPages = cappedMaxPages;
  let sawMemorySection = false;

  while (offset < rawBytes.byteLength) {
    const secStart = offset;
    const secId = rawBytes[offset++];
    if (secId > 13) {
      throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", `unknown WASM section id ${secId}`);
    }
    const [secLen, bodyStart] = readUleb128(rawBytes, offset, rawBytes.byteLength);
    const secEnd = bodyStart + secLen;
    if (secEnd > rawBytes.byteLength) {
      throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", `truncated WASM section ${secId}`);
    }

    if (secId === 2) {
      const [importCount] = readUleb128(rawBytes, bodyStart, secEnd);
      if (importCount > 0) {
        throw new PluginSandboxError(
          "PLUGIN_INVALID_MANIFEST",
          `INV-PLUGIN-ZERO-IMPORT: WASM plugin declares ${importCount} host import(s); zero imports required`,
        );
      }
      chunks.push(rawBytes.subarray(secStart, secEnd));
    } else if (secId === 5) {
      if (sawMemorySection) {
        throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "duplicate WASM memory section");
      }
      sawMemorySection = true;
      const [memCount, p0] = readUleb128(rawBytes, bodyStart, secEnd);
      if (memCount > 1) {
        throw new PluginSandboxError(
          "PLUGIN_INVALID_MANIFEST",
          `multi-memory WASM modules (${memCount} memories) are forbidden`,
        );
      }
      if (memCount === 0) {
        if (p0 !== secEnd) {
          throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "trailing bytes in WASM memory section");
        }
        chunks.push(rawBytes.subarray(secStart, secEnd));
      } else {
        const [flags, p1] = readUleb128(rawBytes, p0, secEnd);
        if ((flags & ~0x01) !== 0) {
          throw new PluginSandboxError(
            "PLUGIN_INVALID_MANIFEST",
            `unsupported WASM memory flags 0x${flags.toString(16)} (shared/memory64 forbidden)`,
          );
        }
        const [minPages, p2] = readUleb128(rawBytes, p1, secEnd);
        let targetMax = cappedMaxPages;
        if ((flags & 0x01) !== 0) {
          const [declMax, p3] = readUleb128(rawBytes, p2, secEnd);
          if (p3 !== secEnd) {
            throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "trailing bytes in WASM memory section");
          }
          if (declMax < minPages) {
            throw new PluginSandboxError(
              "PLUGIN_INVALID_MANIFEST",
              `WASM memory maximum (${declMax}) is smaller than minimum (${minPages})`,
            );
          }
          targetMax = Math.min(declMax, cappedMaxPages);
        } else if (p2 !== secEnd) {
          throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "trailing bytes in WASM memory section");
        }

        if (minPages > cappedMaxPages) {
          throw new PluginSandboxError(
            "PLUGIN_RESOURCE_EXCEEDED",
            `initial WASM memory (${minPages} pages) exceeds Worker cap (${cappedMaxPages} pages / ${(cappedMaxPages * WASM_PAGE_BYTES) >> 20} MiB)`,
          );
        }

        effectiveMaxPages = targetMax;
        const bodyBytes = [
          ...encodeUleb128(1),
          0x01,
          ...encodeUleb128(minPages),
          ...encodeUleb128(effectiveMaxPages),
        ];
        const headerBytes = [5, ...encodeUleb128(bodyBytes.length)];
        const rewritten = new Uint8Array(headerBytes.length + bodyBytes.length);
        rewritten.set(headerBytes, 0);
        rewritten.set(bodyBytes, headerBytes.length);
        chunks.push(rewritten);
      }
    } else {
      chunks.push(rawBytes.subarray(secStart, secEnd));
    }

    offset = secEnd;
  }

  let totalLen = 0;
  for (const c of chunks) totalLen += c.byteLength;
  const patchedBytes = new Uint8Array(totalLen);
  let cursor = 0;
  for (const c of chunks) {
    patchedBytes.set(c, cursor);
    cursor += c.byteLength;
  }

  return { patchedBytes, effectiveMaxPages };
}

export async function compileZeroImportPluginModule(
  rawBytes: Uint8Array,
  maxPages = WORKER_MAX_WASM_PAGES,
): Promise<CompiledZeroImportPlugin> {
  const { patchedBytes, effectiveMaxPages } = enforceSection5MemoryCap(rawBytes, maxPages);
  let module: WebAssembly.Module;
  try {
    module = await WebAssembly.compile(patchedBytes as BufferSource);
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", `failed to compile WASM module: ${msg}`);
  }

  const imports = WebAssembly.Module.imports(module);
  if (imports.length !== 0) {
    throw new PluginSandboxError(
      "PLUGIN_INVALID_MANIFEST",
      `INV-PLUGIN-ZERO-IMPORT: compiled module requires ${imports.length} host import(s); zero imports required`,
    );
  }

  const exportMap = new Map<string, string>();
  for (const exp of WebAssembly.Module.exports(module)) {
    exportMap.set(exp.name, exp.kind);
  }
  if (exportMap.get("memory") !== "memory") {
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "WASM module missing exported linear 'memory'");
  }
  for (const reqFn of ["mynote_abi_version", "mynote_alloc", "mynote_invoke"] as const) {
    if (exportMap.get(reqFn) !== "function") {
      throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", `WASM module missing exported function '${reqFn}'`);
    }
  }
  const deallocKind = exportMap.get("mynote_dealloc");
  if (deallocKind !== undefined && deallocKind !== "function") {
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "export 'mynote_dealloc' must be a function if present");
  }

  return {
    module,
    maxPages: effectiveMaxPages,
    byteLength: rawBytes.byteLength,
  };
}

function parseDeclarativeView(raw: unknown): DeclarativeView {
  if (!isRecord(raw) || typeof raw.kind !== "string") {
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "DeclarativeView must be an object with string 'kind'");
  }
  switch (raw.kind) {
    case "markdown":
      if (typeof raw.markdown !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "markdown view requires string 'markdown'");
      }
      return { kind: "markdown", markdown: raw.markdown };
    case "mermaid":
      if (typeof raw.source !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "mermaid view requires string 'source'");
      }
      return { kind: "mermaid", source: raw.source };
    case "diff": {
      if (typeof raw.before !== "string" || typeof raw.after !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "diff view requires string 'before' and 'after'");
      }
      if (raw.before_label !== undefined && typeof raw.before_label !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "diff view 'before_label' must be a string");
      }
      if (raw.after_label !== undefined && typeof raw.after_label !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "diff view 'after_label' must be a string");
      }
      return {
        kind: "diff",
        before: raw.before,
        after: raw.after,
        ...(raw.before_label !== undefined ? { before_label: raw.before_label } : {}),
        ...(raw.after_label !== undefined ? { after_label: raw.after_label } : {}),
      };
    }
    case "table": {
      if (!Array.isArray(raw.columns) || !raw.columns.every((c): c is string => typeof c === "string")) {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "table view requires string[] 'columns'");
      }
      if (
        !Array.isArray(raw.rows) ||
        !raw.rows.every((r): r is string[] => Array.isArray(r) && r.every((cell) => typeof cell === "string"))
      ) {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "table view requires string[][] 'rows'");
      }
      return {
        kind: "table",
        columns: [...raw.columns],
        rows: raw.rows.map((r) => [...r]),
      };
    }
    case "kv": {
      if (!Array.isArray(raw.items)) {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "kv view requires 'items' array");
      }
      const items: KvEntry[] = raw.items.map((entry) => {
        if (!isRecord(entry) || typeof entry.key !== "string" || typeof entry.value !== "string") {
          throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "kv item requires string 'key' and 'value'");
        }
        return { key: entry.key, value: entry.value };
      });
      return { kind: "kv", items };
    }
    case "code":
      if (typeof raw.lang !== "string" || typeof raw.code !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "code view requires string 'lang' and 'code'");
      }
      return { kind: "code", lang: raw.lang, code: raw.code };
    default:
      throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", `unknown DeclarativeView kind '${raw.kind}'`);
  }
}

function isToastLevel(v: unknown): v is ToastLevel {
  return v === "info" || v === "success" || v === "warning" || v === "error";
}

export function parsePluginResult(raw: unknown): PluginResult {
  if (!isRecord(raw) || typeof raw.kind !== "string") {
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "PluginResult must be an object with string 'kind'");
  }
  switch (raw.kind) {
    case "noop":
      return { kind: "noop" };
    case "toast":
      if (!isToastLevel(raw.level) || typeof raw.message !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "toast result requires valid 'level' and 'message'");
      }
      return { kind: "toast", level: raw.level, message: raw.message };
    case "replace_content":
      if (typeof raw.content !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "replace_content requires string 'content'");
      }
      if (raw.lang !== undefined && typeof raw.lang !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "replace_content 'lang' must be a string");
      }
      return {
        kind: "replace_content",
        content: raw.content,
        ...(raw.lang !== undefined ? { lang: raw.lang } : {}),
      };
    case "insert_block":
      if (typeof raw.lang !== "string" || typeof raw.content !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "insert_block requires string 'lang' and 'content'");
      }
      if (raw.buffer !== undefined && typeof raw.buffer !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "insert_block 'buffer' must be a string");
      }
      if (raw.after_block_id !== undefined && typeof raw.after_block_id !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "insert_block 'after_block_id' must be a string");
      }
      return {
        kind: "insert_block",
        lang: raw.lang,
        content: raw.content,
        ...(raw.buffer !== undefined ? { buffer: raw.buffer } : {}),
        ...(raw.after_block_id !== undefined ? { after_block_id: raw.after_block_id } : {}),
      };
    case "gutter": {
      if (!Array.isArray(raw.annotations)) {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "gutter result requires 'annotations' array");
      }
      const annotations: GutterAnnotation[] = raw.annotations.map((item) => {
        if (
          !isRecord(item) ||
          typeof item.line !== "number" ||
          !Number.isInteger(item.line) ||
          item.line < 0 ||
          typeof item.text !== "string"
        ) {
          throw new PluginSandboxError(
            "PLUGIN_EXECUTION_FAILED",
            "gutter annotation requires non-negative integer 'line' and string 'text'",
          );
        }
        if (item.copy !== undefined && typeof item.copy !== "string") {
          throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "gutter annotation 'copy' must be a string");
        }
        return {
          line: item.line,
          text: item.text,
          ...(item.copy !== undefined ? { copy: item.copy } : {}),
        };
      });
      return { kind: "gutter", annotations };
    }
    case "view":
      if (typeof raw.title !== "string") {
        throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "view result requires string 'title'");
      }
      return {
        kind: "view",
        title: raw.title,
        view: parseDeclarativeView(raw.view),
      };
    default:
      throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", `unknown PluginResult kind '${raw.kind}'`);
  }
}

export function validatePluginResultForSlot(
  result: PluginResult,
  slot: PluginSlot,
  nonEmptyInput: boolean,
): PluginResult {
  if (slot === "inspector" && (result.kind === "replace_content" || result.kind === "insert_block")) {
    throw new PluginSandboxError(
      "PLUGIN_EXECUTION_FAILED",
      "inspector plugin is read-only and cannot mutate or insert blocks",
    );
  }
  if (nonEmptyInput && result.kind === "replace_content" && result.content.length === 0) {
    throw new PluginSandboxError(
      "PLUGIN_EXECUTION_FAILED",
      "plugin returned empty replace_content for non-empty input (zero-byte fuse)",
    );
  }
  return result;
}

function resolveGuestExports(rawExports: WebAssembly.Exports): GuestExports {
  const memory = rawExports.memory;
  const abiFn = rawExports.mynote_abi_version;
  const allocFn = rawExports.mynote_alloc;
  const invokeFn = rawExports.mynote_invoke;
  const deallocFn = rawExports.mynote_dealloc;

  if (!(memory instanceof WebAssembly.Memory)) {
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "WASM instance missing exported 'memory'");
  }
  if (typeof abiFn !== "function" || typeof allocFn !== "function" || typeof invokeFn !== "function") {
    throw new PluginSandboxError(
      "PLUGIN_INVALID_MANIFEST",
      "WASM instance missing required ABI exports (mynote_abi_version, mynote_alloc, mynote_invoke)",
    );
  }
  if (deallocFn !== undefined && typeof deallocFn !== "function") {
    throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "WASM export 'mynote_dealloc' must be a function");
  }
  return {
    memory,
    mynote_abi_version: abiFn as () => number,
    mynote_alloc: allocFn as (len: number) => number,
    mynote_invoke: invokeFn as (ptr: number, len: number) => bigint,
    ...(typeof deallocFn === "function" ? { mynote_dealloc: deallocFn as (ptr: number, len: number) => void } : {}),
  };
}

/**
 * Execute a single Core WASM 3-Export ABI v1 call on a fresh `WebAssembly.Instance`
 * (`0` host imports, `0` cross-block linear-memory residue, `<= maxPages * 64 KiB` memory bound).
 */
export async function invokeCompiledWasmPlugin(
  compiled: CompiledZeroImportPlugin,
  req: SandboxInvokeInput,
): Promise<SandboxInvokeOutput> {
  const maxBytes = compiled.maxPages * WASM_PAGE_BYTES;
  let instance: WebAssembly.Instance;
  try {
    instance = await WebAssembly.instantiate(compiled.module, {});
  } catch (err) {
    if (err instanceof RangeError) {
      throw new PluginSandboxError(
        "PLUGIN_RESOURCE_EXCEEDED",
        `WASM instantiation exceeded memory limit: ${err.message}`,
      );
    }
    const msg = err instanceof Error ? err.message : String(err);
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", `WASM instantiation failed: ${msg}`);
  }

  const exports = resolveGuestExports(instance.exports);
  if (exports.memory.buffer.byteLength > maxBytes) {
    throw new PluginSandboxError(
      "PLUGIN_RESOURCE_EXCEEDED",
      `WASM initial linear memory (${exports.memory.buffer.byteLength} B) exceeds cap (${maxBytes} B)`,
    );
  }

  let abiVer: number;
  try {
    abiVer = Number(exports.mynote_abi_version()) >>> 0;
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", `mynote_abi_version trapped: ${msg}`);
  }
  if (abiVer !== PLUGIN_WASM_ABI_VERSION) {
    throw new PluginSandboxError(
      "PLUGIN_INVALID_MANIFEST",
      `unsupported WASM plugin ABI version ${abiVer} (expected ${PLUGIN_WASM_ABI_VERSION})`,
    );
  }

  const envelope = {
    v: PLUGIN_WASM_ABI_VERSION,
    plugin_id: req.pluginId,
    slot: req.slot,
    action: req.action,
    content: req.plaintext,
    lang: req.lang,
    args: req.args,
  };
  const reqBytes = new TextEncoder().encode(JSON.stringify(envelope));
  if (reqBytes.byteLength > maxBytes) {
    throw new PluginSandboxError(
      "PLUGIN_RESOURCE_EXCEEDED",
      `plugin request payload (${reqBytes.byteLength} B) exceeds memory limit (${maxBytes} B)`,
    );
  }

  const reqLen = reqBytes.byteLength >>> 0;
  let reqPtr = ZERO_LEN_SENTINEL_PTR;
  if (reqLen > 0) {
    let rawPtr: unknown;
    try {
      rawPtr = exports.mynote_alloc(reqLen);
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      throw new PluginSandboxError("PLUGIN_RESOURCE_EXCEEDED", `mynote_alloc failed: ${msg}`);
    }
    reqPtr = Number(rawPtr) >>> 0;
    if (reqPtr === 0) {
      throw new PluginSandboxError("PLUGIN_RESOURCE_EXCEEDED", "mynote_alloc returned null (0) on allocation");
    }
    if (exports.memory.buffer.byteLength > maxBytes) {
      throw new PluginSandboxError(
        "PLUGIN_RESOURCE_EXCEEDED",
        `guest memory (${exports.memory.buffer.byteLength} B) exceeded cap (${maxBytes} B)`,
      );
    }
    const reqEnd = reqPtr + reqLen;
    if (reqEnd > exports.memory.buffer.byteLength) {
      throw new PluginSandboxError(
        "PLUGIN_EXECUTION_FAILED",
        `mynote_alloc range ${reqPtr}..${reqEnd} exceeds guest memory (${exports.memory.buffer.byteLength} B)`,
      );
    }
    new Uint8Array(exports.memory.buffer, reqPtr, reqLen).set(reqBytes);
  }

  let packed: bigint;
  try {
    const rawRet = exports.mynote_invoke(reqPtr, reqLen);
    if (typeof rawRet !== "bigint") {
      throw new PluginSandboxError("PLUGIN_INVALID_MANIFEST", "mynote_invoke must return i64 (BigInt)");
    }
    packed = BigInt.asUintN(64, rawRet);
  } catch (err) {
    if (err instanceof PluginSandboxError) throw err;
    if (err instanceof RangeError || exports.memory.buffer.byteLength > maxBytes) {
      throw new PluginSandboxError(
        "PLUGIN_RESOURCE_EXCEEDED",
        `plugin exceeded linear memory bound (${maxBytes} B)`,
      );
    }
    const msg = err instanceof Error ? err.message : String(err);
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", `mynote_invoke trapped: ${msg}`);
  }

  if (exports.memory.buffer.byteLength > maxBytes) {
    throw new PluginSandboxError(
      "PLUGIN_RESOURCE_EXCEEDED",
      `guest memory (${exports.memory.buffer.byteLength} B) exceeded cap (${maxBytes} B)`,
    );
  }

  const respPtr = Number((packed >> 32n) & 0xffff_ffffn) >>> 0;
  const respLen = Number(packed & 0xffff_ffffn) >>> 0;

  let respBytes: Uint8Array;
  if (respLen === 0) {
    respBytes = new Uint8Array(0);
  } else {
    const respEnd = respPtr + respLen;
    if (respEnd > exports.memory.buffer.byteLength) {
      throw new PluginSandboxError(
        "PLUGIN_EXECUTION_FAILED",
        `plugin response slice ${respPtr}..${respEnd} exceeds guest memory (${exports.memory.buffer.byteLength} B)`,
      );
    }
    respBytes = new Uint8Array(exports.memory.buffer, respPtr, respLen).slice();
  }

  if (exports.mynote_dealloc) {
    try {
      if (reqLen > 0) exports.mynote_dealloc(reqPtr, reqLen);
      if (respLen > 0) exports.mynote_dealloc(respPtr, respLen);
    } catch {
      // Ignore dealloc trap after response bytes have already been copied out
    }
  }

  let respText: string;
  try {
    respText = new TextDecoder("utf-8", { fatal: true }).decode(respBytes);
  } catch {
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", "plugin emitted non-UTF-8 response bytes");
  }

  let parsedJson: unknown;
  try {
    parsedJson = JSON.parse(respText);
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    throw new PluginSandboxError("PLUGIN_EXECUTION_FAILED", `plugin emitted invalid JSON: ${msg}`);
  }

  const result = validatePluginResultForSlot(
    parsePluginResult(parsedJson),
    req.slot,
    req.plaintext.length > 0,
  );

  return {
    result,
    finalMemoryBytes: exports.memory.buffer.byteLength,
  };
}
