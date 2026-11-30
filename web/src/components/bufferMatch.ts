import type { BufferDto } from "../types";

export type BufferMatchRange = readonly [start: number, end: number];

export interface BufferMatchResult {
  readonly score: number;
  readonly ranges: readonly BufferMatchRange[];
}

export interface HighlightSegment {
  readonly text: string;
  readonly highlighted: boolean;
}

export type BufferMoveTarget =
  | { readonly before_id: string; readonly after_id?: undefined }
  | { readonly after_id: string; readonly before_id?: undefined };

const WORD_SEP_RE = /[\s\-_./:]/;

function isWordBoundary(text: string, idx: number): boolean {
  if (idx <= 0) return true;
  const prev = text[idx - 1] ?? "";
  const curr = text[idx] ?? "";
  if (WORD_SEP_RE.test(prev)) return true;
  return /[a-z0-9]/.test(prev) && /[A-Z]/.test(curr);
}

function mergeIndicesToRanges(indices: readonly number[], maxLen: number): BufferMatchRange[] {
  const ranges: BufferMatchRange[] = [];
  for (const idx of indices) {
    if (idx < 0 || idx >= maxLen) continue;
    const last = ranges[ranges.length - 1];
    if (last && last[1] === idx) {
      ranges[ranges.length - 1] = [last[0], idx + 1];
    } else {
      ranges.push([idx, idx + 1]);
    }
  }
  return ranges;
}

function findWordBoundarySubstring(name: string, lowerName: string, lowerQuery: string): number {
  let pos = lowerName.indexOf(lowerQuery, 1);
  while (pos >= 0) {
    if (isWordBoundary(name, pos)) return pos;
    pos = lowerName.indexOf(lowerQuery, pos + 1);
  }
  return -1;
}

function matchSubsequence(
  name: string,
  lowerName: string,
  lowerQuery: string,
): { readonly score: number; readonly ranges: readonly BufferMatchRange[] } | null {
  const n = lowerName.length;
  const m = lowerQuery.length;
  if (m === 0 || m > n) return null;

  // Fast existence check before DP
  let scanQ = 0;
  for (let i = 0; i < n && scanQ < m; i++) {
    if (lowerName[i] === lowerQuery[scanQ]) scanQ++;
  }
  if (scanQ < m) return null;

  // For long names/queries fall back to greedy boundary-biased scan to keep work tiny
  if (n > 128 || m > 64) {
    const picked: number[] = [];
    let qi = 0;
    for (let i = 0; i < n && qi < m; i++) {
      if (lowerName[i] === lowerQuery[qi]) {
        picked.push(i);
        qi++;
      }
    }
    const ranges = mergeIndicesToRanges(picked, name.length);
    const span = picked.length > 0 ? picked[picked.length - 1]! - picked[0]! + 1 : n;
    const score = Math.max(1, Math.min(299, 150 - Math.min(100, span - m)));
    return { score, ranges };
  }

  // Exact DP maximizing consecutive + word-boundary alignment while minimizing gaps
  const NEG_INF = -1e9;
  const dp: number[][] = Array.from({ length: m }, () => new Array<number>(n).fill(NEG_INF));
  const prevIdx: number[][] = Array.from({ length: m }, () => new Array<number>(n).fill(-1));

  for (let i = 0; i < n; i++) {
    if (lowerName[i] !== lowerQuery[0]) continue;
    let score = 20;
    if (i === 0) score += 16;
    else if (isWordBoundary(name, i)) score += 12;
    score -= Math.min(10, i);
    dp[0]![i] = score;
  }

  for (let q = 1; q < m; q++) {
    for (let i = q; i < n; i++) {
      if (lowerName[i] !== lowerQuery[q]) continue;
      let bestScore = NEG_INF;
      let bestPrev = -1;
      for (let p = q - 1; p < i; p++) {
        const prev = dp[q - 1]![p]!;
        if (prev <= NEG_INF / 2) continue;
        const gap = i - p - 1;
        let step = 20;
        if (gap === 0) step += 14;
        else step -= Math.min(8, gap);
        if (isWordBoundary(name, i)) step += 10;
        const candidate = prev + step;
        if (candidate > bestScore) {
          bestScore = candidate;
          bestPrev = p;
        }
      }
      dp[q]![i] = bestScore;
      prevIdx[q]![i] = bestPrev;
    }
  }

  let bestEnd = -1;
  let bestTotal = NEG_INF;
  for (let i = m - 1; i < n; i++) {
    const val = dp[m - 1]![i]!;
    if (val > bestTotal) {
      bestTotal = val;
      bestEnd = i;
    }
  }
  if (bestEnd < 0) return null;

  const picked = new Array<number>(m);
  let cur = bestEnd;
  for (let q = m - 1; q >= 0; q--) {
    picked[q] = cur;
    cur = prevIdx[q]![cur]!;
  }

  const ranges = mergeIndicesToRanges(picked, name.length);
  const lengthPenalty = Math.min(40, n - m);
  const normalized = Math.max(1, Math.min(299, 100 + Math.round(bestTotal / Math.max(1, m)) * 4 - lengthPenalty));
  return { score: normalized, ranges };
}

