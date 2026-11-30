import { describe, expect, it, vi } from "vitest";
import { MyNoteApp } from "../src/app";
import type { LocalApiClient } from "../src/api";
import { setLocale } from "../src/i18n";
import { getOfficialPluginMeta } from "../src/plugins/catalog";
import { DesktopPluginHost, type PluginWorkerLike } from "../src/plugins/host";
import { mountDeclarativeView, PluginViewModalController } from "../src/plugins/renderer";
import {
  compileZeroImportPluginModule,
  enforceSection5MemoryCap,
  invokeCompiledWasmPlugin,
  parsePluginResult,
  PluginSandboxError,
  validatePluginResultForSlot,
  WORKER_MAX_WASM_PAGES,
} from "../src/plugins/sandbox";
import { handleWorkerRequest } from "../src/plugins/worker";
import type { BlockDto, BootstrapResponse, DeclarativeView, PluginSummaryDto } from "../src/types";

function uleb(n: number): number[] {
  const out: number[] = [];
  let v = n >>> 0;
  do {
    let b = v & 0x7f;
    v >>>= 7;
    if (v !== 0) b |= 0x80;
    out.push(b);
  } while (v !== 0);
  return out;
}

function sleb64(val: bigint): number[] {
  const out: number[] = [];
  let v = BigInt.asIntN(64, val);
  while (true) {
    const byte = Number(v & 0x7fn);
    v >>= 7n;
    const signBit = (byte & 0x40) !== 0;
    if ((v === 0n && !signBit) || (v === -1n && signBit)) {
      out.push(byte);
      return out;
    }
    out.push(byte | 0x80);
  }
}

function section(id: number, body: number[]): number[] {
  return [id, ...uleb(body.length), ...body];
}

function encodeStr(s: string): number[] {
  const bytes = Array.from(new TextEncoder().encode(s));
  return [...uleb(bytes.length), ...bytes];
}

/** Synthesize a valid zero-import Core WASM ABI v1 module returning `jsonObj` from `mynote_invoke`. */
function buildStaticJsonWasm(
  jsonObj: unknown,
  opts: {
    memFlags?: number;
    minPages?: number;
    maxPages?: number;
    abiVersion?: number;
    invokeBodyOverride?: number[];
    extraMemories?: number;
    withHostImport?: boolean;
  } = {},
): Uint8Array {
  const respBytes = Array.from(new TextEncoder().encode(JSON.stringify(jsonObj)));
  const dataOffset = 256;
  const packed = (BigInt(dataOffset) << 32n) | BigInt(respBytes.length);

  // Types: 0=() -> i32, 1=(i32) -> i32, 2=(i32,i32) -> i64, 3=(i32,i32) -> ()
  const typeSec = section(1, [
    4,
    0x60, 0x00, 0x01, 0x7f,
    0x60, 0x01, 0x7f, 0x01, 0x7f,
    0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7e,
    0x60, 0x02, 0x7f, 0x7f, 0x00,
  ]);

  const importSec = opts.withHostImport
    ? section(2, [1, ...encodeStr("env"), ...encodeStr("host_ping"), 0x00, 0x00])
    : [];
  const fnIndexShift = opts.withHostImport ? 1 : 0;

  const funcSec = section(3, [4, 0, 1, 2, 3]);

  const memFlags = opts.memFlags ?? 0x01;
  const minPages = opts.minPages ?? 2;
  const maxPages = opts.maxPages ?? 16;
  const memCount = 1 + (opts.extraMemories ?? 0);
  const singleMem =
    (memFlags & 0x01) !== 0
      ? [memFlags, ...uleb(minPages), ...uleb(maxPages)]
      : [memFlags, ...uleb(minPages)];
  const memBody = [memCount];
  for (let i = 0; i < memCount; i++) memBody.push(...singleMem);
  const memSec = section(5, memBody);

  const exportSec = section(7, [
    5,
    ...encodeStr("memory"), 0x02, 0x00,
    ...encodeStr("mynote_abi_version"), 0x00, ...uleb(0 + fnIndexShift),
    ...encodeStr("mynote_alloc"), 0x00, ...uleb(1 + fnIndexShift),
    ...encodeStr("mynote_invoke"), 0x00, ...uleb(2 + fnIndexShift),
    ...encodeStr("mynote_dealloc"), 0x00, ...uleb(3 + fnIndexShift),
  ]);

  const abiVer = opts.abiVersion ?? 1;
  const fn0 = [0x00, 0x41, ...sleb64(BigInt(abiVer)), 0x0b];
  // mynote_alloc: return 65536 if len <= 65536 else 0
  const fn1 = [
    0x00,
    0x20, 0x00,
    0x41, 0x80, 0x80, 0x04,
    0x4c,
    0x04, 0x7f,
    0x41, 0x80, 0x80, 0x04,
    0x05,
    0x41, 0x00,
    0x0b,
    0x0b,
  ];
  const fn2 = opts.invokeBodyOverride ?? [0x00, 0x42, ...sleb64(packed), 0x0b];
  const fn3 = [0x00, 0x0b];
  const codeSec = section(10, [
    4,
    ...uleb(fn0.length), ...fn0,
    ...uleb(fn1.length), ...fn1,
    ...uleb(fn2.length), ...fn2,
    ...uleb(fn3.length), ...fn3,
  ]);

  const dataSec = section(11, [
    1,
    0x00,
    0x41, ...sleb64(BigInt(dataOffset)), 0x0b,
    ...uleb(respBytes.length),
    ...respBytes,
  ]);

  return new Uint8Array([
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    ...typeSec,
    ...importSec,
    ...funcSec,
    ...memSec,
    ...exportSec,
    ...codeSec,
    ...dataSec,
  ]);
}

function assertDomClean(root: ParentNode): void {
  const forbidden = new Set(["script", "iframe", "object", "embed", "form", "foreignobject", "style", "img"]);
  const nodes = root instanceof Element ? [root, ...Array.from(root.querySelectorAll("*"))] : Array.from(root.querySelectorAll("*"));
  for (const el of nodes) {
    const tag = el.localName.toLowerCase();
    const isCmWidgetBuffer =
      tag === "img" &&
      el.classList.contains("cm-widgetBuffer") &&
      Boolean(el.closest(".cm-editor")) &&
      el.getAttribute("src") === null;
    if (!isCmWidgetBuffer) {
      expect(forbidden.has(tag), `unexpected forbidden tag <${tag}>`).toBe(false);
    }
    const insideCmInternal = Boolean(el.closest(".cm-editor")) && !el.classList.contains("cm-plugin-gutter-pill");
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      expect(name.startsWith("on"), `unexpected event handler ${name}`).toBe(false);
      if (!insideCmInternal) {
        expect(name === "style", `unexpected inline style on <${tag}.${el.className}>`).toBe(false);
      }
      if (name === "href" || name === "src" || name === "xlink:href") {
        expect(/^\s*(?:javascript|vbscript|data):/i.test(attr.value)).toBe(false);
      }
    }
  }
}

