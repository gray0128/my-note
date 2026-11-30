import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocalApiError, type LocalApiClient } from "../src/api";
import { MyNoteApp } from "../src/app";
import {
  applyMoveTargetOrder,
  computeMoveTarget,
  matchBufferName,
  splitHighlightSegments,
} from "../src/components/bufferMatch";
import { setLocale } from "../src/i18n";
import { MobilePwaApp } from "../src/pwa/pwaApp";
import type { BlockDto, BootstrapResponse, BufferDto, SyncStatusDto } from "../src/types";

function makeSyncStatus(): SyncStatusDto {
  return {
    sync_state: "synced",
    epoch: "ep1",
    last_seq: 10,
    pending_ops: 0,
    blocked_ops: 0,
    clock_skew_ms: 0,
    key_self_check: { ok: true, last_run_ms: Date.now(), blocks_missing_key: 0 },
    trash: { count: 0, pending_confirm_count: 0, next_shred_ms: null },
    recovery_drill_due: false,
    last_recovery_drill_ms: null,
    last_local_backup_ms: null,
  };
}

function makeBlock(id: string, bufferId: string, content: string): BlockDto {
  return {
    id,
    buffer_id: bufferId,
    position: "a0",
    lang: "text",
    is_locked: false,
    has_unlocked_concurrent_version: false,
    public_hint: null,
    head_op_ids: [`op_${id}`],
    display_op_id: `op_${id}`,
    has_conflict: false,
    content,
    versions: [
      {
        op_id: `op_${id}`,
        hlc: "0001",
        device_id: "dev_test0001",
        actor: "human",
        is_display: true,
        is_locked: false,
        key_id: "k1",
        content,
      },
    ],
    updated_at_ms: Date.now(),
  };
}

function positionBetween(prevPos: string | null, nextPos: string | null): string {
  // Simple deterministic sortable key generator for tests
  const lo = prevPos ? Number.parseFloat(prevPos) : 0;
  const hi = nextPos ? Number.parseFloat(nextPos) : lo + 100;
  const mid = (lo + hi) / 2;
  return mid.toFixed(6).padStart(12, "0");
}

function createDesktopTestHarness(
  initialBuffers: BufferDto[],
  blocksByBuffer: Record<string, BlockDto[]> = {},
  opts?: { failMove?: boolean },
) {
  let buffers = initialBuffers.map((b) => ({ ...b }));
  const blocksMap = new Map<string, BlockDto[]>();
  for (const b of buffers) {
    blocksMap.set(b.id, [...(blocksByBuffer[b.id] ?? [makeBlock(`blk_${b.id}_1`, b.id, `hello ${b.name}`)])]);
  }

  const moveCalls: Array<{ id: string; input: { after_id?: string; before_id?: string } }> = [];
  const renameCalls: Array<{ id: string; name: string }> = [];
  const deleteCalls: string[] = [];
  const createCalls: string[] = [];

  const sortBuffers = () => {
    buffers.sort((a, b) => (a.position < b.position ? -1 : a.position > b.position ? 1 : a.id.localeCompare(b.id)));
  };
  sortBuffers();

  const api: LocalApiClient = {
    async bootstrap(): Promise<BootstrapResponse> {
      const firstId = buffers[0]?.id ?? null;
      return {
        buffers: buffers.map((b) => ({ ...b })),
        initial_buffer_id: firstId,
        blocks: firstId ? [...(blocksMap.get(firstId) ?? [])] : [],
        sync_status: makeSyncStatus(),
        vault_header: null,
        trash_count: 0,
        device_id: "dev_test0001",
        last_hlc: null,
      };
    },
    async listBlocks(bufferId: string): Promise<BlockDto[]> {
      return [...(blocksMap.get(bufferId) ?? [])];
    },
    async createBlock(input) {
      const blk = makeBlock(`blk_new_${Date.now()}`, input.buffer_id, input.content ?? "");
      const arr = blocksMap.get(input.buffer_id) ?? [];
      arr.push(blk);
      blocksMap.set(input.buffer_id, arr);
      return blk;
    },
    async patchBlock(id) {
      for (const arr of blocksMap.values()) {
        const hit = arr.find((b) => b.id === id);
        if (hit) return hit;
      }
      throw new Error("block not found");
    },
    async resolveBlock(id) {
      for (const arr of blocksMap.values()) {
        const hit = arr.find((b) => b.id === id);
        if (hit) return hit;
      }
      throw new Error("block not found");
    },
    async deleteBlock() {
      return { in_trash: true, shred_state: "scheduled", shred_not_before_ms: null };
    },
    async createBuffer(input) {
      createCalls.push(input.name);
      const last = buffers[buffers.length - 1];
      const created: BufferDto = {
        id: `buf_created_${createCalls.length}`,
        name: input.name,
        position: positionBetween(last?.position ?? null, null),
        updated_at_ms: Date.now(),
        block_count: 0,
      };
      buffers.push(created);
      blocksMap.set(created.id, []);
      sortBuffers();
      return { ...created };
    },
    async renameBuffer(id, name) {
      renameCalls.push({ id, name });
      const target = buffers.find((b) => b.id === id);
      if (!target) throw new LocalApiError(404, { code: "NOT_FOUND", message: "buffer not found" });
      target.name = name;
      target.updated_at_ms = Date.now();
      return { ...target };
    },
    async moveBuffer(id, input) {
      moveCalls.push({ id, input });
      if (opts?.failMove) {
        throw new LocalApiError(500, { code: "MOVE_FAILED", message: "simulated move failure" });
      }
      const target = buffers.find((b) => b.id === id);
      if (!target) throw new LocalApiError(404, { code: "NOT_FOUND", message: "buffer not found" });
      const others = buffers.filter((b) => b.id !== id);
      let prevPos: string | null = null;
      let nextPos: string | null = null;
      if (input.before_id) {
        const idx = others.findIndex((b) => b.id === input.before_id);
        prevPos = idx > 0 ? others[idx - 1]!.position : null;
        nextPos = others[idx]?.position ?? null;
      } else if (input.after_id) {
        const idx = others.findIndex((b) => b.id === input.after_id);
        prevPos = others[idx]?.position ?? null;
        nextPos = idx >= 0 && idx + 1 < others.length ? others[idx + 1]!.position : null;
      }
      target.position = positionBetween(prevPos, nextPos);
      target.updated_at_ms = Date.now();
      sortBuffers();
      return { ...target };
    },
    async deleteBuffer(id) {
      deleteCalls.push(id);
      if (buffers.length <= 1) {
        throw new LocalApiError(400, { code: "INVALID_ARGUMENT", message: "cannot delete last buffer" });
      }
      const target = buffers.find((b) => b.id === id);
      if (!target) throw new LocalApiError(404, { code: "NOT_FOUND", message: "buffer not found" });
      buffers = buffers.filter((b) => b.id !== id);
      blocksMap.delete(id);
      return { ...target };
    },
    async listTrash() {
      return [];
    },
    async restoreTrash() {
      throw new Error("unused");
    },
    async formatSnippet(input) {
      return { formatted: input.content };
    },
    async syncNow() {
      return makeSyncStatus();
    },
    connectWs() {
      return () => {};
    },
  };

  return { api, moveCalls, renameCalls, deleteCalls, createCalls, getBuffers: () => buffers };
}