/**
 * Rank and highlight a notebook name against a filter query.
 * Score tiers are strictly separated:
 * exact (1000) > prefix (701..800) > word-boundary substring (501..600) > substring (301..400) > fuzzy (1..299).
 */
export function matchBufferName(name: string, query: string): BufferMatchResult | null {
  const trimmed = query.trim();
  if (!trimmed) return { score: 0, ranges: [] };

  const lowerName = name.toLowerCase();
  const lowerQuery = trimmed.toLowerCase();
  const safeLen = name.length;

  if (lowerName === lowerQuery) {
    return { score: 1000, ranges: safeLen > 0 ? [[0, safeLen]] : [] };
  }

  if (lowerName.startsWith(lowerQuery)) {
    const end = Math.min(safeLen, lowerQuery.length);
    const penalty = Math.min(99, Math.max(0, lowerName.length - lowerQuery.length));
    return { score: 800 - penalty, ranges: end > 0 ? [[0, end]] : [] };
  }

  const wbIdx = findWordBoundarySubstring(name, lowerName, lowerQuery);
  if (wbIdx >= 0) {
    const end = Math.min(safeLen, wbIdx + lowerQuery.length);
    const penalty = Math.min(99, wbIdx * 2 + Math.max(0, lowerName.length - lowerQuery.length));
    return { score: 600 - penalty, ranges: [[wbIdx, end]] };
  }

  const subIdx = lowerName.indexOf(lowerQuery);
  if (subIdx >= 0) {
    const end = Math.min(safeLen, subIdx + lowerQuery.length);
    const penalty = Math.min(99, subIdx * 2 + Math.max(0, lowerName.length - lowerQuery.length));
    return { score: 400 - penalty, ranges: [[subIdx, end]] };
  }

  return matchSubsequence(name, lowerName, lowerQuery);
}

/** Split text into non-overlapping plain / highlighted segments for CSP-safe DOM rendering. */
export function splitHighlightSegments(text: string, ranges: readonly BufferMatchRange[]): HighlightSegment[] {
  if (!text) return [];
  if (ranges.length === 0) return [{ text, highlighted: false }];

  const segments: HighlightSegment[] = [];
  let cursor = 0;
  for (const [rawStart, rawEnd] of ranges) {
    const start = Math.max(cursor, Math.min(text.length, rawStart));
    const end = Math.max(start, Math.min(text.length, rawEnd));
    if (start > cursor) {
      segments.push({ text: text.slice(cursor, start), highlighted: false });
    }
    if (end > start) {
      segments.push({ text: text.slice(start, end), highlighted: true });
    }
    cursor = end;
  }
  if (cursor < text.length) {
    segments.push({ text: text.slice(cursor), highlighted: false });
  }
  return segments;
}

/**
 * Compute the exact PATCH `{ before_id }` or `{ after_id }` payload to move `movingId`
 * to `targetIndex` in the remaining list (`0 <= targetIndex <= remaining.length`).
 * Returns `null` if `movingId` is absent or the move would be a no-op.
 */
export function computeMoveTarget(
  buffers: readonly Pick<BufferDto, "id">[],
  movingId: string,
  targetIndex: number,
): BufferMoveTarget | null {
  const currentIndex = buffers.findIndex((b) => b.id === movingId);
  if (currentIndex < 0) return null;

  const remaining = buffers.filter((b) => b.id !== movingId);
  if (remaining.length === 0) return null;

  const clamped = Math.max(0, Math.min(remaining.length, Math.trunc(targetIndex)));
  if (clamped === currentIndex) return null;

  if (clamped === 0) {
    return { before_id: remaining[0]!.id };
  }
  if (clamped === remaining.length) {
    return { after_id: remaining[remaining.length - 1]!.id };
  }
  if (clamped < currentIndex) {
    return { before_id: remaining[clamped]!.id };
  }
  return { after_id: remaining[clamped - 1]!.id };
}

/** Pure optimistic reorder helper matching server `before_id` / `after_id` semantics. */
export function applyMoveTargetOrder<T extends Pick<BufferDto, "id">>(
  buffers: readonly T[],
  movingId: string,
  target: BufferMoveTarget,
): T[] {
  const moving = buffers.find((b) => b.id === movingId);
  if (!moving) return [...buffers];

  const remaining = buffers.filter((b) => b.id !== movingId);
  if (target.before_id !== undefined) {
    const idx = remaining.findIndex((b) => b.id === target.before_id);
    if (idx < 0) return [...buffers];
    return [...remaining.slice(0, idx), moving, ...remaining.slice(idx)];
  }
  const idx = remaining.findIndex((b) => b.id === target.after_id);
  if (idx < 0) return [...buffers];
  return [...remaining.slice(0, idx + 1), moving, ...remaining.slice(idx + 1)];
}
