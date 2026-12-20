import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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