describe("M5-P3 WASM Worker Sandbox, Section-5 Clamping, Safe Renderers & Cmd+K UI", () => {
  it("enforces INV-PLUGIN-ZERO-IMPORT and clamps WASM Section-5 memory <= 256 pages (16 MiB)", async () => {
    // 1. Rejects host import before instantiation
    const evilImport = buildStaticJsonWasm({ kind: "noop" }, { withHostImport: true });
    await expect(compileZeroImportPluginModule(evilImport)).rejects.toMatchObject({
      code: "PLUGIN_INVALID_MANIFEST",
    });

    // 2. Rejects multi-memory > 1
    const multiMem = buildStaticJsonWasm({ kind: "noop" }, { extraMemories: 1 });
    expect(() => enforceSection5MemoryCap(multiMem)).toThrowError(PluginSandboxError);

    // 3. Rejects initial minPages > 256 (32 MiB initial bomb)
    const initBomb = buildStaticJsonWasm({ kind: "noop" }, { minPages: 512, maxPages: 1024 });
    await expect(compileZeroImportPluginModule(initBomb)).rejects.toMatchObject({
      code: "PLUGIN_RESOURCE_EXCEEDED",
    });

    // 4. Clamps unbounded memory (flags=0x00) to 256 pages (16 MiB) so memory.grow(1024) returns -1!
    // invokeBody: i32.const 1024; memory.grow 0; i32.const 0; i32.lt_s; if unreachable end; i64.const 0; end
    const growTrapBody = [
      0x00,
      0x41, 0x80, 0x08, // i32.const 1024 (64 MiB)
      0x40, 0x00,       // memory.grow 0 -> must return -1 due to Section-5 clamp!
      0x41, 0x00,
      0x48,             // i32.lt_s
      0x04, 0x40,       // if (void)
      0x00,             // unreachable
      0x0b,             // end
      0x42, 0x00,       // i64.const 0
      0x0b,
    ];
    const growBomb = buildStaticJsonWasm({ kind: "noop" }, { memFlags: 0x00, minPages: 1, invokeBodyOverride: growTrapBody });
    const clamped = enforceSection5MemoryCap(growBomb);
    expect(clamped.effectiveMaxPages).toBe(WORKER_MAX_WASM_PAGES);
    const compiledBomb = await compileZeroImportPluginModule(growBomb);
    await expect(
      invokeCompiledWasmPlugin(compiledBomb, {
        pluginId: "grow-bomb",
        slot: "inspector",
        action: "boom",
        plaintext: "hello",
        lang: "text",
        args: {},
      }),
    ).rejects.toBeInstanceOf(PluginSandboxError);

    // 5. Valid zero-import module executes on fresh instance and returns typed PluginResult
    const okWasm = buildStaticJsonWasm({
      kind: "gutter",
      annotations: [{ line: 1, text: "= 42", copy: "42" }],
    });
    const compiledOk = await compileZeroImportPluginModule(okWasm);
    const out = await invokeCompiledWasmPlugin(compiledOk, {
      pluginId: "calc",
      slot: "inspector",
      action: "eval-gutter",
      plaintext: "21 * 2",
      lang: "calc",
      args: { precision: 6 },
    });
    expect(out.result).toEqual({
      kind: "gutter",
      annotations: [{ line: 1, text: "= 42", copy: "42" }],
    });
    expect(out.finalMemoryBytes).toBeLessThanOrEqual(WORKER_MAX_WASM_PAGES * 65_536);
  });

  it("rejects forbidden secret keys at Worker boundary and enforces slot fuses", async () => {
    const leakResp = await handleWorkerRequest({
      id: 7,
      pluginId: "calc",
      slot: "inspector",
      action: "eval-gutter",
      plaintext: "1+1",
      lang: "calc",
      args: {},
      vkek: "MUST_NEVER_BE_SENT",
    });
    expect(leakResp.ok).toBe(false);
    if (!leakResp.ok) {
      expect(leakResp.error.message).toContain("SEC-10 violation");
    }

    // Inspector read-only fuse
    expect(() =>
      validatePluginResultForSlot(
        parsePluginResult({ kind: "replace_content", content: "mutated" }),
        "inspector",
        true,
      ),
    ).toThrow(/read-only/);

    // Zero-byte fuse on non-empty input
    expect(() =>
      validatePluginResultForSlot(
        parsePluginResult({ kind: "replace_content", content: "" }),
        "transform",
        true,
      ),
    ).toThrow(/zero-byte fuse/);
  });

  it("terminates timed-out Worker cleanly via worker.terminate() and recovers on next call", async () => {
    let spawnedWorkers = 0;
    let terminatedWorkers = 0;
    const okWasm = buildStaticJsonWasm({ kind: "toast", level: "info", message: "Recovered OK" });

    const mockApi: Partial<LocalApiClient> = {
      getPluginWasmBytes: vi.fn(async () => okWasm),
    };

    let shouldHang = true;
    const host = new DesktopPluginHost(mockApi as LocalApiClient, {
      timeoutMs: 40,
      workerFactory: (): PluginWorkerLike => {
        spawnedWorkers++;
        const workerObj: PluginWorkerLike = {
          onmessage: null,
          onerror: null,
          postMessage(msg) {
            if (shouldHang) {
              // Simulate infinite loop in WASM — never responds
              return;
            }
            void handleWorkerRequest(msg).then((resp) => {
              workerObj.onmessage?.({ data: resp } as MessageEvent);
            });
          },
          terminate() {
            terminatedWorkers++;
          },
        };
        return workerObj;
      },
    });

    const pluginDto: PluginSummaryDto = {
      id: "calc",
      name: "Inline Calculator",
      version: "0.1.0",
      runtime: "wasm",
      tier2_capable: true,
      slots: ["inspector"],
      contributes: { inspectors: [{ id: "eval", title: "Evaluate", languages: ["calc"] }] },
      options: [],
      status: "valid",
    };

    await expect(
      host.invokeTier2Wasm({
        plugin: pluginDto,
        slot: "inspector",
        action: "eval",
        plaintext: "1+1",
        lang: "calc",
      }),
    ).rejects.toMatchObject({
      body: { code: "PLUGIN_RESOURCE_EXCEEDED" },
    });
    expect(spawnedWorkers).toBe(1);
    expect(terminatedWorkers).toBe(1);

    // Next call spawns a fresh Worker and succeeds
    shouldHang = false;
    const recovered = await host.invokeTier2Wasm({
      plugin: pluginDto,
      slot: "inspector",
      action: "eval",
      plaintext: "1+1",
      lang: "calc",
    });
    expect(recovered).toEqual({ kind: "toast", level: "info", message: "Recovered OK" });
    expect(spawnedWorkers).toBe(2);
  });

  it("renders all 6 DeclarativeView kinds with zero XSS, zero forbidden tags, and zero inline styles", async () => {
    const xss = '<script>window.__xss=1</script><img src="https://evil.example/x.png" onerror="alert(1)"><svg onload="alert(1)"><foreignObject><iframe src="https://evil.example"></iframe></foreignObject></svg>';
    const views: DeclarativeView[] = [
      { kind: "markdown", markdown: `# Heading\n\n${xss}\n\n[bad](javascript:alert(1))` },
      {
        kind: "mermaid",
        source: `graph TD\n  A["<script>alert(1)</script>"] --> B["<foreignObject><iframe></iframe></foreignObject>"]\n  click A "javascript:alert(1)"`,
      },
      {
        kind: "diff",
        before: `old line\n${xss}`,
        after: `new line\n${xss}`,
        before_label: `before ${xss}`,
        after_label: `after ${xss}`,
      },
      {
        kind: "table",
        columns: ["expr", `val ${xss}`],
        rows: [["2 + 2", `4 ${xss}`]],
      },
      {
        kind: "kv",
        items: [{ key: `root.${xss}`, value: xss }],
      },
      {
        kind: "code",
        lang: `json ${xss}`,
        code: `{"evil": ${JSON.stringify(xss)}}`,
      },
    ];

    for (const view of views) {
      const host = document.createElement("div");
      const handle = mountDeclarativeView(host, view, {
        isTier2: true,
      });
      await new Promise((r) => setTimeout(r, 80));
      assertDomClean(host);
      handle.destroy();
      expect(host.childElementCount).toBe(0);
    }

    const modal = new PluginViewModalController();
    modal.open({
      title: `Inspect ${xss}`,
      pluginName: "json-inspect",
      view: { kind: "kv", items: [{ key: "secret", value: "top-secret" }] },
      isTier2: true,
    });
    expect(modal.isOpen()).toBe(true);
    assertDomClean(modal.backdropEl);
    modal.scrubIfTier2();
    expect(modal.isOpen()).toBe(false);
    expect(modal.modalEl.querySelector('[data-testid="plugin-view-body"]')?.textContent).toBe("");
    expect(modal.modalEl.textContent).not.toContain("top-secret");
  });

  it("opens Cmd+K palette, runs Tier 1 & locked-guard plugin checks, and renders CM6 gutter pills", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);

    const blk1: BlockDto = {
      id: "blk_1",
      buffer_id: "buf_1",
      position: "a0",
      lang: "calc",
      is_locked: false,
      has_unlocked_concurrent_version: false,
      public_hint: null,
      head_op_ids: ["op_1"],
      display_op_id: "op_1",
      has_conflict: false,
      content: "21 * 2",
      versions: [
        {
          op_id: "op_1",
          hlc: "1-0-dev",
          device_id: "dev_test",
          actor: "human",
          is_display: true,
          is_locked: false,
          key_id: "key_1",
          content: "21 * 2",
        },
      ],
      updated_at_ms: 1700000000000,
    };

    const calcPlugin: PluginSummaryDto = {
      id: "calc",
      name: "Inline Calculator",
      version: "0.1.0",
      runtime: "wasm",
      tier2_capable: true,
      slots: ["transform", "inspector"],
      contributes: {
        transforms: [{ id: "eval-replace", title: "Evaluate & Append Results", languages: ["calc", "text"] }],
        inspectors: [{ id: "eval-gutter", title: "Annotate Line Results", languages: ["calc", "text"] }],
      },
      options: [{ key: "precision", kind: "number", default: 6 }],
      status: "valid",
    };

    const invokeSpy = vi.fn(async () => ({
      plugin_id: "calc",
      slot: "inspector" as const,
      action: "eval-gutter",
      actor: "plugin:calc",
      result: {
        kind: "gutter" as const,
        annotations: [{ line: 1, text: "= 42 <script>x</script>", copy: "42" }],
      },
      receipt: null,
    }));

    const api: LocalApiClient = {
      async bootstrap(): Promise<BootstrapResponse> {
        return {
          buffers: [{ id: "buf_1", name: "scratch", position: "a0", updated_at_ms: 1 }],
          initial_buffer_id: "buf_1",
          blocks: [blk1],
          sync_status: {
            sync_state: "unconfigured",
            epoch: null,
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
          device_id: "dev_test",
          last_hlc: null,
        };
      },
      async listBlocks() {
        return [blk1];
      },
      async createBlock() {
        return blk1;
      },
      async patchBlock() {
        return blk1;
      },
      async resolveBlock() {
        return blk1;
      },
      async deleteBlock() {
        return { in_trash: true, shred_state: "scheduled", shred_not_before_ms: 1 };
      },
      async createBuffer(input) {
        return { id: "buf_2", name: input.name, position: "a1", updated_at_ms: 2 };
      },
      async renameBuffer(id, name) {
        return { id, name, position: "a0", updated_at_ms: 2 };
      },
      async deleteBuffer(id) {
        return { id, name: "scratch", position: "a0", updated_at_ms: 2 };
      },
      async listTrash() {
        return [];
      },
      async restoreTrash() {
        return blk1;
      },
      async formatSnippet(input) {
        return { formatted: input.content };
      },
      async syncNow() {
        return (await this.bootstrap()).sync_status;
      },
      async listPlugins() {
        return { plugins_dir: "/tmp/plugins", plugins: [calcPlugin], errors: [] };
      },
      invokePlugin: invokeSpy,
      connectWs() {
        return () => {};
      },
    };

    const app = new MyNoteApp(root, api);
    await app.start();
    await app.refreshPlugins();

    // Open Cmd+K via keyboard shortcut
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true }));
    expect(app.isCommandPaletteOpen()).toBe(true);
    assertDomClean(root);

    const gutterItem = root.querySelector<HTMLElement>('[data-testid="cmd-item-plugin-calc-inspector-eval-gutter"]');
    expect(gutterItem).not.toBeNull();
    gutterItem!.click();
    await new Promise((r) => setTimeout(r, 20));

    expect(invokeSpy).toHaveBeenCalledTimes(1);
    const pill = root.querySelector<HTMLElement>('[data-testid="cm-plugin-gutter-pill"]');
    expect(pill).not.toBeNull();
    expect(pill!.textContent).toBe("= 42 <script>x</script>");
    assertDomClean(root);

    app.destroy();
    root.remove();
  });

  it("manages installed plugins, docs, options/secrets, developer guide, and two-step uninstall via PluginsModal", async () => {
    const root = document.createElement("div");
    document.body.appendChild(root);

    const blkText: BlockDto = {
      id: "blk_t1",
      buffer_id: "buf_1",
      position: "a0",
      lang: "text",
      is_locked: false,
      has_unlocked_concurrent_version: false,
      public_hint: null,
      head_op_ids: ["op_1"],
      display_op_id: "op_1",
      has_conflict: false,
      content: "hello",
      versions: [
        {
          op_id: "op_1",
          hlc: "1-0-dev",
          device_id: "dev_test",
          actor: "human",
          is_display: true,
          is_locked: false,
          key_id: "key_1",
          content: "hello",
        },
      ],
      updated_at_ms: 1700000000000,
    };

    let installedPlugins: PluginSummaryDto[] = [
      {
        id: "json-inspect",
        name: "JSON Canonicalizer & Inspector",
        version: "0.1.0",
        description: "Canonicalize JSON and inspect key-value summaries.",
        runtime: "wasm",
        tier2_capable: true,
        wasm_size_bytes: 28_672,
        slots: ["transform", "inspector"],
        contributes: {
          transforms: [{ id: "canonicalize", title: "Canonicalize JSON", languages: ["json"] }],
          inspectors: [{ id: "summary", title: "Inspect JSON Summary", languages: ["json"] }],
        },
        options: [],
        status: "valid",
      },
      {
        id: "query-runner",
        name: "HTTP & SQL Query Runner",
        version: "0.1.0",
        description: "Execute read-only SQL and HTTP snippets locally.",
        runtime: "exec",
        tier2_capable: false,
        scopes: ["block:read", "network:http"],
        slots: ["command"],
        contributes: {
          commands: [{ id: "run-query", title: "Execute Query", languages: [] }],
        },
        options: [
          { key: "timeout_sec", kind: "number", label: "Timeout (s)", default: 10 },
          { key: "auth_header", kind: "secret", label: "Authorization Secret", description: "Stored in OS keychain." },
        ],
        configured_secrets: [],
        status: "valid",
      },
    ];

    let configuredSecrets: string[] = [];
    let savedTimeout = 10;
    const putOptionsSpy = vi.fn(async (_id: string, input: { values?: Record<string, unknown>; secrets?: Record<string, string>; unset?: readonly string[] }) => {
      if (input.values?.timeout_sec !== undefined) {
        savedTimeout = Number(input.values.timeout_sec);
      }
      if (input.secrets?.auth_header) {
        if (!configuredSecrets.includes("auth_header")) configuredSecrets.push("auth_header");
      }
      if (input.unset?.includes("auth_header")) {
        configuredSecrets = configuredSecrets.filter((k) => k !== "auth_header");
      }
      return {
        plugin_id: "query-runner",
        schema: installedPlugins[1]!.options,
        values: { timeout_sec: savedTimeout },
        effective_values: { timeout_sec: savedTimeout },
        configured_secrets: [...configuredSecrets],
      };
    });
    const uninstallSpy = vi.fn(async (id: string, opts?: { purge_config?: boolean }) => {
      installedPlugins = installedPlugins.filter((p) => p.id !== id);
      return { plugin_id: id, removed_dir: `/tmp/plugins/${id}`, purged_config: Boolean(opts?.purge_config) };
    });

    const api: LocalApiClient = {
      async bootstrap(): Promise<BootstrapResponse> {
        return {
          buffers: [{ id: "buf_1", name: "scratch", position: "a0", updated_at_ms: 1 }],
          initial_buffer_id: "buf_1",
          blocks: [blkText],
          sync_status: {
            sync_state: "synced",
            epoch: "e1",
            last_seq: 18,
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
          device_id: "dev_test",
          last_hlc: null,
        };
      },
      async listBlocks() { return [blkText]; },
      async createBlock() { return blkText; },
      async patchBlock() { return blkText; },
      async resolveBlock() { return blkText; },
      async deleteBlock() { return { in_trash: true, shred_state: "scheduled", shred_not_before_ms: 1 }; },
      async createBuffer(input) { return { id: "buf_2", name: input.name, position: "a1", updated_at_ms: 2 }; },
      async renameBuffer(id, name) { return { id, name, position: "a0", updated_at_ms: 2 }; },
      async deleteBuffer(id) { return { id, name: "scratch", position: "a0", updated_at_ms: 2 }; },
      async listTrash() { return []; },
      async restoreTrash() { return blkText; },
      async formatSnippet(input) { return { formatted: input.content }; },
      async syncNow() { return (await this.bootstrap()).sync_status; },
      async listPlugins() {
        return { plugins_dir: "/Users/test/.config/mynote/plugins", plugins: [...installedPlugins], errors: [] };
      },
      async getPluginOptions(id) {
        const p = installedPlugins.find((x) => x.id === id)!;
        return {
          plugin_id: id,
          schema: p.options,
          values: id === "query-runner" ? { timeout_sec: savedTimeout } : {},
          effective_values: id === "query-runner" ? { timeout_sec: savedTimeout } : {},
          configured_secrets: id === "query-runner" ? [...configuredSecrets] : [],
        };
      },
      putPluginOptions: putOptionsSpy,
      uninstallPlugin: uninstallSpy,
      connectWs() { return () => {}; },
    };

    const app = new MyNoteApp(root, api);
    await app.start();
    await app.refreshPlugins();

    // 1. In Cmd+K on a `text` block, language-specific `json-inspect` actions remain visible with clear `Requires json` hint
    app.openCommandPalette();
    const jsonCmdRow = root.querySelector<HTMLElement>('[data-testid="cmd-item-plugin-json-inspect-transform-canonicalize"]');
    expect(jsonCmdRow).not.toBeNull();
    expect(jsonCmdRow?.getAttribute("aria-disabled")).toBe("true");
    expect(jsonCmdRow?.textContent).toContain("Requires json");

    // 2. Open Plugins modal from Cmd+K header button
    root.querySelector<HTMLButtonElement>('[data-testid="cmd-open-plugins-btn"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    const dialog = root.querySelector<HTMLDialogElement>('[data-testid="plugins-modal"]')!;
    expect(dialog.open || dialog.hasAttribute("open")).toBe(true);
    expect(dialog.querySelector('[data-testid="plugins-dir-path"]')?.textContent).toBe("/Users/test/.config/mynote/plugins");
    expect(dialog.textContent).toContain("Canonicalize JSON and inspect key-value summaries.");
    assertDomClean(root);

    // 3. Select `query-runner`, configure number + secret option, verify zero secret echo
    dialog.querySelector<HTMLButtonElement>('[data-testid="plugin-item-query-runner"]')!.click();
    await new Promise((r) => setTimeout(r, 20));
    expect(dialog.textContent).toContain("block:read, network:http");

    const numInput = dialog.querySelector<HTMLInputElement>('[data-testid="plugin-opt-input-query-runner-timeout_sec"]')!;
    numInput.value = "25";
    numInput.dispatchEvent(new Event("input"));
    const secInput = dialog.querySelector<HTMLInputElement>('[data-testid="plugin-opt-input-query-runner-auth_header"]')!;
    secInput.value = "Bearer top-secret-xyz";
    secInput.dispatchEvent(new Event("input"));

    dialog.querySelector<HTMLButtonElement>('[data-testid="plugin-options-save-query-runner"]')!.click();
    await new Promise((r) => setTimeout(r, 25));
    expect(putOptionsSpy).toHaveBeenCalledWith("query-runner", {
      values: { timeout_sec: 25 },
      secrets: { auth_header: "Bearer top-secret-xyz" },
    });
    const refreshedSecInput = dialog.querySelector<HTMLInputElement>('[data-testid="plugin-opt-input-query-runner-auth_header"]')!;
    expect(refreshedSecInput.value).toBe("");
    expect(dialog.textContent).not.toContain("Bearer top-secret-xyz");
    expect(dialog.querySelector('[data-testid="plugin-secret-status-query-runner-auth_header"]')?.textContent).toContain("Stored");

    // 4. Switch to Developer Guide tab and back
    dialog.querySelector<HTMLButtonElement>('[data-testid="plugins-tab-guide"]')!.click();
    expect(dialog.querySelector('[data-testid="plugins-guide-content"]')?.textContent).toContain("mynote ext install");
    assertDomClean(root);
    dialog.querySelector<HTMLButtonElement>('[data-testid="plugins-tab-installed"]')!.click();

    // 5. Two-step uninstall with `--purge-config`
    dialog.querySelector<HTMLButtonElement>('[data-testid="plugin-uninstall-trigger-query-runner"]')!.click();
    const purgeChk = dialog.querySelector<HTMLInputElement>('[data-testid="plugin-uninstall-purge-query-runner"]')!;
    purgeChk.checked = true;
    purgeChk.dispatchEvent(new Event("change"));
    dialog.querySelector<HTMLButtonElement>('[data-testid="plugin-uninstall-confirm-query-runner"]')!.click();
    await new Promise((r) => setTimeout(r, 25));
    expect(uninstallSpy).toHaveBeenCalledWith("query-runner", { purge_config: true });
    expect(dialog.querySelector('[data-testid="plugin-item-query-runner"]')).toBeNull();
    assertDomClean(root);

    // 6. Switch to zh-CN: verify Chinese localized title/description, 3-step SVG/WAAPI storyboard, and 1-click Try Scenario
    setLocale("zh-CN");
    expect(dialog.textContent).toContain("JSON 规范化与结构检视");
    expect(dialog.textContent).toContain("工作流动态演示");
    expect(dialog.textContent).toContain("典型使用场景与一键体验");

    const storyboard = dialog.querySelector<HTMLElement>('[data-testid="plugin-storyboard-json-inspect"]')!;
    expect(storyboard).not.toBeNull();
    expect(storyboard.dataset.stage).toBe("0");
    dialog.querySelector<HTMLButtonElement>('[data-testid="storyboard-step-json-inspect-2"]')!.click();
    expect(storyboard.dataset.stage).toBe("2");
    expect(storyboard.dataset.playing).toBe("false");
    assertDomClean(root);

    // Verify all 10 official plugins exist in catalog with zh-CN descriptions, scenarios, and 3-stage storyboards
    for (const id of [
      "calc",
      "json-inspect",
      "dev-toolkit",
      "agent-board",
      "clip-inbox",
      "dead-drop",
      "html-capsule",
      "micro-handoff",
      "oplog-timeline",
      "query-runner",
    ]) {
      const meta = getOfficialPluginMeta(id);
      expect(meta, `missing catalog entry for ${id}`).not.toBeNull();
      expect(meta!.description["zh-CN"].length).toBeGreaterThan(20);
      expect(meta!.scenarios.length).toBeGreaterThanOrEqual(1);
      expect(meta!.storyboard.stages.length).toBe(3);
    }

    // Click "插入并试跑" on scenario 0 -> closes modal and inserts sample block
    dialog.querySelector<HTMLButtonElement>('[data-testid="plugin-try-scenario-json-inspect-0"]')!.click();
    await new Promise((r) => setTimeout(r, 25));
    expect(dialog.open || dialog.hasAttribute("open")).toBe(false);
    setLocale("en");

    app.destroy();
    root.remove();
  });

  it("groups block overflow plugin commands into a level-2 submenu with keyboard nav, viewport flip, and zero inline styles", async () => {
    setLocale("en");
    const root = document.createElement("div");
    document.body.appendChild(root);

    const blkCalc: BlockDto = {
      id: "blk_calc",
      buffer_id: "buf_1",
      position: "a0",
      lang: "calc",
      is_locked: false,
      has_unlocked_concurrent_version: false,
      public_hint: null,
      head_op_ids: ["op_1"],
      display_op_id: "op_1",
      has_conflict: false,
      content: "21 * 2",
      versions: [
        {
          op_id: "op_1",
          hlc: "1-0-dev",
          device_id: "dev_test",
          actor: "human",
          is_display: true,
          is_locked: false,
          key_id: "key_1",
          content: "21 * 2",
        },
      ],
      updated_at_ms: 1700000000000,
    };

    const blkLocked: BlockDto = {
      id: "blk_locked",
      buffer_id: "buf_1",
      position: "a1",
      lang: "calc",
      is_locked: true,
      has_unlocked_concurrent_version: false,
      public_hint: "vault-math",
      head_op_ids: ["op_2"],
      display_op_id: "op_2",
      has_conflict: false,
      content: null,
      versions: [
        {
          op_id: "op_2",
          hlc: "2-0-dev",
          device_id: "dev_test",
          actor: "human",
          is_display: true,
          is_locked: true,
          key_id: "key_2",
          content: null,
        },
      ],
      updated_at_ms: 1700000001000,
    };

    const plugins: PluginSummaryDto[] = [
      {
        id: "calc",
        name: "Inline Calculator",
        version: "0.1.0",
        runtime: "wasm",
        tier2_capable: true,
        slots: ["transform", "inspector"],
        contributes: {
          transforms: [{ id: "eval-replace", title: "Evaluate & Append Results", languages: ["calc", "text"] }],
          inspectors: [{ id: "eval-gutter", title: "Annotate Line Results", languages: ["calc", "text"] }],
        },
        options: [],
        status: "valid",
      },
      {
        id: "query-runner",
        name: "HTTP & SQL Query Runner",
        version: "0.1.0",
        runtime: "exec",
        tier2_capable: false,
        slots: ["command"],
        contributes: {
          commands: [{ id: "run-query", title: "Execute Query", languages: [] }],
        },
        options: [],
        status: "valid",
      },
    ];

    const invokeSpy = vi.fn(async () => ({
      plugin_id: "calc",
      slot: "inspector" as const,
      action: "eval-gutter",
      actor: "plugin:calc",
      result: {
        kind: "gutter" as const,
        annotations: [{ line: 1, text: "= 42", copy: "42" }],
      },
      receipt: null,
    }));

    const api: LocalApiClient = {
      async bootstrap(): Promise<BootstrapResponse> {
        return {
          buffers: [{ id: "buf_1", name: "scratch", position: "a0", updated_at_ms: 1 }],
          initial_buffer_id: "buf_1",
          blocks: [blkCalc, blkLocked],
          sync_status: {
            sync_state: "unconfigured",
            epoch: null,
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
          device_id: "dev_test",
          last_hlc: null,
        };
      },
      async listBlocks() { return [blkCalc, blkLocked]; },
      async createBlock() { return blkCalc; },
      async patchBlock() { return blkCalc; },
      async resolveBlock() { return blkCalc; },
      async deleteBlock() { return { in_trash: true, shred_state: "scheduled", shred_not_before_ms: 1 }; },
      async createBuffer(input) { return { id: "buf_2", name: input.name, position: "a1", updated_at_ms: 2 }; },
      async renameBuffer(id, name) { return { id, name, position: "a0", updated_at_ms: 2 }; },
      async deleteBuffer(id) { return { id, name: "scratch", position: "a0", updated_at_ms: 2 }; },
      async listTrash() { return []; },
      async restoreTrash() { return blkCalc; },
      async formatSnippet(input) { return { formatted: input.content }; },
      async syncNow() { return (await this.bootstrap()).sync_status; },
      async listPlugins() { return { plugins_dir: "/tmp/plugins", plugins, errors: [] }; },
      async getPluginOptions(id) {
        return { plugin_id: id, schema: [], values: {}, effective_values: {}, configured_secrets: [] };
      },
      invokePlugin: invokeSpy,
      connectWs() { return () => {}; },
    };

    const app = new MyNoteApp(root, api);
    await app.start();
    await app.refreshPlugins();

    try {
      const moreBtn = root.querySelector<HTMLButtonElement>('[data-testid="more-btn-blk_calc"]')!;
      expect(moreBtn).not.toBeNull();

      // 1. ArrowDown on moreBtn opens level-1 overflow and focuses the single Plugins submenu trigger
      moreBtn.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
      expect(moreBtn.getAttribute("aria-expanded")).toBe("true");

      const calcCard = root.querySelector<HTMLElement>('[data-block-id="blk_calc"]')!;
      const level1MenuList = calcCard.querySelector<HTMLElement>(".block-overflow-popover > .menu-list")!;
      const directPluginItemsAtLevel1 = Array.from(
        level1MenuList.querySelectorAll<HTMLElement>(".plugin-menu-item"),
      ).filter((el) => el.closest(".menu-list") === level1MenuList);
      expect(directPluginItemsAtLevel1).toHaveLength(0);

      const submenuTrigger = calcCard.querySelector<HTMLButtonElement>('[data-testid="plugins-submenu-btn-blk_calc"]')!;
      const submenu = calcCard.querySelector<HTMLElement>('[data-testid="plugins-submenu-blk_calc"]')!;
      expect(submenuTrigger).not.toBeNull();
      expect(submenu).not.toBeNull();
      expect(document.activeElement).toBe(submenuTrigger);
      expect(submenuTrigger.getAttribute("aria-haspopup")).toBe("menu");
      expect(submenuTrigger.getAttribute("aria-expanded")).toBe("false");
      expect(submenuTrigger.title).toBe("Plugin commands & settings");
      expect(submenuTrigger.querySelector(".menu-item-label")?.textContent).toBe("Plugins");
      expect(submenuTrigger.querySelector(".menu-item-meta")?.textContent).toBe("3");
      expect(submenu.classList.contains("is-open")).toBe(false);

      // 2. Hover (`pointerenter`) opens submenu and measures default `end`/`down` placement
      submenuTrigger.parentElement!.dispatchEvent(new Event("pointerenter"));
      expect(submenu.classList.contains("is-open")).toBe(true);
      expect(submenuTrigger.getAttribute("aria-expanded")).toBe("true");
      expect(submenu.dataset.side).toBe("end");
      expect(submenu.dataset.vside).toBe("down");
      assertDomClean(root);

      // Hovering a sibling level-1 item closes the submenu immediately
      const historyBtn = calcCard.querySelector<HTMLButtonElement>('[data-testid="history-btn-blk_calc"]')!;
      historyBtn.dispatchEvent(new Event("pointerover", { bubbles: true }));
      expect(submenu.classList.contains("is-open")).toBe(false);
      expect(submenuTrigger.getAttribute("aria-expanded")).toBe("false");

      // 3. Viewport flip: near right & bottom edge flips to `data-side="start"` and `data-vside="up"` with zero inline styles
      const origInnerWidth = window.innerWidth;
      const origInnerHeight = window.innerHeight;
      Object.defineProperty(window, "innerWidth", { configurable: true, value: 1024 });
      Object.defineProperty(window, "innerHeight", { configurable: true, value: 700 });
      const anchorEl = submenuTrigger.closest(".menu-submenu-anchor") as HTMLElement;
      const anchorRectSpy = vi.spyOn(anchorEl, "getBoundingClientRect").mockReturnValue({
        x: 860,
        y: 610,
        left: 860,
        right: 1000,
        top: 610,
        bottom: 642,
        width: 140,
        height: 32,
        toJSON: () => ({}),
      } as DOMRect);
      const subRectSpy = vi.spyOn(submenu, "getBoundingClientRect").mockReturnValue({
        x: 1004,
        y: 606,
        left: 1004,
        right: 1234,
        top: 606,
        bottom: 786,
        width: 230,
        height: 180,
        toJSON: () => ({}),
      } as DOMRect);

      submenuTrigger.click();
      expect(submenu.classList.contains("is-open")).toBe(true);
      expect(submenu.dataset.side).toBe("start");
      expect(submenu.dataset.vside).toBe("up");
      assertDomClean(root);

      anchorRectSpy.mockRestore();
      subRectSpy.mockRestore();
      Object.defineProperty(window, "innerWidth", { configurable: true, value: origInnerWidth });
      Object.defineProperty(window, "innerHeight", { configurable: true, value: origInnerHeight });

      // 4. Keyboard navigation inside submenu (`ArrowRight`, `ArrowDown`, `ArrowUp`, `ArrowLeft`, `Escape`)
      submenuTrigger.focus();
      submenuTrigger.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
      expect(submenu.classList.contains("is-open")).toBe(false);

      submenuTrigger.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
      expect(submenu.classList.contains("is-open")).toBe(true);
      const replaceBtn = submenu.querySelector<HTMLButtonElement>(
        '[data-testid="plugin-action-calc-transform-eval-replace"]',
      )!;
      const gutterBtn = submenu.querySelector<HTMLButtonElement>(
        '[data-testid="plugin-action-calc-inspector-eval-gutter"]',
      )!;
      const queryBtn = submenu.querySelector<HTMLButtonElement>(
        '[data-testid="plugin-action-query-runner-command-run-query"]',
      )!;
      const manageBtn = submenu.querySelector<HTMLButtonElement>('[data-testid="manage-plugins-blk_calc"]')!;
      expect(document.activeElement).toBe(replaceBtn);

      replaceBtn.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
      expect(document.activeElement).toBe(gutterBtn);
      gutterBtn.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }));
      expect(document.activeElement).toBe(replaceBtn);
      replaceBtn.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
      expect(document.activeElement).toBe(manageBtn);
      manageBtn.dispatchEvent(new KeyboardEvent("keydown", { key: "Home", bubbles: true }));
      expect(document.activeElement).toBe(replaceBtn);
      expect(queryBtn.disabled).toBe(false);

      // ArrowLeft closes ONLY submenu and restores focus to trigger while keeping level-1 menu open
      replaceBtn.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
      expect(submenu.classList.contains("is-open")).toBe(false);
      expect(submenuTrigger.getAttribute("aria-expanded")).toBe("false");
      expect(document.activeElement).toBe(submenuTrigger);
      expect(moreBtn.getAttribute("aria-expanded")).toBe("true");

      // Reopen via Enter, then Escape closes ONLY submenu first; second Escape closes level-1 overflow
      submenuTrigger.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
      expect(submenu.classList.contains("is-open")).toBe(true);
      expect(document.activeElement).toBe(replaceBtn);

      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      expect(submenu.classList.contains("is-open")).toBe(false);
      expect(document.activeElement).toBe(submenuTrigger);
      expect(moreBtn.getAttribute("aria-expanded")).toBe("true");

      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
      expect(moreBtn.getAttribute("aria-expanded")).toBe("false");
      expect(document.activeElement).toBe(moreBtn);

      // 5. Invoke plugin action (`eval-gutter`), then verify `clear-gutter` and `manage-plugins` inside submenu
      moreBtn.click();
      const subTrig2 = calcCard.querySelector<HTMLButtonElement>('[data-testid="plugins-submenu-btn-blk_calc"]')!;
      subTrig2.click();
      calcCard.querySelector<HTMLButtonElement>('[data-testid="plugin-action-calc-inspector-eval-gutter"]')!.click();
      await new Promise((r) => setTimeout(r, 25));
      expect(invokeSpy).toHaveBeenCalledTimes(1);
      expect(calcCard.querySelector('[data-testid="cm-plugin-gutter-pill"]')?.textContent).toBe("= 42");
      expect(moreBtn.getAttribute("aria-expanded")).toBe("false");

      // Reopen in zh-CN: verify localized submenu, clear-gutter, and DOM cleanliness
      setLocale("zh-CN");
      moreBtn.click();
      const subTrigZh = calcCard.querySelector<HTMLButtonElement>('[data-testid="plugins-submenu-btn-blk_calc"]')!;
      expect(subTrigZh.querySelector(".menu-item-label")?.textContent).toBe("插件");
      expect(subTrigZh.title).toBe("插件命令与管理");
      subTrigZh.click();
      const clearGutterBtn = calcCard.querySelector<HTMLButtonElement>('[data-testid="clear-gutter-blk_calc"]')!;
      expect(clearGutterBtn).not.toBeNull();
      expect(clearGutterBtn.textContent).toContain("清除行尾标注");
      assertDomClean(root);
      clearGutterBtn.click();
      expect(calcCard.querySelector('[data-testid="cm-plugin-gutter-pill"]')).toBeNull();

      // 6. Locked block preserves `disabled` + `disabledReason` `title` on incompatible actions & opens PluginsModal
      setLocale("en");
      const lockedMoreBtn = root.querySelector<HTMLButtonElement>('[data-testid="more-btn-blk_locked"]')!;
      const lockedCard = root.querySelector<HTMLElement>('[data-block-id="blk_locked"]')!;
      lockedMoreBtn.click();
      const lockedSubTrig = lockedCard.querySelector<HTMLButtonElement>(
        '[data-testid="plugins-submenu-btn-blk_locked"]',
      )!;
      lockedSubTrig.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
      const lockedCalcAction = lockedCard.querySelector<HTMLButtonElement>(
        '[data-testid="plugin-action-calc-inspector-eval-gutter"]',
      )!;
      const lockedExecAction = lockedCard.querySelector<HTMLButtonElement>(
        '[data-testid="plugin-action-query-runner-command-run-query"]',
      )!;
      const lockedManageBtn = lockedCard.querySelector<HTMLButtonElement>(
        '[data-testid="manage-plugins-blk_locked"]',
      )!;
      expect(lockedCalcAction.disabled).toBe(true);
      expect(lockedCalcAction.title).toBe("Unlock Vault first");
      expect(lockedExecAction.disabled).toBe(true);
      expect(lockedExecAction.title).toBe("Unavailable on Vault blocks");
      // ArrowRight skips disabled plugin buttons and focuses the enabled Manage Plugins item
      expect(document.activeElement).toBe(lockedManageBtn);
      assertDomClean(root);

      lockedManageBtn.click();
      await new Promise((r) => setTimeout(r, 20));
      const pluginsDialog = root.querySelector<HTMLDialogElement>('[data-testid="plugins-modal"]')!;
      expect(pluginsDialog.open || pluginsDialog.hasAttribute("open")).toBe(true);
      assertDomClean(root);
    } finally {
      setLocale("en");
      app.destroy();
      root.remove();
    }
  });

  it("deduplicates cross-slot plugin actions, groups by plugin with scroll/footer layout, and handles narrow fallback & safe-triangle hover", async () => {
    setLocale("zh-CN");
    const root = document.createElement("div");
    document.body.appendChild(root);

    const blkText: BlockDto = {
      id: "blk_dev",
      buffer_id: "buf_1",
      position: "a0",
      lang: "text",
      is_locked: false,
      has_unlocked_concurrent_version: false,
      public_hint: null,
      head_op_ids: ["op_dev_1"],
      display_op_id: "op_dev_1",
      has_conflict: false,
      content: "hello",
      versions: [
        {
          op_id: "op_dev_1",
          hlc: "1-0-dev",
          device_id: "dev_test",
          actor: "human",
          is_display: true,
          is_locked: false,
          key_id: "key_dev_1",
          content: "hello",
        },
      ],
      updated_at_ms: 1700000000000,
    };

    const plugins: PluginSummaryDto[] = [
      {
        id: "dev-toolkit",
        name: "Developer Diagnostics & Codec Toolkit",
        version: "0.1.0",
        runtime: "wasm",
        tier2_capable: true,
        slots: ["transform", "command", "inspector"],
        contributes: {
          transforms: [
            { id: "base64-encode", title: "Base64 Encode", languages: ["text", "json"] },
            { id: "url-encode", title: "URL Percent-Encode", languages: ["text"] },
          ],
          commands: [
            { id: "base64-encode", title: "Base64 Encode", languages: ["text", "json"] },
            { id: "url-encode", title: "URL Percent-Encode", languages: ["text"] },
            { id: "semantic-diff", title: "Semantic Diff", languages: ["text", "json"] },
            { id: "inspect-tokens", title: "Inspect Tokens", languages: ["text", "json"] },
          ],
          inspectors: [
            { id: "semantic-diff", title: "Semantic Diff", languages: ["text", "json"] },
            { id: "inspect-tokens", title: "Inspect Tokens", languages: ["text", "json"] },
            { id: "inline-hints", title: "Inline Hints", languages: ["text", "json"] },
          ],
        },
        options: [],
        status: "valid",
      },
      {
        id: "html-capsule",
        name: "Offline HTML Brief & Encrypted Capsule",
        version: "0.1.0",
        runtime: "exec",
        tier2_capable: false,
        slots: ["command"],
        contributes: {
          commands: [
            { id: "export-html", title: "Export Self-Contained Offline HTML", languages: ["text", "markdown"] },
          ],
        },
        options: [],
        status: "valid",
      },
    ];

    const api: LocalApiClient = {
      async bootstrap(): Promise<BootstrapResponse> {
        return {
          buffers: [{ id: "buf_1", name: "scratch", position: "a0", updated_at_ms: 1 }],
          initial_buffer_id: "buf_1",
          blocks: [blkText],
          sync_status: {
            sync_state: "unconfigured",
            epoch: null,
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
          device_id: "dev_test",
          last_hlc: null,
        };
      },
      async listBlocks() { return [blkText]; },
      async createBlock() { return blkText; },
      async patchBlock() { return blkText; },
      async resolveBlock() { return blkText; },
      async deleteBlock() { return { in_trash: true, shred_state: "scheduled", shred_not_before_ms: 1 }; },
      async createBuffer(input) { return { id: "buf_2", name: input.name, position: "a1", updated_at_ms: 2 }; },
      async renameBuffer(id, name) { return { id, name, position: "a0", updated_at_ms: 2 }; },
      async deleteBuffer(id) { return { id, name: "scratch", position: "a0", updated_at_ms: 2 }; },
      async listTrash() { return []; },
      async restoreTrash() { return blkText; },
      async formatSnippet(input) { return { formatted: input.content }; },
      async syncNow() { return (await this.bootstrap()).sync_status; },
      async listPlugins() { return { plugins_dir: "/tmp/plugins", plugins, errors: [] }; },
      async getPluginOptions(id) {
        return { plugin_id: id, schema: [], values: {}, effective_values: {}, configured_secrets: [] };
      },
      connectWs() { return () => {}; },
    };

    const app = new MyNoteApp(root, api);
    await app.start();
    await app.refreshPlugins();

    try {
      const moreBtn = root.querySelector<HTMLButtonElement>('[data-testid="more-btn-blk_dev"]')!;
      moreBtn.click();

      const card = root.querySelector<HTMLElement>('[data-block-id="blk_dev"]')!;
      const trigger = card.querySelector<HTMLButtonElement>('[data-testid="plugins-submenu-btn-blk_dev"]')!;
      const submenu = card.querySelector<HTMLElement>('[data-testid="plugins-submenu-blk_dev"]')!;

      // 5 unique actions from dev-toolkit (4 duplicates across transform/command/inspector collapsed) + 1 from html-capsule = 6
      expect(trigger.querySelector(".menu-item-meta")?.textContent).toBe("6");

      const scrollWrap = submenu.querySelector<HTMLElement>(".block-plugins-submenu-scroll")!;
      const footerWrap = submenu.querySelector<HTMLElement>(".block-plugins-submenu-footer")!;
      expect(scrollWrap).not.toBeNull();
      expect(footerWrap).not.toBeNull();
      expect(footerWrap.querySelector('[data-testid="manage-plugins-blk_dev"]')).not.toBeNull();

      // Grouped by plugin with section headers instead of per-row repeated plugin names
      const groups = Array.from(scrollWrap.querySelectorAll<HTMLElement>('.menu-group[role="group"]'));
      expect(groups).toHaveLength(2);
      expect(groups[0]?.dataset.pluginId).toBe("dev-toolkit");
      expect(groups[0]?.querySelector(".menu-group-label")?.textContent).toBe("研发排障与编解码工作台");
      expect(groups[1]?.dataset.pluginId).toBe("html-capsule");
      expect(groups[1]?.querySelector(".menu-group-label")?.textContent).toBe("离线单文件简报与加密密囊");

      const devButtons = Array.from(groups[0]!.querySelectorAll<HTMLButtonElement>(".plugin-menu-item"));
      expect(devButtons.map((b) => b.dataset.testid)).toEqual([
        "plugin-action-dev-toolkit-transform-base64-encode",
        "plugin-action-dev-toolkit-transform-url-encode",
        "plugin-action-dev-toolkit-inspector-semantic-diff",
        "plugin-action-dev-toolkit-inspector-inspect-tokens",
        "plugin-action-dev-toolkit-inspector-inline-hints",
      ]);
      // Action rows no longer carry redundant `.menu-item-meta` plugin names
      expect(scrollWrap.querySelectorAll(".plugin-menu-item .menu-item-meta")).toHaveLength(0);

      // Narrow viewport where neither left nor right side fits falls back to `data-side="below"`
      const origW = window.innerWidth;
      const origH = window.innerHeight;
      Object.defineProperty(window, "innerWidth", { configurable: true, value: 480 });
      Object.defineProperty(window, "innerHeight", { configurable: true, value: 700 });
      const anchorEl = trigger.closest(".menu-submenu-anchor") as HTMLElement;
      const anchorSpy = vi.spyOn(anchorEl, "getBoundingClientRect").mockReturnValue({
        x: 160, y: 100, left: 160, right: 320, top: 100, bottom: 132, width: 160, height: 32,
        toJSON: () => ({}),
      } as DOMRect);
      const subSpy = vi.spyOn(submenu, "getBoundingClientRect").mockReturnValue({
        x: 324, y: 96, left: 324, right: 644, top: 96, bottom: 456, width: 320, height: 360,
        toJSON: () => ({}),
      } as DOMRect);

      trigger.click();
      expect(submenu.classList.contains("is-open")).toBe(true);
      expect(submenu.dataset.side).toBe("below");
      assertDomClean(root);

      // Safe-triangle check: diagonal move toward right submenu defers close; vertical move closes immediately
      Object.defineProperty(window, "innerWidth", { configurable: true, value: 1200 });
      anchorSpy.mockReturnValue({
        x: 40, y: 80, left: 40, right: 200, top: 80, bottom: 112, width: 160, height: 32,
        toJSON: () => ({}),
      } as DOMRect);
      subSpy.mockReturnValue({
        x: 204, y: 76, left: 204, right: 524, top: 76, bottom: 436, width: 320, height: 360,
        toJSON: () => ({}),
      } as DOMRect);
      anchorEl.dispatchEvent(new Event("pointerenter"));
      expect(submenu.dataset.side).toBe("end");

      anchorEl.dispatchEvent(new MouseEvent("pointermove", { clientX: 150, clientY: 96, bubbles: true }));
      // Browser fires `pointerleave` with destination coords just before sibling `pointerover`
      anchorEl.dispatchEvent(new MouseEvent("pointerleave", { clientX: 175, clientY: 130, bubbles: false }));
      const historyBtn = card.querySelector<HTMLButtonElement>('[data-testid="history-btn-blk_dev"]')!;
      // Moving diagonally down-right toward submenu keeps it open briefly
      historyBtn.dispatchEvent(new MouseEvent("pointerover", { clientX: 175, clientY: 130, bubbles: true }));
      expect(submenu.classList.contains("is-open")).toBe(true);
      // Moving straight down (not toward submenu) closes immediately
      historyBtn.dispatchEvent(new MouseEvent("pointerover", { clientX: 145, clientY: 135, bubbles: true }));
      expect(submenu.classList.contains("is-open")).toBe(false);

      anchorSpy.mockRestore();
      subSpy.mockRestore();
      Object.defineProperty(window, "innerWidth", { configurable: true, value: origW });
      Object.defineProperty(window, "innerHeight", { configurable: true, value: origH });
    } finally {
      setLocale("en");
      app.destroy();
      root.remove();
    }
  });
});