function flush(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 25));
}

function makeDragEvent(type: string, bufferId?: string, coords?: { clientX?: number; clientY?: number }): Event {
  const ev = new Event(type, { bubbles: true, cancelable: true });
  let stored = bufferId ?? "";
  Object.defineProperty(ev, "dataTransfer", {
    value: {
      setData: vi.fn((_fmt: string, val: string) => {
        stored = val;
      }),
      getData: vi.fn(() => stored),
      effectAllowed: "move",
      dropEffect: "move",
    },
  });
  Object.defineProperty(ev, "clientX", { value: coords?.clientX ?? 0 });
  Object.defineProperty(ev, "clientY", { value: coords?.clientY ?? 0 });
  return ev;
}

describe("Issue #125 — Pure Buffer Match & Reorder Helpers", () => {
  it("ranks exact > prefix > word-boundary > substring > fuzzy subsequence and merges ranges", () => {
    expect(matchBufferName("work", "")).toEqual({ score: 0, ranges: [] });
    expect(matchBufferName("work", "   ")).toEqual({ score: 0, ranges: [] });
    expect(matchBufferName("work", "xyz")).toBeNull();

    const exact = matchBufferName("ops", "OPS");
    const prefix = matchBufferName("ops-notes", "ops");
    const wordBoundary = matchBufferName("prod-ops-log", "ops");
    const substring = matchBufferName("devops", "ops");
    const fuzzy = matchBufferName("on-prem-scripts", "ops");

    expect(exact).not.toBeNull();
    expect(prefix).not.toBeNull();
    expect(wordBoundary).not.toBeNull();
    expect(substring).not.toBeNull();
    expect(fuzzy).not.toBeNull();

    expect(exact!.score).toBeGreaterThan(prefix!.score);
    expect(prefix!.score).toBeGreaterThan(wordBoundary!.score);
    expect(wordBoundary!.score).toBeGreaterThan(substring!.score);
    expect(substring!.score).toBeGreaterThan(fuzzy!.score);

    expect(exact!.ranges).toEqual([[0, 3]]);
    expect(prefix!.ranges).toEqual([[0, 3]]);
    expect(wordBoundary!.ranges).toEqual([[5, 8]]);
    expect(substring!.ranges).toEqual([[3, 6]]);
    expect(fuzzy!.ranges).toEqual([
      [0, 1],
      [3, 4],
      [8, 9],
    ]);

    const segs = splitHighlightSegments("on-prem-scripts", fuzzy!.ranges);
    expect(segs.map((s) => s.text).join("")).toBe("on-prem-scripts");
    expect(segs.filter((s) => s.highlighted).map((s) => s.text)).toEqual(["o", "p", "s"]);
  });

  it("computes exact before_id / after_id targets for every move transition and rejects no-ops", () => {
    const bufs: BufferDto[] = [
      { id: "a", name: "Alpha", position: "00010", updated_at_ms: 1 },
      { id: "b", name: "Beta", position: "00020", updated_at_ms: 1 },
      { id: "c", name: "Gamma", position: "00030", updated_at_ms: 1 },
      { id: "d", name: "Delta", position: "00040", updated_at_ms: 1 },
    ];

    expect(computeMoveTarget(bufs, "missing", 0)).toBeNull();
    expect(computeMoveTarget([bufs[0]!], "a", 0)).toBeNull();

    // Every (movingId, targetIndex) pair either returns null (same position) or yields exact target order
    for (let srcIdx = 0; srcIdx < bufs.length; srcIdx++) {
      const moving = bufs[srcIdx]!;
      for (let dstIdx = 0; dstIdx < bufs.length; dstIdx++) {
        const target = computeMoveTarget(bufs, moving.id, dstIdx);
        if (srcIdx === dstIdx) {
          expect(target).toBeNull();
          continue;
        }
        expect(target).not.toBeNull();
        const reordered = applyMoveTargetOrder(bufs, moving.id, target!);
        const expected = [...bufs.filter((x) => x.id !== moving.id)];
        expected.splice(dstIdx, 0, moving);
        expect(reordered.map((x) => x.id)).toEqual(expected.map((x) => x.id));
      }
    }

    // Explicit edge checks
    expect(computeMoveTarget(bufs, "d", 0)).toEqual({ before_id: "a" });
    expect(computeMoveTarget(bufs, "a", 3)).toEqual({ after_id: "d" });
    expect(computeMoveTarget(bufs, "c", 1)).toEqual({ before_id: "b" });
    expect(computeMoveTarget(bufs, "b", 2)).toEqual({ after_id: "c" });
    expect(computeMoveTarget(bufs, "a", -1)).toBeNull();
    expect(computeMoveTarget(bufs, "d", 99)).toBeNull();
  });
});

