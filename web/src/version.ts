export const CLIENT_VERSION = "0.6.4";

export const MACOS_UPGRADE_COMMAND =
  "curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh";
export const WINDOWS_UPGRADE_COMMAND =
  'powershell -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\\mynote-task\\upgrade.ps1"';
export const LINUX_UPGRADE_COMMAND =
  "curl -fsSL https://raw.githubusercontent.com/gray0128/my-note/main/deploy/install.sh | sh";

const SEMVER_RE =
  /^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/;
const DIGITS_ONLY_RE = /^\d+$/;

export interface ParsedSemver {
  readonly major: number;
  readonly minor: number;
  readonly patch: number;
  readonly prerelease: readonly string[] | null;
}

export function parseSemver(raw: string | null | undefined): ParsedSemver | null {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  const match = SEMVER_RE.exec(trimmed);
  if (!match) return null;
  const major = Number.parseInt(match[1]!, 10);
  const minor = Number.parseInt(match[2]!, 10);
  const patch = Number.parseInt(match[3]!, 10);
  if (!Number.isSafeInteger(major) || !Number.isSafeInteger(minor) || !Number.isSafeInteger(patch)) {
    return null;
  }
  const preRaw = match[4];
  let prerelease: readonly string[] | null = null;
  if (preRaw !== undefined) {
    const parts = preRaw.split(".");
    if (parts.some((seg) => seg.length === 0)) return null;
    prerelease = parts;
  }
  return { major, minor, patch, prerelease };
}

export function isValidSemver(raw: string | null | undefined): boolean {
  return parseSemver(raw) !== null;
}

export function cmpSemver(a: string, b: string): -1 | 0 | 1 | null {
  const pa = parseSemver(a);
  const pb = parseSemver(b);
  if (!pa || !pb) return null;

  if (pa.major !== pb.major) return pa.major < pb.major ? -1 : 1;
  if (pa.minor !== pb.minor) return pa.minor < pb.minor ? -1 : 1;
  if (pa.patch !== pb.patch) return pa.patch < pb.patch ? -1 : 1;

  const preA = pa.prerelease;
  const preB = pb.prerelease;
  if (preA === null && preB === null) return 0;
  if (preA === null) return 1;
  if (preB === null) return -1;

  const minLen = Math.min(preA.length, preB.length);
  for (let i = 0; i < minLen; i++) {
    const segA = preA[i]!;
    const segB = preB[i]!;
    if (segA === segB) continue;
    const numA = DIGITS_ONLY_RE.test(segA);
    const numB = DIGITS_ONLY_RE.test(segB);
    if (numA && numB) {
      const ba = BigInt(segA);
      const bb = BigInt(segB);
      if (ba !== bb) return ba < bb ? -1 : 1;
      continue;
    }
    if (numA !== numB) {
      return numA ? -1 : 1;
    }
    return segA < segB ? -1 : 1;
  }
  if (preA.length === preB.length) return 0;
  return preA.length < preB.length ? -1 : 1;
}

export function normalizeVersionLabel(raw: string | null | undefined): string | null {
  if (typeof raw !== "string") return null;
  const cleaned = raw.trim().replace(/^v/i, "");
  return cleaned.length > 0 ? cleaned : null;
}

/**
 * Pure platform-specific out-of-process explicit upgrade command (`D13` §4).
 */
export function getPlatformUpgradeCommand(platform?: string | null): string {
  const norm = (platform ?? "").trim().toLowerCase();
  if (norm === "macos" || norm === "darwin") {
    return MACOS_UPGRADE_COMMAND;
  }
  if (norm === "windows" || norm === "win32") {
    return WINDOWS_UPGRADE_COMMAND;
  }
  return LINUX_UPGRADE_COMMAND;
}