describe("Issue #125 — Desktop Buffer Tabs, Switcher, Safe Delete & Command Palette", () => {
  let root: HTMLElement;

  beforeEach(() => {
    setLocale("en");
    document.body.innerHTML = '<div id="app" class="app-shell"></div>';
    root = document.getElementById("app")!;
  });

  afterEach(() => {
    vi.restoreAllMocks();
    document.body.innerHTML = "";
  });

  it("preserves exact .buf-tab textContent, manages overflow scroll chevrons/wheel, supports drag reorder & rollback, and context menu", async () => {
    const initial: BufferDto[] = [
      { id: "b1", name: "scratch", position: "00010.000000", updated_at_ms: 1, block_count: 2 },
      { id: "b2", name: "work-notes", position: "00020.000000", updated_at_ms: 2, block_count: 1 },
      { id: "b3", name: "sprint-log", position: "00030.000000", updated_at_ms: 3, block_count: 4 },
      { id: "b4", name: "infra", position: "00040.000000", updated_at_ms: 4, block_count: 0 },
      { id: "b5", name: "personal", position: "00050.000000", updated_at_ms: 5, block_count: 3 },
      { id: "b6", name: "reading", position: "00060.000000", updated_at_ms: 6, block_count: 1 },
    ];
    const harness = createDesktopTestHarness(initial);
    const app = new MyNoteApp(root, harness.api);
    await app.start();

    // 1. Exact `.buf-tab` textContent invariant (no counts/symbols inside `.buf-tab`)
    const tabTexts = [...root.querySelectorAll<HTMLElement>(".buf-tab")].map((el) => el.textContent);
    expect(tabTexts).toEqual(["scratch", "work-notes", "sprint-log", "infra", "personal", "reading"]);

    // Count badge shown on switcher button when >= 6 notebooks, while keeping 2 kbd keycaps
    const countBadge = root.querySelector<HTMLElement>('[data-testid="buffers-count-badge"]')!;
    expect(countBadge.classList.contains("hidden")).toBe(false);
    expect(countBadge.textContent).toBe("6");
    expect(root.querySelectorAll('[data-testid="buffers-btn"] .kbd-group .kbd').length).toBe(2);

    // 2. Overflow chevrons + mouse-wheel horizontal scroll + fallback edge classes
    const nav = root.querySelector<HTMLElement>("nav.buffer-tabs")!;
    const prevBtn = root.querySelector<HTMLButtonElement>('[data-testid="buf-tabs-scroll-prev"]')!;
    const nextBtn = root.querySelector<HTMLButtonElement>('[data-testid="buf-tabs-scroll-next"]')!;
    let mockScrollLeft = 0;
    Object.defineProperty(nav, "scrollWidth", { configurable: true, value: 900 });
    Object.defineProperty(nav, "clientWidth", { configurable: true, value: 300 });
    Object.defineProperty(nav, "scrollLeft", {
      configurable: true,
      get: () => mockScrollLeft,
      set: (v: number) => {
        mockScrollLeft = Math.max(0, Math.min(600, v));
      },
    });
    nav.dispatchEvent(new Event("scroll"));
    expect(prevBtn.hidden).toBe(true);
    expect(nextBtn.hidden).toBe(false);

    // Vertical wheel scrolls tabs horizontally
    const wheelEv = new WheelEvent("wheel", { deltaY: 120, deltaX: 0, cancelable: true });
    nav.dispatchEvent(wheelEv);
    expect(wheelEv.defaultPrevented).toBe(true);
    expect(mockScrollLeft).toBe(120);
    expect(prevBtn.hidden).toBe(false);
    expect(nextBtn.hidden).toBe(false);

    // 3. Drag-and-drop tab reordering: drag `b3` (sprint-log) before `b1` (scratch)
    const tabB3 = root.querySelector<HTMLButtonElement>('.buf-tab[data-buffer-id="b3"]')!;
    const tabB1 = root.querySelector<HTMLButtonElement>('.buf-tab[data-buffer-id="b1"]')!;
    tabB3.dispatchEvent(makeDragEvent("dragstart", "b3"));
    tabB1.dispatchEvent(makeDragEvent("dragover", "b3"));
    tabB1.dispatchEvent(makeDragEvent("drop", "b3"));
    tabB3.dispatchEvent(makeDragEvent("dragend", "b3"));
    await flush();

    expect(harness.moveCalls.length).toBe(1);
    expect(harness.moveCalls[0]).toEqual({ id: "b3", input: { before_id: "b1" } });
    expect([...root.querySelectorAll<HTMLElement>(".buf-tab")].map((el) => el.textContent)).toEqual([
      "sprint-log",
      "scratch",
      "work-notes",
      "infra",
      "personal",
      "reading",
    ]);

    // 4. Right-click context menu: first tab disables Move left, enables Move right, Rename, Delete
    const firstTab = root.querySelector<HTMLButtonElement>('.buf-tab[data-buffer-id="b3"]')!;
    firstTab.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 60, clientY: 24 }));
    const ctxMenu = root.querySelector<HTMLElement>('[data-testid="buf-context-menu"]')!;
    expect(ctxMenu.classList.contains("hidden")).toBe(false);
    expect(ctxMenu.getAttribute("style")).toBeNull(); // strict CSP zero inline style
    expect(ctxMenu.querySelector<HTMLButtonElement>('[data-testid="buf-ctx-move-left"]')!.disabled).toBe(true);
    expect(ctxMenu.querySelector<HTMLButtonElement>('[data-testid="buf-ctx-move-right"]')!.disabled).toBe(false);
    expect(ctxMenu.querySelector<HTMLButtonElement>('[data-testid="buf-ctx-delete"]')!.disabled).toBe(false);

    // Click Move right in context menu -> moves b3 back after b1
    ctxMenu.querySelector<HTMLButtonElement>('[data-testid="buf-ctx-move-right"]')!.click();
    await flush();
    expect(harness.moveCalls[1]).toEqual({ id: "b3", input: { after_id: "b1" } });
    expect(ctxMenu.classList.contains("hidden")).toBe(true);

    // Context menu Rename opens switcher inline rename directly
    const tabB2 = root.querySelector<HTMLButtonElement>('.buf-tab[data-buffer-id="b2"]')!;
    tabB2.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    ctxMenu.querySelector<HTMLButtonElement>('[data-testid="buf-ctx-rename"]')!.click();
    const renameInput = root.querySelector<HTMLInputElement>('[data-testid="buffer-rename-input"]')!;
    expect(renameInput).not.toBeNull();
    expect(renameInput.value).toBe("work-notes");
    expect(document.activeElement).toBe(renameInput);

    app.destroy();

    // 5. Optimistic move rollback when api.moveBuffer fails
    const failingHarness = createDesktopTestHarness(
      [
        { id: "x1", name: "One", position: "00010.000000", updated_at_ms: 1 },
        { id: "x2", name: "Two", position: "00020.000000", updated_at_ms: 2 },
      ],
      {},
      { failMove: true },
    );
    const app2 = new MyNoteApp(root, failingHarness.api);
    await app2.start();
    const t2 = root.querySelector<HTMLButtonElement>('.buf-tab[data-buffer-id="x2"]')!;
    const t1 = root.querySelector<HTMLButtonElement>('.buf-tab[data-buffer-id="x1"]')!;
    t2.dispatchEvent(makeDragEvent("dragstart", "x2"));
    t1.dispatchEvent(makeDragEvent("dragover", "x2"));
    t1.dispatchEvent(makeDragEvent("drop", "x2"));
    await flush();
    expect([...root.querySelectorAll<HTMLElement>(".buf-tab")].map((el) => el.textContent)).toEqual(["One", "Two"]);
    app2.destroy();
  });

  it("supports fuzzy highlight, inline rename without window.prompt, button & Alt+Arrow & drag reorder, and native <dialog> safe delete", async () => {
    const promptSpy = vi.spyOn(window, "prompt").mockImplementation(() => {
      throw new Error("window.prompt must never be called");
    });

    const initial: BufferDto[] = [
      { id: "b1", name: "scratch", position: "00010.000000", updated_at_ms: 1, block_count: 3 },
      { id: "b2", name: "sprint-notes", position: "00020.000000", updated_at_ms: 2, block_count: 1 },
      { id: "b3", name: "archive", position: "00030.000000", updated_at_ms: 3, block_count: 0 },
    ];
    const harness = createDesktopTestHarness(initial, {
      b1: [makeBlock("k1", "b1", "a"), makeBlock("k2", "b1", "b"), makeBlock("k3", "b1", "c")],
      b2: [makeBlock("k4", "b2", "d")],
      b3: [],
    });
    const app = new MyNoteApp(root, harness.api);
    await app.start();

    // Small workspace (< 6 and not overflowing): count badge stays hidden
    expect(root.querySelector('[data-testid="buffers-count-badge"]')?.classList.contains("hidden")).toBe(true);

    // Open Mod+P switcher
    root.querySelector<HTMLButtonElement>('[data-testid="buffers-btn"]')!.click();
    const filterInput = root.querySelector<HTMLInputElement>('[data-testid="buffer-filter-input"]')!;
    expect(document.activeElement).toBe(filterInput);

    // Block counts & footer total count
    const counts = [...root.querySelectorAll<HTMLElement>(".modal-row-count")].map((el) => el.textContent);
    expect(counts).toEqual(["3 blocks", "1 block", "0 blocks"]);
    expect(root.querySelector('[data-testid="buffer-switcher-total-count"]')?.textContent).toBe("3 notebooks");

    // Fuzzy search highlights matched characters via <mark class="match-hl">
    filterInput.value = "sn";
    filterInput.dispatchEvent(new Event("input"));
    const highlights = [...root.querySelectorAll<HTMLElement>(".modal-row .match-hl")].map((el) => el.textContent);
    expect(highlights).toEqual(["s", "n"]);
    // While filtering, move up/down buttons are hidden
    expect(root.querySelector('[data-testid="buffer-move-up-b2"]')).toBeNull();

    // Clear filter back to full list
    filterInput.value = "";
    filterInput.dispatchEvent(new Event("input"));

    // Move Up button disabled on first row, Move Down disabled on last row
    expect(root.querySelector<HTMLButtonElement>('[data-testid="buffer-move-up-b1"]')!.disabled).toBe(true);
    expect(root.querySelector<HTMLButtonElement>('[data-testid="buffer-move-down-b3"]')!.disabled).toBe(true);

    // Click Move Down on b1 -> moves b1 after b2
    root.querySelector<HTMLButtonElement>('[data-testid="buffer-move-down-b1"]')!.click();
    await flush();
    expect(harness.moveCalls[0]).toEqual({ id: "b1", input: { after_id: "b2" } });
    expect([...root.querySelectorAll<HTMLElement>(".buf-tab")].map((el) => el.textContent)).toEqual([
      "sprint-notes",
      "scratch",
      "archive",
    ]);

    // Alt+ArrowUp moves highlighted buffer (b1 at index 1) back up to index 0
    filterInput.dispatchEvent(
      new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true, bubbles: true, cancelable: true }),
    );
    await flush();
    expect(harness.moveCalls[1]).toEqual({ id: "b1", input: { before_id: "b2" } });
    expect([...root.querySelectorAll<HTMLElement>(".buf-tab")].map((el) => el.textContent)).toEqual([
      "scratch",
      "sprint-notes",
      "archive",
    ]);

    // Drag-and-drop row in switcher: drag b3 onto b1 (before b1)
    const rowB3 = root.querySelector<HTMLElement>('.modal-row[data-buffer-id="b3"]')!;
    const rowB1 = root.querySelector<HTMLElement>('.modal-row[data-buffer-id="b1"]')!;
    rowB3.dispatchEvent(makeDragEvent("dragstart", "b3"));
    rowB1.dispatchEvent(makeDragEvent("dragover", "b3"));
    rowB1.dispatchEvent(makeDragEvent("drop", "b3"));
    await flush();
    expect(harness.moveCalls[2]).toEqual({ id: "b3", input: { before_id: "b1" } });

    // Inline rename: Escape cancels without closing modal; IME Enter ignored; real Enter commits
    root.querySelector<HTMLButtonElement>('[data-testid="buffer-rename-b2"]')!.click();
    let renInput = root.querySelector<HTMLInputElement>('[data-testid="buffer-rename-input"]')!;
    expect(renInput.value).toBe("sprint-notes");
    renInput.value = "canceled-name";
    renInput.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect(root.querySelector('[data-testid="buffer-rename-input"]')).toBeNull();
    expect(root.querySelector('[data-testid="buffer-filter-input"]')).not.toBeNull();
    expect(harness.renameCalls.length).toBe(0);

    root.querySelector<HTMLButtonElement>('[data-testid="buffer-rename-b2"]')!.click();
    renInput = root.querySelector<HTMLInputElement>('[data-testid="buffer-rename-input"]')!;
    renInput.value = "weekly-notes";
    renInput.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", isComposing: true, bubbles: true, cancelable: true }),
    );
    await flush();
    expect(harness.renameCalls.length).toBe(0);
    renInput.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Enter", isComposing: false, bubbles: true, cancelable: true }),
    );
    await flush();
    expect(harness.renameCalls).toEqual([{ id: "b2", name: "weekly-notes" }]);
    expect(promptSpy).not.toHaveBeenCalled();

    // Native <dialog> safe delete confirmation on active buffer b1 (3 blocks)
    root.querySelector<HTMLButtonElement>('[data-testid="buffer-delete-b1"]')!.click();
    const delDialog = root.querySelector<HTMLDialogElement>('[data-testid="buffer-delete-dialog"]')!;
    expect(delDialog.tagName.toLowerCase()).toBe("dialog");
    expect(delDialog.getAttribute("role")).toBeNull();
    expect(delDialog.getAttribute("aria-modal")).toBeNull();
    expect(delDialog.hasAttribute("open")).toBe(true);
    expect(delDialog.querySelector("h1")?.textContent).toContain("scratch");
    expect(delDialog.textContent).toContain("3");

    const cancelBtn = delDialog.querySelector<HTMLButtonElement>('[data-testid="buffer-delete-cancel"]')!;
    const confirmBtn = delDialog.querySelector<HTMLButtonElement>('[data-testid="buffer-delete-confirm"]')!;
    expect(document.activeElement).toBe(cancelBtn);

    // Cancel closes dialog without deleting
    cancelBtn.click();
    expect(delDialog.hasAttribute("open")).toBe(false);
    expect(harness.deleteCalls.length).toBe(0);

    // Reopen and confirm delete -> deletes active buffer b1 and switches to neighbor
    root.querySelector<HTMLButtonElement>('[data-testid="buffer-delete-b1"]')!.click();
    expect(delDialog.hasAttribute("open")).toBe(true);
    confirmBtn.click();
    await flush();
    expect(harness.deleteCalls).toEqual(["b1"]);
    expect(delDialog.hasAttribute("open")).toBe(false);
    expect([...root.querySelectorAll<HTMLElement>(".buf-tab")].map((el) => el.textContent)).toEqual([
      "archive",
      "weekly-notes",
    ]);

    // Delete second-to-last buffer -> remaining single buffer disables Delete button
    root.querySelector<HTMLButtonElement>('[data-testid="buffer-delete-b3"]')!.click();
    delDialog.querySelector<HTMLButtonElement>('[data-testid="buffer-delete-confirm"]')!.click();
    await flush();
    expect(root.querySelectorAll(".buf-tab").length).toBe(1);
    const lastDelBtn = root.querySelector<HTMLButtonElement>('[data-testid="buffer-delete-b2"]')!;
    expect(lastDelBtn.disabled).toBe(true);

    app.destroy();
  });

  it("exposes notebook commands in Command Palette (prev, next, move left/right, rename, delete)", async () => {
    const initial: BufferDto[] = [
      { id: "b1", name: "First", position: "00010.000000", updated_at_ms: 1, block_count: 1 },
      { id: "b2", name: "Second", position: "00020.000000", updated_at_ms: 2, block_count: 1 },
      { id: "b3", name: "Third", position: "00030.000000", updated_at_ms: 3, block_count: 1 },
    ];
    const harness = createDesktopTestHarness(initial);
    const app = new MyNoteApp(root, harness.api);
    await app.start();

    // Open Command Palette -> on First (idx 0), move-buffer-left is disabled, move-buffer-right & next-buffer enabled
    root.querySelector<HTMLButtonElement>('[data-testid="cmd-palette-btn"]')!.click();
    expect(root.querySelector('[data-testid="cmd-item-builtin-move-buffer-left"]')?.getAttribute("aria-disabled")).toBe(
      "true",
    );
    expect(
      root.querySelector('[data-testid="cmd-item-builtin-move-buffer-right"]')?.getAttribute("aria-disabled"),
    ).toBeNull();

    // Execute next-buffer -> switches to Second
    root.querySelector<HTMLElement>('[data-testid="cmd-item-builtin-next-buffer"]')!.click();
    await flush();
    expect(root.querySelector<HTMLElement>(".buf-tab.active")?.textContent).toBe("Second");

    // Execute prev-buffer -> back to First
    root.querySelector<HTMLButtonElement>('[data-testid="cmd-palette-btn"]')!.click();
    root.querySelector<HTMLElement>('[data-testid="cmd-item-builtin-prev-buffer"]')!.click();
    await flush();
    expect(root.querySelector<HTMLElement>(".buf-tab.active")?.textContent).toBe("First");

    // Execute move-buffer-right -> moves First after Second
    root.querySelector<HTMLButtonElement>('[data-testid="cmd-palette-btn"]')!.click();
    root.querySelector<HTMLElement>('[data-testid="cmd-item-builtin-move-buffer-right"]')!.click();
    await flush();
    expect(harness.moveCalls[0]).toEqual({ id: "b1", input: { after_id: "b2" } });

    // Execute move-buffer-left -> moves First back before Second
    root.querySelector<HTMLButtonElement>('[data-testid="cmd-palette-btn"]')!.click();
    root.querySelector<HTMLElement>('[data-testid="cmd-item-builtin-move-buffer-left"]')!.click();
    await flush();
    expect(harness.moveCalls[1]).toEqual({ id: "b1", input: { before_id: "b2" } });

    // Execute rename-buffer -> opens Buffer Switcher in inline rename mode for First
    root.querySelector<HTMLButtonElement>('[data-testid="cmd-palette-btn"]')!.click();
    root.querySelector<HTMLElement>('[data-testid="cmd-item-builtin-rename-buffer"]')!.click();
    expect(root.querySelector<HTMLInputElement>('[data-testid="buffer-rename-input"]')?.value).toBe("First");
    root.querySelector<HTMLButtonElement>('[data-testid="buffer-modal-close"]')!.click();

    // Execute delete-buffer -> opens native <dialog> delete confirmation
    root.querySelector<HTMLButtonElement>('[data-testid="cmd-palette-btn"]')!.click();
    root.querySelector<HTMLElement>('[data-testid="cmd-item-builtin-delete-buffer"]')!.click();
    const delDialog = root.querySelector<HTMLDialogElement>('[data-testid="buffer-delete-dialog"]')!;
    expect(delDialog.hasAttribute("open")).toBe(true);
    expect(delDialog.querySelector("h1")?.textContent).toContain("First");

    app.destroy();
  });
});

describe("Issue #125 — Mobile Read-Only PWA Many-Notebooks Picker", () => {
  let pwaRoot: HTMLElement;

  beforeEach(() => {
    setLocale("en");
    document.body.innerHTML = "";
    pwaRoot = document.createElement("div");
    pwaRoot.className = "pwa-shell";
    document.body.appendChild(pwaRoot);
  });

  afterEach(() => {
    document.body.innerHTML = "";
  });

  function hydratePwaState(
    pwa: MobilePwaApp,
    buffers: Array<{ id: string; name: string; position: string; state: string; updated_at_ms: number }>,
    blocks: Array<{
      id: string;
      buffer_id: string;
      position: string;
      lang: string;
      public_hint: null;
      state: string;
      is_locked: boolean;
      has_unlocked_concurrent_version: boolean;
      display_op_id: string;
      updated_at_ms: number;
      versions: Array<{
        op_id: string;
        hlc: string;
        device_id: string;
        actor: string;
        is_display: boolean;
        is_locked: boolean;
        key_id: string;
        content: string;
        mnb1_b64: null;
        mnw1_b64: null;
        body_state: string;
      }>;
    }>,
  ): void {
    const internal = pwa as unknown as {
      creds: unknown;
      buffers: typeof buffers;
      blocks: typeof blocks;
      activeBufferId: string | null;
      render(): void;
    };
    internal.creds = {
      device_id: "dev_iphone0001",
      device_token: "tok",
      sync_url: "https://sync.example.com",
      smks: [],
      scope: "read",
      clip_key: null,
    };
    internal.buffers = buffers;
    internal.blocks = blocks;
    internal.activeBufferId = buffers[0]?.id ?? null;
    internal.render();
  }

  it("hides picker button for <= 4 notebooks and shows filterable read-only picker modal with block counts for 6+ notebooks", () => {
    const pwa = new MobilePwaApp(pwaRoot);

    // 4 notebooks -> picker button hidden
    hydratePwaState(
      pwa,
      [1, 2, 3, 4].map((i) => ({
        id: `pb${i}`,
        name: `Notebook ${i}`,
        position: `a${i}`,
        state: "ACTIVE",
        updated_at_ms: i,
      })),
      [],
    );
    expect(pwaRoot.querySelector('[data-testid="pwa-buffers-picker-btn"]')).toBeNull();
    expect(pwaRoot.querySelectorAll(".pwa-tabs .tab-btn").length).toBe(4);

    // 6 notebooks -> picker button visible with count "6"
    const sixBufs = [
      { id: "pb1", name: "Scratch", position: "a1", state: "ACTIVE", updated_at_ms: 1 },
      { id: "pb2", name: "Work Logs", position: "a2", state: "ACTIVE", updated_at_ms: 2 },
      { id: "pb3", name: "Ops Runbook", position: "a3", state: "ACTIVE", updated_at_ms: 3 },
      { id: "pb4", name: "Ideas", position: "a4", state: "ACTIVE", updated_at_ms: 4 },
      { id: "pb5", name: "Reading List", position: "a5", state: "ACTIVE", updated_at_ms: 5 },
      { id: "pb6", name: "Travel Plan", position: "a6", state: "ACTIVE", updated_at_ms: 6 },
    ];
    const mkPwaBlock = (id: string, bufferId: string, content: string) => ({
      id,
      buffer_id: bufferId,
      position: "a0",
      lang: "text",
      public_hint: null,
      state: "ACTIVE",
      is_locked: false,
      has_unlocked_concurrent_version: false,
      display_op_id: `op_${id}`,
      updated_at_ms: 1,
      versions: [
        {
          op_id: `op_${id}`,
          hlc: "0001",
          device_id: "dev_desk0001",
          actor: "human",
          is_display: true,
          is_locked: false,
          key_id: "k1",
          content,
          mnb1_b64: null,
          mnw1_b64: null,
          body_state: "Plaintext",
        },
      ],
    });
    hydratePwaState(pwa, sixBufs, [
      mkPwaBlock("mb1", "pb1", "hello scratch"),
      mkPwaBlock("mb2", "pb3", "restart service"),
      mkPwaBlock("mb3", "pb3", "check logs"),
    ]);

    const pickerBtn = pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-buffers-picker-btn"]')!;
    expect(pickerBtn).not.toBeNull();
    expect(pickerBtn.textContent).toBe("6");

    // Open picker modal
    pickerBtn.click();
    const modal = pwaRoot.querySelector<HTMLElement>('[data-testid="pwa-buffers-picker-modal"]')!;
    expect(modal).not.toBeNull();
    const rows = [...modal.querySelectorAll<HTMLButtonElement>(".pwa-picker-row")];
    expect(rows.length).toBe(6);
    expect(rows[0]!.querySelector(".pwa-picker-row-count")?.textContent).toBe("1 block");
    expect(rows[2]!.querySelector(".pwa-picker-row-count")?.textContent).toBe("2 blocks");
    expect(rows[5]!.querySelector(".pwa-picker-row-count")?.textContent).toBe("0 blocks");

    // Strictly read-only: no rename/move/delete controls inside PWA picker
    expect(modal.querySelector('[data-testid^="buffer-delete-"]')).toBeNull();
    expect(modal.querySelector('[data-testid^="buffer-rename-"]')).toBeNull();

    // Fuzzy filter for "or" -> matches "Ops Runbook" & "Work Logs"
    const input = modal.querySelector<HTMLInputElement>('[data-testid="pwa-buffers-picker-input"]')!;
    input.value = "runbook";
    input.dispatchEvent(new Event("input"));
    const filteredRows = [...modal.querySelectorAll<HTMLButtonElement>(".pwa-picker-row")];
    expect(filteredRows.length).toBe(1);
    expect(filteredRows[0]!.dataset.bufferId).toBe("pb3");
    expect(filteredRows[0]!.querySelector(".match-hl")?.textContent).toBe("Runbook");

    // Selecting "Ops Runbook" switches active buffer, closes modal, and shows its blocks
    filteredRows[0]!.click();
    expect(pwaRoot.querySelector('[data-testid="pwa-buffers-picker-modal"]')).toBeNull();
    expect(pwaRoot.querySelector<HTMLElement>(".pwa-tabs .tab-btn.active")?.textContent).toBe("Ops Runbook");
    expect(pwaRoot.querySelector(".pwa-main")?.textContent).toContain("restart service");

    pwa.destroy();
  });
});
