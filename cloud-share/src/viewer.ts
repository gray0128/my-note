// Plane 1: Editorial Paper viewer shell & WebCrypto client-side decryption (`GET /s/:id`).
// Zero external CDNs, zero border-left stripes, zero emojis, SHA-256 CSP over inline script.

import { SharePublicMeta, bytesToB64 } from "./types";

export const MYNOTE_GITHUB_URL = "https://github.com/gray0128/my-note";
const GITHUB_ICON_PATH =
  "M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z";
const GITHUB_ICON_TOPBAR_SVG = `<svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="currentColor"><path d="${GITHUB_ICON_PATH}"/></svg>`;
const GITHUB_ICON_FOOTER_SVG = `<svg aria-hidden="true" width="13" height="13" viewBox="0 0 16 16" fill="currentColor"><path d="${GITHUB_ICON_PATH}"/></svg>`;
const TOPBAR_PUBLIC_GITHUB_LINK_HTML = `<a class="mn-btn mn-gh-link" href="${MYNOTE_GITHUB_URL}" target="_blank" rel="noopener noreferrer" aria-label="my-note on GitHub">${GITHUB_ICON_TOPBAR_SVG}<span class="mn-gh-label">GitHub</span></a>`;
const FOOTER_GITHUB_LINK_HTML = `<a class="mn-footer-link" href="${MYNOTE_GITHUB_URL}" target="_blank" rel="noopener noreferrer" aria-label="my-note on GitHub">${GITHUB_ICON_FOOTER_SVG}<span>my-note</span></a>`;
const LEGACY_FOOTER_LINK_CSS =
  ".mn-footer-link{display:inline-flex;align-items:center;gap:5px;min-height:24px;color:var(--text-secondary);font-weight:500;text-decoration:none;border-radius:5px;flex-shrink:0}.mn-footer-link:hover{color:var(--text);text-decoration:underline;text-underline-offset:2px}.mn-footer-link:focus-visible{outline:2px solid var(--border-focus,var(--accent));outline-offset:2px}";
const LEGACY_TOPBAR_LINK_CSS =
  ".mn-gh-link{text-decoration:none}.mn-gh-link:focus-visible{outline:2px solid var(--border-focus,var(--accent));outline-offset:2px}@media(max-width:640px){.mn-gh-link{min-width:28px;padding:0;justify-content:center}.mn-gh-label{display:none}}";

// SHA-256 hashes of `crates/mynote-core/src/share/showcase.rs::PUBLIC_VIEWER_JS`
// (current local-timezone hydrator + legacy v0.7.23 hashes so already-published public R2 blobs keep working).
export const CURRENT_PUBLIC_VIEWER_JS_HASH = "jthlMApp/Y65+9/0871973ODILJth9VHi2cPw50ej1c=";
export const LEGACY_PUBLIC_SCRIPT_HASHES: readonly string[] = [
  "73VekI8UBbZeQXsWgnXVVgmqEC//MEOPDF+e0hZPRLk=",
  "QeDGlSKXSLGqXRH9NDRiUOquW7WHoyHBCOiDFJT0xJ0=",
];
export const TRUSTED_PUBLIC_SCRIPT_HASHES: readonly string[] = [
  CURRENT_PUBLIC_VIEWER_JS_HASH,
  ...LEGACY_PUBLIC_SCRIPT_HASHES,
];

// Byte-for-byte mirror of `crates/mynote-core/src/share/showcase.rs::PUBLIC_VIEWER_JS`
// used to upgrade legacy pre-timezone public R2/S3 HTML snapshots transparently on `GET /s/:id`.
export const CURRENT_PUBLIC_VIEWER_JS = `(function(){
  "use strict";
  var root = document.documentElement;
  var btnTheme = document.getElementById("mn-toggle-theme");
  var btnPal = document.getElementById("mn-toggle-palette");
  var btnCopyMd = document.getElementById("mn-copy-md");
  var btnDownload = document.getElementById("mn-download-md");
  var rawEl = document.getElementById("mn-raw-md");
  function pad2(n){ return n < 10 ? "0" + n : String(n); }
  function resolveIanaTz(){
    try {
      if (typeof Intl !== "undefined" && Intl.DateTimeFormat) {
        return Intl.DateTimeFormat().resolvedOptions().timeZone || "";
      }
    } catch (_e) {}
    return "";
  }
  function fmtLocalTs(ms){
    var num = Number(ms);
    if (!isFinite(num) || num <= 0) return null;
    var d = new Date(num);
    if (isNaN(d.getTime())) return null;
    var iana = resolveIanaTz();
    var offRaw = d.getTimezoneOffset();
    if (!isFinite(offRaw)) {
      return d.getUTCFullYear() + "-" + pad2(d.getUTCMonth() + 1) + "-" + pad2(d.getUTCDate()) + " " + pad2(d.getUTCHours()) + ":" + pad2(d.getUTCMinutes()) + " UTC";
    }
    var east = -offRaw;
    var sign = east >= 0 ? "+" : "-";
    var abs = Math.abs(east);
    var offStr = "UTC" + sign + pad2(Math.floor(abs / 60)) + ":" + pad2(abs % 60);
    var local = d.getFullYear() + "-" + pad2(d.getMonth() + 1) + "-" + pad2(d.getDate()) + " " + pad2(d.getHours()) + ":" + pad2(d.getMinutes());
    var isUtc = /^(?:UTC|Etc\\/UTC|Etc\\/GMT|Etc\\/Universal|GMT)$/i.test(iana);
    if (iana && !isUtc) return local + " (" + iana + ", " + offStr + ")";
    if (east === 0) return local + " (UTC)";
    return local + " (" + offStr + ")";
  }
  function hydrateTimestamps(){
    document.querySelectorAll("[data-mn-ts]").forEach(function(el){
      var f = fmtLocalTs(el.getAttribute("data-mn-ts"));
      if (!f) return;
      var p = el.getAttribute("data-mn-ts-prefix") || "";
      el.textContent = (p ? p + " " : "") + f;
    });
    document.querySelectorAll(".mn-meta-row .mn-tnum:not([data-mn-ts])").forEach(function(el){
      var m = (el.textContent || "").trim().match(/^(Shared|Published|Updated|Expires)\\s+(\\d{4})-(\\d{2})-(\\d{2})\\s+(\\d{2}):(\\d{2})\\s+UTC$/);
      if (!m) return;
      var ms = Date.UTC(+m[2], +m[3] - 1, +m[4], +m[5], +m[6]);
      var f = fmtLocalTs(ms);
      if (f) el.textContent = m[1] + " " + f;
    });
  }
  hydrateTimestamps();
  function readRawMd(){
    if (!rawEl) return "";
    var txt = rawEl.textContent || "";
    if (rawEl.getAttribute("type") === "application/json") {
      try { var v = JSON.parse(txt); return typeof v === "string" ? v : txt; } catch (_e) { return txt; }
    }
    return txt;
  }
  function copyText(text, btn, idleLabel){
    if (!navigator.clipboard || !navigator.clipboard.writeText) {
      btn.textContent = "Copy unavailable";
      setTimeout(function(){ btn.textContent = idleLabel; }, 1600);
      return;
    }
    navigator.clipboard.writeText(text).then(function(){
      btn.textContent = "Copied";
      setTimeout(function(){ btn.textContent = idleLabel; }, 1600);
    }).catch(function(){
      btn.textContent = "Copy failed";
      setTimeout(function(){ btn.textContent = idleLabel; }, 1600);
    });
  }
  if (btnTheme) btnTheme.addEventListener("click", function(){
    var cur = root.getAttribute("data-theme") || "auto";
    var next = cur === "dark" ? "light" : (cur === "light" ? "dark" : (window.matchMedia("(prefers-color-scheme: dark)").matches ? "light" : "dark"));
    root.setAttribute("data-theme", next);
  });
  if (btnPal) btnPal.addEventListener("click", function(){
    var next = (root.getAttribute("data-palette") || "warm") === "warm" ? "quartz" : "warm";
    root.setAttribute("data-palette", next);
    btnPal.textContent = next === "warm" ? "Warm" : "Quartz";
  });
  if (btnCopyMd && rawEl) btnCopyMd.addEventListener("click", function(){
    copyText(readRawMd(), btnCopyMd, "Copy Markdown");
  });
  if (btnDownload && rawEl) btnDownload.addEventListener("click", function(){
    var blob = new Blob([readRawMd()], { type: "text/markdown;charset=utf-8" });
    var a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = "shared-note.md";
    a.click();
    setTimeout(function(){ URL.revokeObjectURL(a.href); }, 1000);
  });
  document.querySelectorAll(".mn-copy-code").forEach(function(btn){
    btn.addEventListener("click", function(){
      copyText(btn.getAttribute("data-copy-code") || "", btn, "Copy");
    });
  });
})();`;

export interface LocalTimeFormatOptions {
  /** Optional explicit IANA timezone (used for deterministic cross-timezone verification). */
  timeZone?: string;
  /** Simulate environments where `Intl` is unavailable. */
  disableIntl?: boolean;
  /** Simulate privacy-hardened browsers where IANA timezone name is blank/omitted. */
  disableIanaName?: boolean;
  /** Simulate extreme environments where `Date#getTimezoneOffset` is non-finite. */
  forceUtcFallback?: boolean;
}

export interface ShareTimestampPatchMeta {
  created_at_ms?: number | null;
  updated_at_ms?: number | null;
  expires_at_ms?: number | null;
  revision?: number | null;
}

function pad2Num(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

function escapeHtmlText(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function isUtcZoneAlias(tz: string): boolean {
  return /^(?:UTC|Etc\/UTC|Etc\/GMT|Etc\/Universal|GMT)$/i.test(tz.trim());
}

function formatUtcOffsetLabel(eastMinutes: number): string {
  const sign = eastMinutes >= 0 ? "+" : "-";
  const abs = Math.abs(eastMinutes);
  return `UTC${sign}${pad2Num(Math.floor(abs / 60))}:${pad2Num(abs % 60)}`;
}

export function formatUtcShortFallback(epochMs: number): string {
  const d = new Date(epochMs);
  return `${d.getUTCFullYear()}-${pad2Num(d.getUTCMonth() + 1)}-${pad2Num(d.getUTCDate())} ${pad2Num(d.getUTCHours())}:${pad2Num(d.getUTCMinutes())} UTC`;
}

export function formatUtcIsoTimestamp(epochMs: number): string {
  const d = new Date(epochMs);
  return `${d.getUTCFullYear()}-${pad2Num(d.getUTCMonth() + 1)}-${pad2Num(d.getUTCDate())}T${pad2Num(d.getUTCHours())}:${pad2Num(d.getUTCMinutes())}:${pad2Num(d.getUTCSeconds())}Z`;
}

/**
 * Format an epoch-millisecond timestamp in the viewer's local timezone with explicit timezone label:
 * - Tier 1 (IANA + UTC offset): `YYYY-MM-DD HH:MM (Asia/Shanghai, UTC+08:00)` or `YYYY-MM-DD HH:MM (UTC)`
 * - Tier 2 (Offset-only fallback when IANA unavailable): `YYYY-MM-DD HH:MM (UTC+08:00)`
 * - Tier 3 (UTC fallback when local offset unavailable): `YYYY-MM-DD HH:MM UTC`
 */
export function formatShareLocalTimestamp(
  epochMs: number,
  opts?: LocalTimeFormatOptions,
): string | null {
  const num = Number(epochMs);
  if (!Number.isFinite(num) || num <= 0) return null;
  const d = new Date(num);
  if (Number.isNaN(d.getTime())) return null;

  if (opts?.forceUtcFallback) {
    return formatUtcShortFallback(num);
  }

  if (opts?.timeZone && !opts.disableIntl && typeof Intl !== "undefined" && Intl.DateTimeFormat) {
    try {
      const fmt = new Intl.DateTimeFormat("en-CA", {
        timeZone: opts.timeZone,
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
        hourCycle: "h23",
      });
      const parts = fmt.formatToParts(d);
      const getPart = (type: string) => parts.find((p) => p.type === type)?.value ?? "";
      const y = getPart("year");
      const mo = getPart("month");
      const da = getPart("day");
      const hhRaw = getPart("hour");
      const hh = hhRaw === "24" ? "00" : hhRaw;
      const mm = getPart("minute");
      const ss = getPart("second") || "00";
      if (y && mo && da && hh && mm) {
        const asUtcMs = Date.UTC(+y, +mo - 1, +da, +hh, +mm, +ss);
        const truncUtcMs = Math.floor(num / 1000) * 1000;
        const eastMin = Math.round((asUtcMs - truncUtcMs) / 60_000);
        const localStr = `${y}-${mo}-${da} ${hh}:${mm}`;
        const offStr = formatUtcOffsetLabel(eastMin);
        const iana = opts.disableIanaName ? "" : opts.timeZone.trim();
        if (iana && !isUtcZoneAlias(iana)) {
          return `${localStr} (${iana}, ${offStr})`;
        }
        return eastMin === 0 ? `${localStr} (UTC)` : `${localStr} (${offStr})`;
      }
    } catch {
      /* fall through to system Date offset path */
    }
  }

  let iana = "";
  if (!opts?.disableIntl && !opts?.disableIanaName) {
    try {
      if (typeof Intl !== "undefined" && Intl.DateTimeFormat) {
        iana = Intl.DateTimeFormat().resolvedOptions().timeZone || "";
      }
    } catch {
      iana = "";
    }
  }

  const offRaw = d.getTimezoneOffset();
  if (!Number.isFinite(offRaw)) {
    return formatUtcShortFallback(num);
  }
  const eastMin = -offRaw;
  const localStr = `${d.getFullYear()}-${pad2Num(d.getMonth() + 1)}-${pad2Num(d.getDate())} ${pad2Num(d.getHours())}:${pad2Num(d.getMinutes())}`;
  const offStr = formatUtcOffsetLabel(eastMin);
  if (iana && !isUtcZoneAlias(iana)) {
    return `${localStr} (${iana}, ${offStr})`;
  }
  return eastMin === 0 ? `${localStr} (UTC)` : `${localStr} (${offStr})`;
}

function buildTimeTagHtml(prefix: string, epochMs: number, renderedText?: string): string {
  const utcShort = formatUtcShortFallback(epochMs);
  const utcIso = formatUtcIsoTimestamp(epochMs);
  const body = escapeHtmlText(renderedText ?? `${prefix} ${utcShort}`);
  const titleAttr = escapeHtmlText(`${prefix} ${utcShort}`);
  return `<time class="mn-tnum" datetime="${utcIso}" title="${titleAttr}" data-mn-ts="${epochMs}" data-mn-ts-prefix="${escapeHtmlText(prefix)}">${body}</time>`;
}

function shouldShowUpdatedTimestamp(meta?: ShareTimestampPatchMeta): meta is ShareTimestampPatchMeta & { updated_at_ms: number } {
  if (!meta || typeof meta.updated_at_ms !== "number" || !Number.isFinite(meta.updated_at_ms) || meta.updated_at_ms <= 0) {
    return false;
  }
  const rev = Number(meta.revision ?? 1);
  if (rev > 1) return true;
  if (typeof meta.created_at_ms === "number" && Number.isFinite(meta.created_at_ms) && meta.created_at_ms > 0) {
    return meta.updated_at_ms > meta.created_at_ms + 1000;
  }
  return false;
}

function patchMetaRowStructure(rawHtml: string, meta?: ShareTimestampPatchMeta): string {
  if (!meta) return rawHtml;
  return rawHtml.replace(
    /(<header\s+class="mn-meta-row"[^>]*>)([\s\S]*?)(<\/header>)/i,
    (_full, openTag: string, inner: string, closeTag: string) => {
      let row = inner;

      if (shouldShowUpdatedTimestamp(meta) && !/data-mn-ts-prefix="Updated"/i.test(row) && !/>Updated\s+\d{4}-\d{2}-\d{2}/i.test(row)) {
        const updatedTag = buildTimeTagHtml("Updated", meta.updated_at_ms);
        if (/(<time\b[^>]*data-mn-ts-prefix="Shared"[^>]*>[\s\S]*?<\/time>)/i.test(row)) {
          row = row.replace(
            /(<time\b[^>]*data-mn-ts-prefix="Shared"[^>]*>[\s\S]*?<\/time>)/i,
            `$1${updatedTag}`,
          );
        } else if (/(<span\b[^>]*class="[^"]*\bmn-tnum\b[^"]*"[^>]*>Shared\s+[\s\S]*?<\/span>)/i.test(row)) {
          row = row.replace(
            /(<span\b[^>]*class="[^"]*\bmn-tnum\b[^"]*"[^>]*>Shared\s+[\s\S]*?<\/span>)/i,
            `$1${updatedTag}`,
          );
        } else {
          row = `${updatedTag}${row}`;
        }
      }

      if (meta.expires_at_ms !== undefined) {
        const nextExpiryHtml =
          meta.expires_at_ms === null
            ? "<span>No automatic expiry</span>"
            : typeof meta.expires_at_ms === "number" && meta.expires_at_ms > 0
              ? buildTimeTagHtml("Expires", meta.expires_at_ms)
              : null;
        if (nextExpiryHtml !== null) {
          if (/<time\b[^>]*data-mn-ts-prefix="Expires"[^>]*>[\s\S]*?<\/time>/i.test(row)) {
            row = row.replace(/<time\b[^>]*data-mn-ts-prefix="Expires"[^>]*>[\s\S]*?<\/time>/i, nextExpiryHtml);
          } else if (/<span\b[^>]*class="[^"]*\bmn-tnum\b[^"]*"[^>]*>Expires\s+[\s\S]*?<\/span>/i.test(row)) {
            row = row.replace(
              /<span\b[^>]*class="[^"]*\bmn-tnum\b[^"]*"[^>]*>Expires\s+[\s\S]*?<\/span>/i,
              nextExpiryHtml,
            );
          } else if (/<span>No automatic expiry<\/span>/i.test(row)) {
            row = row.replace(/<span>No automatic expiry<\/span>/i, nextExpiryHtml);
          }
        }
      }

      return `${openTag}${row}${closeTag}`;
    },
  );
}

/**
 * Localize both structured `<time data-mn-ts="...">` tags and legacy `<span class="mn-tnum">... UTC</span>`
 * metadata timestamps inside a showcase HTML string.
 */
export function localizeShareHtmlTimestamps(
  rawHtml: string,
  meta?: ShareTimestampPatchMeta,
  opts?: LocalTimeFormatOptions,
): string {
  let html = patchMetaRowStructure(rawHtml, meta);
  html = html.replace(
    /<time\b([^>]*?)\bdata-mn-ts="(-?\d+)"([^>]*)>[\s\S]*?<\/time>/gi,
    (full, pre: string, tsStr: string, post: string) => {
      const formatted = formatShareLocalTimestamp(Number(tsStr), opts);
      if (!formatted) return full;
      const pm = `${pre} ${post}`.match(/\bdata-mn-ts-prefix="([^"]*)"/i);
      const prefix = pm ? pm[1] : "";
      const label = escapeHtmlText(prefix ? `${prefix} ${formatted}` : formatted);
      return `<time${pre}data-mn-ts="${tsStr}"${post}>${label}</time>`;
    },
  );
  html = html.replace(
    /(<span\b[^>]*class="[^"]*\bmn-tnum\b[^"]*"[^>]*>)(Shared|Published|Updated|Expires)\s+(\d{4})-(\d{2})-(\d{2})\s+(\d{2}):(\d{2})\s+UTC(<\/span>)/gi,
    (full, openTag: string, prefix: string, y: string, mo: string, da: string, hh: string, mm: string, closeTag: string) => {
      const ms = Date.UTC(+y, +mo - 1, +da, +hh, +mm);
      const formatted = formatShareLocalTimestamp(ms, opts);
      return formatted ? `${openTag}${escapeHtmlText(`${prefix} ${formatted}`)}${closeTag}` : full;
    },
  );
  return html;
}

function patchFooterGithubLink(rawHtml: string): string {
  let html = rawHtml.replace(
    /(<footer\s+class="mn-footer"[^>]*>)([\s\S]*?)(<\/footer>)/i,
    (full, openTag: string, inner: string, closeTag: string) => {
      if (inner.includes(MYNOTE_GITHUB_URL) || !/<span>my-note<\/span>/i.test(inner)) {
        return full;
      }
      return `${openTag}${inner.replace(/<span>my-note<\/span>/i, FOOTER_GITHUB_LINK_HTML)}${closeTag}`;
    },
  );
  if (
    html.includes("mn-footer-link") &&
    !html.includes(".mn-footer-link{") &&
    !html.includes(".mn-footer-link {") &&
    /<\/head>/i.test(html)
  ) {
    html = html.replace(/<\/head>/i, `<style>${LEGACY_FOOTER_LINK_CSS}</style></head>`);
  }
  return html;
}

function patchPublicTopbarGithubLink(rawHtml: string): string {
  let html = rawHtml.replace(
    /(<header\s+class="mn-topbar"[^>]*>)([\s\S]*?)(<\/header>)/i,
    (full, openTag: string, inner: string, closeTag: string) => {
      if (inner.includes(MYNOTE_GITHUB_URL) || !/<div\s+class="mn-actions"[^>]*>/i.test(inner)) {
        return full;
      }
      return `${openTag}${inner.replace(
        /(<div\s+class="mn-actions"[^>]*>)/i,
        `$1${TOPBAR_PUBLIC_GITHUB_LINK_HTML}`,
      )}${closeTag}`;
    },
  );
  if (
    html.includes("mn-gh-link") &&
    !html.includes(".mn-gh-link{") &&
    !html.includes(".mn-gh-link {") &&
    /<\/head>/i.test(html)
  ) {
    html = html.replace(/<\/head>/i, `<style>${LEGACY_TOPBAR_LINK_CSS}</style></head>`);
  }
  return html;
}

/**
 * Upgrade already-published direct public share HTML (`mode === "public" && max_views === null`)
 * on `GET /s/:id` so legacy pre-timezone R2/S3 blobs and re-synced revisions hydrate in local timezone
 * while preserving exact `<meta http-equiv="Content-Security-Policy">` SHA-256 parity.
 */
export function upgradePublicHtmlForViewer(
  rawHtml: string,
  meta?: ShareTimestampPatchMeta,
): string {
  let html = patchMetaRowStructure(rawHtml, meta);
  html = patchPublicTopbarGithubLink(html);
  html = patchFooterGithubLink(html);
  let touchesLegacyHash = false;
  for (const legacyHash of LEGACY_PUBLIC_SCRIPT_HASHES) {
    if (html.includes(`sha256-${legacyHash}`)) {
      touchesLegacyHash = true;
      html = html.split(`sha256-${legacyHash}`).join(`sha256-${CURRENT_PUBLIC_VIEWER_JS_HASH}`);
    }
  }
  if (touchesLegacyHash) {
    html = html.replace(
      /<script>(?!\s*\{)[\s\S]*?<\/script>(?=\s*<\/body>)/i,
      () => `<script>${CURRENT_PUBLIC_VIEWER_JS}</script>`,
    );
  }
  return html;
}

export function buildPublicHtmlCsp(): string {
  const scriptSrc = TRUSTED_PUBLIC_SCRIPT_HASHES.map((h) => `'sha256-${h}'`).join(" ");
  return [
    "default-src 'none'",
    `script-src ${scriptSrc}`,
    "style-src 'unsafe-inline'",
    "img-src data:",
    "frame-ancestors 'none'",
    "base-uri 'none'",
    "object-src 'none'",
    "form-action 'none'",
  ].join("; ");
}

const LEGACY_IFRAME_STYLE_FIX =
  "html{scroll-behavior:smooth}@media(prefers-reduced-motion:reduce){html{scroll-behavior:auto}}.mn-article{overflow-wrap:anywhere}.mn-article :is(h1,h2,h3,h4,h5,h6)[id]{scroll-margin-top:24px}.mn-toc-rail{top:24px;max-height:calc(100vh - 48px);overflow-y:auto}.mn-toc-list a{overflow-wrap:anywhere}.mn-article li>ul,.mn-article li>ol{margin:.35em 0 .2em}.mn-article li.mn-task{flex-wrap:wrap;gap:0 8px}.mn-article li.mn-task>ul,.mn-article li.mn-task>ol{flex-basis:100%}";

// Pure transform keeping iframe srcdoc anchors, theme, embedded topbar, local-timezone timestamps, and legacy TOC CSS correct.
export function prepareIframeSrcdoc(
  rawHtml: string,
  palette: "warm" | "quartz",
  effectiveTheme: "light" | "dark",
  isPublicEmbedded = false,
  timeMeta?: ShareTimestampPatchMeta,
  timeOpts?: LocalTimeFormatOptions,
): string {
  let html = rawHtml;
  if (isPublicEmbedded) {
    html = html
      .replace(/<header\s+class="mn-topbar"[^>]*>[\s\S]*?<\/header>/i, "")
      .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, "");
  }
  html = localizeShareHtmlTimestamps(html, timeMeta, timeOpts);
  html = patchFooterGithubLink(html);
  html = html.replace(
    /<a\b([^>]*?)\bhref="#([^"]*)"([^>]*)>/gi,
    (_m, pre: string, frag: string, post: string) => {
      const attrs = `${pre} ${post}`
        .replace(/\s*\b(?:target|rel)=(?:"[^"]*"|'[^']*'|[^\s>]+)/gi, "")
        .trim();
      return `<a${attrs ? ` ${attrs}` : ""} href="about:srcdoc#${frag}">`;
    },
  );
  html = html.replace(/<html\b[^>]*>/i, (tag) => {
    let t = tag;
    t = /data-palette=/i.test(t)
      ? t.replace(/data-palette="(?:warm|quartz)"/i, `data-palette="${palette}"`)
      : t.replace(/>$/, ` data-palette="${palette}">`);
    t = /data-theme=/i.test(t)
      ? t.replace(/data-theme="(?:auto|light|dark)"/i, `data-theme="${effectiveTheme}"`)
      : t.replace(/>$/, ` data-theme="${effectiveTheme}">`);
    return t;
  });
  if (!/scroll-margin-top/i.test(html) && /<\/head>/i.test(html)) {
    html = html.replace(/<\/head>/i, `<style>${LEGACY_IFRAME_STYLE_FIX}</style></head>`);
  }
  return html;
}

export const GONE_HTML = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="auto">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="color-scheme" content="light dark">
  <meta name="referrer" content="no-referrer">
  <meta name="robots" content="noindex, nofollow, noarchive, nosnippet">
  <title>Link Unavailable · my-note</title>
  <style>
    :root { color-scheme: light; --sans: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", "Hiragino Sans GB", "Noto Sans SC", "Microsoft YaHei", system-ui, sans-serif; --mono: "SF Mono", "JetBrains Mono", "Cascadia Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, "PingFang SC", "Noto Sans Mono CJK SC", monospace; --bg: #F5F3EE; --card: #FFFFFF; --border: #DDD7CB; --text: #181715; --muted: #656056; --shadow: 0 0 0 1px rgba(0,0,0,0.065), 0 1px 2px -1px rgba(0,0,0,0.045), 0 2px 5px 0 rgba(0,0,0,0.025); }
    @media (prefers-color-scheme: dark) { :root[data-theme="auto"] { color-scheme: dark; --bg: #111110; --card: #1C1B19; --border: #2A2825; --text: #ECEAE4; --muted: #ACA79D; --shadow: 0 0 0 1px rgba(255,255,255,0.075), inset 0 1px 0 rgba(255,255,255,0.05); } }
    * { box-sizing: border-box; }
    html, body { margin: 0; padding: 0; background: var(--bg); color: var(--text); font-family: var(--sans); -webkit-font-smoothing: antialiased; -moz-osx-font-smoothing: grayscale; font-kerning: normal; text-autospace: normal; }
    body { min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 24px; }
    .card { width: 100%; max-width: 420px; padding: 28px; border-radius: 12px; background: var(--card); box-shadow: var(--shadow); }
    h1 { margin: 0 0 8px; font-size: 1.125rem; font-weight: 600; letter-spacing: -0.01em; text-wrap: balance; }
    p { margin: 0; font-size: 13.5px; line-height: 1.6; color: var(--muted); text-wrap: pretty; }
    .card-footer { margin-top: 20px; padding-top: 14px; border-top: 1px solid var(--border); display: flex; justify-content: flex-end; }
    .repo-link { display: inline-flex; align-items: center; gap: 6px; min-height: 24px; color: var(--muted); font-size: 12px; font-weight: 500; text-decoration: none; border-radius: 5px; }
    .repo-link:hover { color: var(--text); text-decoration: underline; text-underline-offset: 2px; }
    .repo-link:focus-visible { outline: 2px solid var(--text); outline-offset: 2px; }
  </style>
</head>
<body>
  <main class="card">
    <h1>Link unavailable</h1>
    <p>This shared note does not exist, has expired, reached its view limit, or was revoked by its author.</p>
    <footer class="card-footer">
      <a class="repo-link" href="${MYNOTE_GITHUB_URL}" target="_blank" rel="noopener noreferrer">${GITHUB_ICON_FOOTER_SVG}<span>my-note on GitHub</span></a>
    </footer>
  </main>
</body>
</html>`;

export interface DerivedWebCryptoKeys {
  dekBits: ArrayBuffer;
  fetchAuthB64: string;
}

function concatBytes(a: Uint8Array, b: Uint8Array): Uint8Array {
  const out = new Uint8Array(a.length + b.length);
  out.set(a, 0);
  out.set(b, a.length);
  return out;
}

function b64ToBytesLocal(s: string): Uint8Array {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function b64uToBytesLocal(s: string): Uint8Array {
  let b = s.replace(/-/g, "+").replace(/_/g, "/");
  while (b.length % 4) b += "=";
  return b64ToBytesLocal(b);
}

// Byte-exact parity with `crates/mynote-core/src/share/crypto.rs::derive_share_keys`.
export async function deriveShareKeysWebCrypto(
  masterKeyB64u: string,
  saltB64: string,
  hasPassword: boolean,
  password: string,
  iterations: number,
): Promise<DerivedWebCryptoKeys> {
  const enc = new TextEncoder();
  const masterKey = b64uToBytesLocal(masterKeyB64u);
  const salt = b64ToBytesLocal(saltB64);
  let dekBits: ArrayBuffer;
  let authBits: ArrayBuffer;
  if (hasPassword) {
    const ikm = concatBytes(masterKey, enc.encode(password));
    const pbkdf = await crypto.subtle.importKey("raw", ikm, "PBKDF2", false, ["deriveBits"]);
    const seed = await crypto.subtle.deriveBits(
      { name: "PBKDF2", hash: "SHA-256", salt, iterations },
      pbkdf,
      256,
    );
    const hk = await crypto.subtle.importKey("raw", seed, "HKDF", false, ["deriveBits"]);
    dekBits = await crypto.subtle.deriveBits(
      { name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: enc.encode("mynote-share-v1:dek") },
      hk,
      256,
    );
    authBits = await crypto.subtle.deriveBits(
      { name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: enc.encode("mynote-share-v1:fetch-auth") },
      hk,
      256,
    );
  } else {
    const hkBase = await crypto.subtle.importKey("raw", masterKey, "HKDF", false, ["deriveBits"]);
    dekBits = await crypto.subtle.deriveBits(
      { name: "HKDF", hash: "SHA-256", salt, info: enc.encode("mynote-share-v1:dek") },
      hkBase,
      256,
    );
    authBits = await crypto.subtle.deriveBits(
      { name: "HKDF", hash: "SHA-256", salt, info: enc.encode("mynote-share-v1:fetch-auth") },
      hkBase,
      256,
    );
  }
  return { dekBits, fetchAuthB64: bytesToB64(new Uint8Array(authBits)) };
}

export async function decryptSharePayloadWebCrypto(
  dekBits: ArrayBuffer,
  ivB64: string,
  aadJson: string,
  ctB64: string,
): Promise<{ title?: string; lang?: string; raw_md?: string; inner_html?: string }> {
  const enc = new TextEncoder();
  const dec = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false });
  const aesKey = await crypto.subtle.importKey("raw", dekBits, { name: "AES-GCM" }, false, ["decrypt"]);
  const plain = await crypto.subtle.decrypt(
    { name: "AES-GCM", iv: b64ToBytesLocal(ivB64), additionalData: enc.encode(aadJson), tagLength: 128 },
    aesKey,
    b64ToBytesLocal(ctB64),
  );
  return JSON.parse(dec.decode(plain));
}

function buildInlineViewerScript(shareId: string): string {
  const legacyStyleJson = JSON.stringify(LEGACY_IFRAME_STYLE_FIX);
  const ghUrlJson = JSON.stringify(MYNOTE_GITHUB_URL);
  const ghFooterHtmlJson = JSON.stringify(FOOTER_GITHUB_LINK_HTML);
  const ghFooterCssJson = JSON.stringify(LEGACY_FOOTER_LINK_CSS);
  const consumeUrlJson = JSON.stringify(`/v1/shares/${shareId}/consume`);
  return `(function(){
  "use strict";
  var root = document.documentElement;
  var meta = JSON.parse(document.getElementById("mn-meta").textContent || "{}");
  var unlockEl = document.getElementById("mn-unlock");
  var unlockTimesEl = document.getElementById("mn-unlock-times");
  var viewEl = document.getElementById("mn-view");
  var ctrlEl = document.getElementById("mn-controls");
  var pwdEl = document.getElementById("mn-pwd");
  var goBtn = document.getElementById("mn-go");
  var errEl = document.getElementById("mn-err");
  var noteEl = document.getElementById("mn-note");
  var subEl = document.getElementById("mn-sub");
  var titleEl = document.getElementById("mn-title");
  var revEl = document.getElementById("mn-rev");
  var modeBadgeEl = document.getElementById("mn-mode-badge");
  var shellTimeEl = document.getElementById("mn-shell-time");
  var btnPal = document.getElementById("mn-toggle-palette");
  var btnTheme = document.getElementById("mn-toggle-theme");
  var btnDownload = document.getElementById("mn-download-md");
  var btnCopyMd = document.getElementById("mn-copy-md");
  var frameEl = document.getElementById("mn-frame");
  var darkMedia = window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;
  var rawHtmlTemplate = "";
  var embeddedPublic = false;
  var currentRawMd = "";
  var currentTitle = "Shared Note";
  var legacyStyleFix = ${legacyStyleJson};
  var ghUrl = ${ghUrlJson};
  var ghFooterHtml = ${ghFooterHtmlJson};
  var ghFooterCss = ${ghFooterCssJson};
  var aadMeta = {};
  try { if (meta.aad_json) aadMeta = JSON.parse(meta.aad_json); } catch (_e) { aadMeta = {}; }
  var activeTimeMeta = {
    created_at_ms: meta.created_at_ms || aadMeta.created_at_ms || null,
    updated_at_ms: meta.updated_at_ms || null,
    expires_at_ms: meta.expires_at_ms !== undefined ? meta.expires_at_ms : (aadMeta.expires_at_ms !== undefined ? aadMeta.expires_at_ms : null),
    revision: meta.revision || aadMeta.revision || 1
  };
  function pad2(n){ return n < 10 ? "0" + n : String(n); }
  function escHtml(s){ return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;"); }
  function resolveIanaTz(){
    try {
      if (typeof Intl !== "undefined" && Intl.DateTimeFormat) {
        return Intl.DateTimeFormat().resolvedOptions().timeZone || "";
      }
    } catch (_e) {}
    return "";
  }
  function fmtUtcShort(ms){
    var d = new Date(ms);
    return d.getUTCFullYear() + "-" + pad2(d.getUTCMonth() + 1) + "-" + pad2(d.getUTCDate()) + " " + pad2(d.getUTCHours()) + ":" + pad2(d.getUTCMinutes()) + " UTC";
  }
  function fmtUtcIso(ms){
    var d = new Date(ms);
    return d.getUTCFullYear() + "-" + pad2(d.getUTCMonth() + 1) + "-" + pad2(d.getUTCDate()) + "T" + pad2(d.getUTCHours()) + ":" + pad2(d.getUTCMinutes()) + ":" + pad2(d.getUTCSeconds()) + "Z";
  }
  function fmtLocalTs(ms){
    var num = Number(ms);
    if (!isFinite(num) || num <= 0) return null;
    var d = new Date(num);
    if (isNaN(d.getTime())) return null;
    var iana = resolveIanaTz();
    var offRaw = d.getTimezoneOffset();
    if (!isFinite(offRaw)) return fmtUtcShort(num);
    var east = -offRaw;
    var sign = east >= 0 ? "+" : "-";
    var abs = Math.abs(east);
    var offStr = "UTC" + sign + pad2(Math.floor(abs / 60)) + ":" + pad2(abs % 60);
    var local = d.getFullYear() + "-" + pad2(d.getMonth() + 1) + "-" + pad2(d.getDate()) + " " + pad2(d.getHours()) + ":" + pad2(d.getMinutes());
    var isUtc = /^(?:UTC|Etc\\/UTC|Etc\\/GMT|Etc\\/Universal|GMT)$/i.test(iana);
    if (iana && !isUtc) return local + " (" + iana + ", " + offStr + ")";
    if (east === 0) return local + " (UTC)";
    return local + " (" + offStr + ")";
  }
  function hasDistinctUpdate(tm){
    if (!tm || typeof tm.updated_at_ms !== "number" || !isFinite(tm.updated_at_ms) || tm.updated_at_ms <= 0) return false;
    if (Number(tm.revision || 1) > 1) return true;
    if (typeof tm.created_at_ms === "number" && isFinite(tm.created_at_ms) && tm.created_at_ms > 0) {
      return tm.updated_at_ms > tm.created_at_ms + 1000;
    }
    return false;
  }
  function buildTimeTag(prefix, ms){
    var uShort = fmtUtcShort(ms);
    return '<time class="mn-tnum" datetime="' + fmtUtcIso(ms) + '" title="' + escHtml(prefix + " " + uShort) + '" data-mn-ts="' + String(ms) + '" data-mn-ts-prefix="' + escHtml(prefix) + '">' + escHtml(prefix + " " + uShort) + "</time>";
  }
  function localizeSrcdocTimestamps(rawHtml, tm){
    var html = String(rawHtml || "");
    if (tm) {
      html = html.replace(/(<header\\s+class="mn-meta-row"[^>]*>)([\\s\\S]*?)(<\\/header>)/i, function(_f, openT, inner, closeT){
        var row = inner;
        if (hasDistinctUpdate(tm) && !/data-mn-ts-prefix="Updated"/i.test(row) && !/>Updated\\s+\\d{4}-\\d{2}-\\d{2}/i.test(row)) {
          var uTag = buildTimeTag("Updated", tm.updated_at_ms);
          if (/(<time\\b[^>]*data-mn-ts-prefix="Shared"[^>]*>[\\s\\S]*?<\\/time>)/i.test(row)) {
            row = row.replace(/(<time\\b[^>]*data-mn-ts-prefix="Shared"[^>]*>[\\s\\S]*?<\\/time>)/i, "$1" + uTag);
          } else if (/(<span\\b[^>]*class="[^"]*\\bmn-tnum\\b[^"]*"[^>]*>Shared\\s+[\\s\\S]*?<\\/span>)/i.test(row)) {
            row = row.replace(/(<span\\b[^>]*class="[^"]*\\bmn-tnum\\b[^"]*"[^>]*>Shared\\s+[\\s\\S]*?<\\/span>)/i, "$1" + uTag);
          } else {
            row = uTag + row;
          }
        }
        if (tm.expires_at_ms !== undefined) {
          var expHtml = tm.expires_at_ms === null ? "<span>No automatic expiry</span>" : (typeof tm.expires_at_ms === "number" && tm.expires_at_ms > 0 ? buildTimeTag("Expires", tm.expires_at_ms) : null);
          if (expHtml !== null) {
            if (/<time\\b[^>]*data-mn-ts-prefix="Expires"[^>]*>[\\s\\S]*?<\\/time>/i.test(row)) {
              row = row.replace(/<time\\b[^>]*data-mn-ts-prefix="Expires"[^>]*>[\\s\\S]*?<\\/time>/i, expHtml);
            } else if (/<span\\b[^>]*class="[^"]*\\bmn-tnum\\b[^"]*"[^>]*>Expires\\s+[\\s\\S]*?<\\/span>/i.test(row)) {
              row = row.replace(/<span\\b[^>]*class="[^"]*\\bmn-tnum\\b[^"]*"[^>]*>Expires\\s+[\\s\\S]*?<\\/span>/i, expHtml);
            } else if (/<span>No automatic expiry<\\/span>/i.test(row)) {
              row = row.replace(/<span>No automatic expiry<\\/span>/i, expHtml);
            }
          }
        }
        return openT + row + closeT;
      });
    }
    html = html.replace(/<time\\b([^>]*?)\\bdata-mn-ts="(-?\\d+)"([^>]*)>[\\s\\S]*?<\\/time>/gi, function(full, pre, tsStr, post){
      var f = fmtLocalTs(Number(tsStr));
      if (!f) return full;
      var pm = (pre + " " + post).match(/\\bdata-mn-ts-prefix="([^"]*)"/i);
      var pref = pm ? pm[1] : "";
      return "<time" + pre + 'data-mn-ts="' + tsStr + '"' + post + ">" + escHtml((pref ? pref + " " : "") + f) + "</time>";
    });
    html = html.replace(/(<span\\b[^>]*class="[^"]*\\bmn-tnum\\b[^"]*"[^>]*>)(Shared|Published|Updated|Expires)\\s+(\\d{4})-(\\d{2})-(\\d{2})\\s+(\\d{2}):(\\d{2})\\s+UTC(<\\/span>)/gi, function(full, openT, pref, y, mo, da, hh, mm, closeT){
      var f = fmtLocalTs(Date.UTC(+y, +mo - 1, +da, +hh, +mm));
      return f ? (openT + escHtml(pref + " " + f) + closeT) : full;
    });
    return html;
  }
  function renderShellTimestamps(tm){
    var createdFmt = fmtLocalTs(tm.created_at_ms);
    var updatedFmt = hasDistinctUpdate(tm) ? fmtLocalTs(tm.updated_at_ms) : null;
    var expiresFmt = tm.expires_at_ms ? fmtLocalTs(tm.expires_at_ms) : null;
    var lines = [];
    if (createdFmt) lines.push("Shared " + createdFmt);
    if (updatedFmt) lines.push("Updated " + updatedFmt);
    if (expiresFmt) lines.push("Expires " + expiresFmt);
    if (unlockTimesEl) {
      if (lines.length > 0) {
        unlockTimesEl.innerHTML = lines.map(function(l){ return "<div>" + escHtml(l) + "</div>"; }).join("");
        unlockTimesEl.hidden = false;
      } else {
        unlockTimesEl.hidden = true;
      }
    }
    if (shellTimeEl) {
      var primary = updatedFmt ? ("Updated " + updatedFmt) : (createdFmt ? ("Shared " + createdFmt) : (expiresFmt ? ("Expires " + expiresFmt) : ""));
      if (primary) {
        shellTimeEl.textContent = primary;
        shellTimeEl.title = lines.join(" \\u00b7 ");
        shellTimeEl.hidden = false;
      } else {
        shellTimeEl.hidden = true;
      }
    }
  }
  renderShellTimestamps(activeTimeMeta);
  function showErr(m){ errEl.textContent = m; errEl.hidden = false; }
  function effectiveTheme(th){
    if (th === "light" || th === "dark") return th;
    return (darkMedia && darkMedia.matches) ? "dark" : "light";
  }
  function b64uToBytes(s){ var b = s.replace(/-/g, "+").replace(/_/g, "/"); while (b.length % 4) b += "="; var bin = atob(b); var u = new Uint8Array(bin.length); for (var i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i); return u; }
  function b64ToBytes(s){ var bin = atob(s); var u = new Uint8Array(bin.length); for (var i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i); return u; }
  function bytesToB64(u){ var bin = ""; for (var i = 0; i < u.length; i++) bin += String.fromCharCode(u[i]); return btoa(bin); }
  function concat(a, b){ var u = new Uint8Array(a.length + b.length); u.set(a, 0); u.set(b, a.length); return u; }
  function sanitizeFilename(title){
    var clean = String(title || "shared-note").replace(/[\\\\/:*?"<>|\\r\\n]+/g, "-").replace(/\\s+/g, "-").replace(/^-+|-+$/g, "").slice(0, 64);
    return (clean || "shared-note") + ".md";
  }
  function patchFooterGithubLink(rawHtml){
    var html = String(rawHtml || "").replace(/(<footer\\s+class="mn-footer"[^>]*>)([\\s\\S]*?)(<\\/footer>)/i, function(full, openT, inner, closeT){
      if (inner.indexOf(ghUrl) !== -1 || !/<span>my-note<\\/span>/i.test(inner)) return full;
      return openT + inner.replace(/<span>my-note<\\/span>/i, ghFooterHtml) + closeT;
    });
    if (html.indexOf("mn-footer-link") !== -1 && html.indexOf(".mn-footer-link{") === -1 && html.indexOf(".mn-footer-link {") === -1 && /<\\/head>/i.test(html)) {
      html = html.replace(/<\\/head>/i, "<style>" + ghFooterCss + "</style></head>");
    }
    return html;
  }
  function prepareSrcdoc(rawHtml, pal, effTheme, isPubEmb){
    var html = rawHtml || "";
    if (isPubEmb) {
      html = html.replace(/<header\\s+class="mn-topbar"[^>]*>[\\s\\S]*?<\\/header>/i, "").replace(/<script\\b[^>]*>[\\s\\S]*?<\\/script>/gi, "");
    }
    html = localizeSrcdocTimestamps(html, activeTimeMeta);
    html = patchFooterGithubLink(html);
    html = html.replace(/<a\\b([^>]*?)\\bhref="#([^"]*)"([^>]*)>/gi, function(_m, pre, frag, post){
      var attrs = (pre + " " + post).replace(/\\s*\\b(?:target|rel)=(?:"[^"]*"|'[^']*'|[^\\s>]+)/gi, "").trim();
      return "<a" + (attrs ? " " + attrs : "") + ' href="about:srcdoc#' + frag + '">';
    });
    html = html.replace(/<html\\b[^>]*>/i, function(tag){
      var t = tag;
      t = /data-palette=/i.test(t) ? t.replace(/data-palette="(?:warm|quartz)"/i, 'data-palette="' + pal + '"') : t.replace(/>$/, ' data-palette="' + pal + '">');
      t = /data-theme=/i.test(t) ? t.replace(/data-theme="(?:auto|light|dark)"/i, 'data-theme="' + effTheme + '"') : t.replace(/>$/, ' data-theme="' + effTheme + '">');
      return t;
    });
    if (!/scroll-margin-top/i.test(html) && /<\\/head>/i.test(html)) {
      html = html.replace(/<\\/head>/i, "<style>" + legacyStyleFix + "</style></head>");
    }
    return html;
  }
  function syncFrameTheme(){
    if (!rawHtmlTemplate) return;
    var pal = root.getAttribute("data-palette") === "quartz" ? "quartz" : "warm";
    var eff = effectiveTheme(root.getAttribute("data-theme") || "auto");
    frameEl.setAttribute("srcdoc", prepareSrcdoc(rawHtmlTemplate, pal, eff, embeddedPublic));
  }
  function extractInitialTheme(html){
    var mTag = String(html || "").match(/<html\\b[^>]*>/i);
    if (!mTag) return { pal: "warm", th: "auto" };
    var mp = mTag[0].match(/data-palette="(warm|quartz)"/i);
    var mt = mTag[0].match(/data-theme="(auto|light|dark)"/i);
    return { pal: mp ? mp[1].toLowerCase() : "warm", th: mt ? mt[1].toLowerCase() : "auto" };
  }
  function applyViewerState(opts){
    currentTitle = opts.title || "Shared Note";
    currentRawMd = typeof opts.rawMd === "string" ? opts.rawMd : "";
    rawHtmlTemplate = opts.html || "";
    embeddedPublic = Boolean(opts.isPublicEmbedded);
    var initTheme = extractInitialTheme(rawHtmlTemplate);
    var initialPal = initTheme.pal;
    var initialTh = initTheme.th;
    if (darkMedia && darkMedia.matches && initialTh === "light") {
      initialTh = "auto";
    }
    root.setAttribute("data-palette", initialPal);
    root.setAttribute("data-theme", initialTh);
    if (btnPal) btnPal.textContent = initialPal === "quartz" ? "Quartz" : "Warm";
    titleEl.textContent = currentTitle;
    document.title = currentTitle + " \\u00b7 my-note";
    revEl.textContent = "v" + String(opts.revision || meta.revision || 1);
    if (modeBadgeEl) modeBadgeEl.textContent = embeddedPublic ? "Public snapshot" : "Decrypted locally";
    renderShellTimestamps(activeTimeMeta);
    var hasRaw = currentRawMd.length > 0;
    if (btnCopyMd) btnCopyMd.hidden = !hasRaw;
    if (btnDownload) btnDownload.hidden = !hasRaw;
    syncFrameTheme();
    viewEl.hidden = false;
    unlockEl.hidden = true;
  }
  if (darkMedia && darkMedia.addEventListener) {
    darkMedia.addEventListener("change", function(){
      if ((root.getAttribute("data-theme") || "auto") === "auto") syncFrameTheme();
    });
  }
  if (btnPal) btnPal.addEventListener("click", function(){
    var next = (root.getAttribute("data-palette") || "warm") === "warm" ? "quartz" : "warm";
    root.setAttribute("data-palette", next);
    btnPal.textContent = next === "quartz" ? "Quartz" : "Warm";
    syncFrameTheme();
  });
  if (btnTheme) btnTheme.addEventListener("click", function(){
    var eff = effectiveTheme(root.getAttribute("data-theme") || "auto");
    root.setAttribute("data-theme", eff === "dark" ? "light" : "dark");
    syncFrameTheme();
  });
  if (btnCopyMd) btnCopyMd.addEventListener("click", function(){
    if (!currentRawMd || !navigator.clipboard || !navigator.clipboard.writeText) {
      btnCopyMd.textContent = "Unavailable";
      setTimeout(function(){ btnCopyMd.textContent = "Copy Markdown"; }, 1600);
      return;
    }
    navigator.clipboard.writeText(currentRawMd).then(function(){
      btnCopyMd.textContent = "Copied";
      setTimeout(function(){ btnCopyMd.textContent = "Copy Markdown"; }, 1600);
    }).catch(function(){
      btnCopyMd.textContent = "Copy failed";
      setTimeout(function(){ btnCopyMd.textContent = "Copy Markdown"; }, 1600);
    });
  });
  if (btnDownload) btnDownload.addEventListener("click", function(){
    if (!currentRawMd) return;
    var blob = new Blob([currentRawMd], { type: "text/markdown;charset=utf-8" });
    var a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = sanitizeFilename(currentTitle);
    a.click();
    setTimeout(function(){ URL.revokeObjectURL(a.href); }, 1000);
  });
  var isPublic = meta.mode === "public";
  var h = (location.hash || "").replace(/^#/, "");
  var m = h.match(/(?:^|&)k=([A-Za-z0-9_-]+)/);
  var masterKey = null;
  if (m) {
    try { masterKey = b64uToBytes(m[1]); } catch (_e) { masterKey = null; }
  }
  if (!isPublic) {
    if (!window.crypto || !window.crypto.subtle) { showErr("WebCrypto unavailable. Open over HTTPS."); return; }
    if (!masterKey || masterKey.length !== 32) { showErr("Missing or invalid decryption key in URL fragment (#k=...)."); return; }
  }
  async function readJsonSafe(resp){
    var text = await resp.text();
    try { return { ok: true, data: JSON.parse(text) }; } catch (_e) { return { ok: false, data: null }; }
  }
  function parsePublicMeta(pubHtml){
    var out = { title: "Shared Note", rawMd: "" };
    try {
      var doc = new DOMParser().parseFromString(pubHtml || "", "text/html");
      var t = (doc.title || "").replace(/\\s*\\u00b7\\s*my-note\\s*$/, "").trim();
      if (t) out.title = t;
      var rawEl = doc.getElementById("mn-raw-md");
      if (rawEl) {
        var txt = rawEl.textContent || "";
        if (rawEl.getAttribute("type") === "application/json") {
          try { var parsed = JSON.parse(txt); out.rawMd = typeof parsed === "string" ? parsed : txt; } catch (_e) { out.rawMd = txt; }
        } else {
          out.rawMd = txt;
        }
      }
    } catch (_e) {}
    return out;
  }
  async function reveal(){
    errEl.hidden = true;
    goBtn.disabled = true;
    goBtn.textContent = isPublic ? "Opening..." : "Decrypting...";
    try {
      var enc = new TextEncoder();
      var dec = new TextDecoder("utf-8", { fatal: true });
      if (isPublic) {
        var pubResp = await fetch(${consumeUrlJson}, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({}) });
        var pubParsed = await readJsonSafe(pubResp);
        if (!pubParsed.ok) { showErr("Unable to reach share service (HTTP " + String(pubResp.status) + ")."); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
        var pubData = pubParsed.data;
        if (!pubResp.ok || !pubData.ok) { showErr(pubResp.status === 410 ? "This link has expired or was revoked." : "Unable to open shared note."); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
        if (pubData.created_at_ms) activeTimeMeta.created_at_ms = pubData.created_at_ms;
        if (pubData.updated_at_ms) activeTimeMeta.updated_at_ms = pubData.updated_at_ms;
        if (pubData.expires_at_ms !== undefined) activeTimeMeta.expires_at_ms = pubData.expires_at_ms;
        if (pubData.revision) activeTimeMeta.revision = pubData.revision;
        var pm = parsePublicMeta(pubData.public_html || "");
        applyViewerState({ title: pm.title, rawMd: pm.rawMd, html: pubData.public_html || "", revision: pubData.revision, isPublicEmbedded: true });
        return;
      }
      var salt = b64ToBytes(meta.kdf_salt_b64);
      var dekBits, authBits;
      if (meta.has_password) {
        var pwd = pwdEl.value || "";
        if (!pwd.trim()) { showErr("Enter the share password."); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
        var ikm = concat(masterKey, enc.encode(pwd));
        var pbkdf = await crypto.subtle.importKey("raw", ikm, "PBKDF2", false, ["deriveBits"]);
        var seed = await crypto.subtle.deriveBits({ name: "PBKDF2", hash: "SHA-256", salt: salt, iterations: meta.kdf_iterations }, pbkdf, 256);
        var hk = await crypto.subtle.importKey("raw", seed, "HKDF", false, ["deriveBits"]);
        dekBits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: enc.encode("mynote-share-v1:dek") }, hk, 256);
        authBits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: enc.encode("mynote-share-v1:fetch-auth") }, hk, 256);
      } else {
        var hkBase = await crypto.subtle.importKey("raw", masterKey, "HKDF", false, ["deriveBits"]);
        dekBits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: salt, info: enc.encode("mynote-share-v1:dek") }, hkBase, 256);
        authBits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: salt, info: enc.encode("mynote-share-v1:fetch-auth") }, hkBase, 256);
      }
      var authB64 = bytesToB64(new Uint8Array(authBits));
      var resp = await fetch(${consumeUrlJson}, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ fetch_auth_b64: authB64 }) });
      var parsed = await readJsonSafe(resp);
      if (!parsed.ok) { showErr("Unable to reach share service (HTTP " + String(resp.status) + ")."); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
      var data = parsed.data;
      if (!resp.ok || !data.ok) { showErr(resp.status === 410 ? "This link has expired or was revoked." : (resp.status === 429 ? "Too many failed attempts." : "Wrong password or invalid key.")); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
      var aesKey = await crypto.subtle.importKey("raw", dekBits, { name: "AES-GCM" }, false, ["decrypt"]);
      var plainBuf = await crypto.subtle.decrypt({ name: "AES-GCM", iv: b64ToBytes(data.iv_b64), additionalData: enc.encode(data.aad_json), tagLength: 128 }, aesKey, b64ToBytes(data.ct_b64));
      var payload = JSON.parse(dec.decode(plainBuf));
      try {
        var decAad = JSON.parse(data.aad_json || "{}");
        if (!activeTimeMeta.created_at_ms && decAad.created_at_ms) activeTimeMeta.created_at_ms = decAad.created_at_ms;
      } catch (_e) {}
      if (data.created_at_ms) activeTimeMeta.created_at_ms = data.created_at_ms;
      if (data.updated_at_ms) activeTimeMeta.updated_at_ms = data.updated_at_ms;
      if (data.expires_at_ms !== undefined) activeTimeMeta.expires_at_ms = data.expires_at_ms;
      if (data.revision) activeTimeMeta.revision = data.revision;
      pwdEl.value = "";
      applyViewerState({ title: payload.title || "Shared Note", rawMd: payload.raw_md || "", html: payload.inner_html || "", revision: data.revision, isPublicEmbedded: false });
      if (meta.max_views === 1 && history.replaceState) { history.replaceState(null, "", location.pathname); }
    } catch (_e) {
      goBtn.disabled = false;
      goBtn.textContent = "Reveal";
      showErr("Decryption failed. Verify the link key and password.");
    }
  }
  if (isPublic) {
    subEl.textContent = "Click Reveal to open this shared note.";
    noteEl.textContent = meta.max_views === 1 ? "Burn-after-reading: revealing permanently deletes this copy from Cloudflare." : "Link preview bots do not consume views until you click Reveal.";
    ctrlEl.hidden = false;
    goBtn.addEventListener("click", function(){ void reveal(); });
    return;
  }
  var needsClick = Boolean(meta.has_password) || meta.max_views !== null;
  if (needsClick) {
    ctrlEl.hidden = false;
    if (meta.has_password) {
      subEl.textContent = "Enter the share password to decrypt locally in your browser.";
      pwdEl.hidden = false;
      pwdEl.addEventListener("keydown", function(ev){ if (ev.key === "Enter") { ev.preventDefault(); void reveal(); } });
    } else {
      subEl.textContent = "Click Reveal to decrypt this shared note locally in your browser.";
    }
    if (meta.max_views === 1) { noteEl.textContent = "Burn-after-reading: revealing permanently deletes this copy from Cloudflare."; }
    goBtn.addEventListener("click", function(){ void reveal(); });
  } else {
    void reveal();
  }
})();`;
}

export async function renderViewerShellResponse(
  shareId: string,
  meta: SharePublicMeta,
  baseHeaders: Record<string, string>,
): Promise<Response> {
  const scriptBody = buildInlineViewerScript(shareId);
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(scriptBody));
  const scriptHashB64 = bytesToB64(new Uint8Array(digest));
  const metaJson = JSON.stringify(meta).replace(/</g, "\\u003c");
  const csp = [
    "default-src 'none'",
    `script-src 'sha256-${scriptHashB64}'`,
    "style-src 'unsafe-inline'",
    "connect-src 'self'",
    "img-src data:",
    "frame-ancestors 'none'",
    "base-uri 'none'",
    "object-src 'none'",
    "form-action 'none'",
  ].join("; ");

  const html = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="auto">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="color-scheme" content="light dark">
  <meta name="referrer" content="no-referrer">
  <meta name="robots" content="noindex, nofollow, noarchive, nosnippet">
  <meta property="og:title" content="Shared Note">
  <title>Shared Note · my-note</title>
  <style>
    :root, :root[data-palette="warm"][data-theme="light"] { color-scheme: light; --bg: #F5F3EE; --bg-elev: #FAF8F4; --bg-card: #FFFFFF; --bg-inset: #EFECE5; --bg-hover: #EAE6DC; --border: #DDD7CB; --hairline: rgba(24,23,21,0.065); --text: #181715; --text-secondary: #4A463F; --text-muted: #656056; --accent: #2B527A; --accent-hover: #224364; --red: #B42828; --red-bg: rgba(180,40,40,0.09); --shadow: 0 0 0 1px rgba(0,0,0,0.065), 0 1px 2px -1px rgba(0,0,0,0.045), 0 2px 5px 0 rgba(0,0,0,0.025); }
    :root[data-palette="warm"][data-theme="dark"] { color-scheme: dark; --bg: #111110; --bg-elev: #171614; --bg-card: #1C1B19; --bg-inset: #131210; --bg-hover: #252320; --border: #2A2825; --hairline: rgba(255,255,255,0.075); --text: #ECEAE4; --text-secondary: #C4C0B7; --text-muted: #ACA79D; --accent: #3B6694; --accent-hover: #4976A6; --red: #F48585; --red-bg: rgba(244,133,133,0.13); --shadow: 0 0 0 1px rgba(255,255,255,0.075), inset 0 1px 0 rgba(255,255,255,0.05); }
    :root[data-palette="quartz"][data-theme="light"] { color-scheme: light; --bg: #F4F6F9; --bg-elev: #FAFBFD; --bg-card: #FFFFFF; --bg-inset: #EBEEF3; --bg-hover: #E3E7EE; --border: #D5DCE6; --hairline: rgba(15,23,42,0.065); --text: #12151C; --text-secondary: #434956; --text-muted: #646B7A; --accent: #2563EB; --accent-hover: #1D4ED8; --red: #BE2626; --red-bg: rgba(190,38,38,0.09); --shadow: 0 0 0 1px rgba(15,23,42,0.065), 0 1px 2px -1px rgba(15,23,42,0.045), 0 2px 5px 0 rgba(15,23,42,0.025); }
    :root[data-palette="quartz"][data-theme="dark"] { color-scheme: dark; --bg: #0F1115; --bg-elev: #15181E; --bg-card: #1B1F27; --bg-inset: #11141A; --bg-hover: #232834; --border: #29303D; --hairline: rgba(255,255,255,0.08); --text: #ECEFF5; --text-secondary: #C0C6D4; --text-muted: #9AA2B2; --accent: #2563EB; --accent-hover: #3B82F6; --red: #F87171; --red-bg: rgba(248,113,113,0.13); --shadow: 0 0 0 1px rgba(255,255,255,0.08), inset 0 1px 0 rgba(255,255,255,0.05); }
    @media (prefers-color-scheme: dark) {
      :root[data-palette="warm"][data-theme="auto"] { color-scheme: dark; --bg: #111110; --bg-elev: #171614; --bg-card: #1C1B19; --bg-inset: #131210; --bg-hover: #252320; --border: #2A2825; --hairline: rgba(255,255,255,0.075); --text: #ECEAE4; --text-secondary: #C4C0B7; --text-muted: #ACA79D; --accent: #3B6694; --accent-hover: #4976A6; --red: #F48585; --red-bg: rgba(244,133,133,0.13); --shadow: 0 0 0 1px rgba(255,255,255,0.075), inset 0 1px 0 rgba(255,255,255,0.05); }
      :root[data-palette="quartz"][data-theme="auto"] { color-scheme: dark; --bg: #0F1115; --bg-elev: #15181E; --bg-card: #1B1F27; --bg-inset: #11141A; --bg-hover: #232834; --border: #29303D; --hairline: rgba(255,255,255,0.08); --text: #ECEFF5; --text-secondary: #C0C6D4; --text-muted: #9AA2B2; --accent: #2563EB; --accent-hover: #3B82F6; --red: #F87171; --red-bg: rgba(248,113,113,0.13); --shadow: 0 0 0 1px rgba(255,255,255,0.08), inset 0 1px 0 rgba(255,255,255,0.05); }
    }
    :root { --sans: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", "Hiragino Sans GB", "Noto Sans SC", "Microsoft YaHei", system-ui, sans-serif; --mono: "SF Mono", "JetBrains Mono", "Cascadia Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, "PingFang SC", "Noto Sans Mono CJK SC", monospace; }
    * { box-sizing: border-box; }
    html, body { margin: 0; padding: 0; min-height: 100vh; background: var(--bg); color: var(--text); font-family: var(--sans); -webkit-font-smoothing: antialiased; -moz-osx-font-smoothing: grayscale; font-kerning: normal; text-autospace: normal; }
    [hidden] { display: none !important; }
    .wrap { min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 24px; }
    .card { width: 100%; max-width: 420px; background: var(--bg-card); border-radius: 12px; box-shadow: var(--shadow); padding: 28px; }
    h1 { margin: 0 0 8px; font-size: 1.125rem; font-weight: 600; letter-spacing: -0.01em; text-wrap: balance; }
    p { margin: 0 0 16px; font-size: 13px; color: var(--text-secondary); line-height: 1.55; text-wrap: pretty; }
    .row { display: flex; gap: 8px; }
    input { flex: 1; min-width: 0; height: 34px; padding: 0 11px; border-radius: 7px; border: 1px solid var(--border); background: var(--bg-card); color: var(--text); font-family: inherit; font-size: 13.5px; text-autospace: no-autospace; }
    .unlock-btn { height: 34px; padding: 0 14px; border-radius: 7px; border: 1px solid var(--accent); background: var(--accent); color: #fff; font-family: inherit; font-size: 13px; font-weight: 500; cursor: pointer; }
    .unlock-btn:hover { background: var(--accent-hover); }
    .unlock-btn:disabled { opacity: 0.55; cursor: not-allowed; }
    .err { margin-top: 12px; padding: 9px 12px; border-radius: 8px; border: 1px solid var(--red); background: var(--red-bg); color: var(--red); font-size: 12.5px; }
    .meta-times { display: flex; flex-direction: column; gap: 4px; margin: 0 0 16px; padding: 9px 12px; border-radius: 8px; border: 1px solid var(--border); background: var(--bg-elev); color: var(--text-muted); font-size: 12px; line-height: 1.45; font-variant-numeric: tabular-nums; }
    .notice { margin: 16px 0 0; padding: 9px 12px; border-radius: 8px; border: 1px solid var(--border); background: var(--bg-elev); color: var(--text-muted); font-size: 12px; line-height: 1.5; text-wrap: pretty; }
    .card-footer { margin-top: 16px; padding-top: 12px; border-top: 1px solid var(--hairline); display: flex; justify-content: flex-end; }
    .repo-link { display: inline-flex; align-items: center; gap: 6px; min-height: 24px; color: var(--text-muted); font-size: 12px; font-weight: 500; text-decoration: none; border-radius: 5px; }
    .repo-link:hover { color: var(--text); text-decoration: underline; text-underline-offset: 2px; }
    .repo-link:focus-visible, .gh-link:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
    .viewer { height: 100vh; height: 100dvh; display: flex; flex-direction: column; overflow: hidden; }
    .topbar { flex-shrink: 0; height: 48px; padding: 0 20px; display: flex; align-items: center; justify-content: space-between; gap: 12px; background: var(--bg-elev); border-bottom: 1px solid var(--border); font-size: 13px; }
    .brand { display: flex; align-items: center; gap: 8px; min-width: 0; flex: 1; }
    .brand-mark { display: inline-flex; align-items: center; justify-content: center; width: 22px; height: 22px; border-radius: 6px; background: var(--bg-inset); border: 1px solid var(--hairline); color: var(--text); font-weight: 600; font-size: 11px; flex-shrink: 0; }
    .brand-title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); font-weight: 500; line-height: 1.4; }
    .pill { padding: 2px 7px; border-radius: 999px; border: 1px solid var(--border); background: var(--bg-card); color: var(--text-muted); font-size: 11px; font-variant-numeric: tabular-nums; flex-shrink: 0; white-space: nowrap; }
    .actions { display: flex; align-items: center; gap: 6px; flex-shrink: 0; }
    .btn { display: inline-flex; align-items: center; height: 28px; padding: 0 10px; border-radius: 7px; border: 1px solid var(--border); background: var(--bg-card); color: var(--text-secondary); font-family: inherit; font-size: 12px; font-weight: 500; cursor: pointer; white-space: nowrap; }
    .btn:hover { background: var(--bg-hover); color: var(--text); }
    .btn-primary { background: var(--accent); border-color: var(--accent); color: #fff; }
    .btn-primary:hover { background: var(--accent-hover); color: #fff; }
    .gh-link { gap: 5px; text-decoration: none; }
    iframe { flex: 1; min-height: 0; width: 100%; border: 0; display: block; background: var(--bg); }
    @media (max-width: 820px) {
      #mn-shell-time { display: none; }
    }
    @media (max-width: 640px) {
      .topbar { padding: 0 12px; gap: 8px; }
      .brand-mark, #mn-mode-badge, #mn-toggle-palette, .gh-label { display: none; }
      .gh-link { min-width: 28px; padding: 0; justify-content: center; }
      .btn { padding: 0 8px; font-size: 11.5px; }
      input { font-size: 16px; }
    }
  </style>
</head>
<body>
  <main id="mn-unlock" class="wrap">
    <section class="card">
      <h1 id="mn-h">Shared Note</h1>
      <p id="mn-sub">Decrypting locally in your browser using the URL fragment key (#k=...).</p>
      <div id="mn-unlock-times" class="meta-times" hidden></div>
      <div id="mn-controls" class="row" hidden>
        <input id="mn-pwd" type="password" autocomplete="off" placeholder="Enter share password" hidden>
        <button id="mn-go" class="unlock-btn" type="button">Reveal</button>
      </div>
      <p id="mn-err" class="err" role="alert" hidden></p>
      <p id="mn-note" class="notice">Views are only counted when you reveal this note. Shared copies live outside local cryptographic shred control.</p>
      <footer class="card-footer">
        <a class="repo-link" href="${MYNOTE_GITHUB_URL}" target="_blank" rel="noopener noreferrer">${GITHUB_ICON_FOOTER_SVG}<span>my-note on GitHub</span></a>
      </footer>
    </section>
  </main>
  <section id="mn-view" class="viewer" hidden>
    <header class="topbar">
      <div class="brand">
        <span class="brand-mark">mn</span>
        <span id="mn-title" class="brand-title">Shared Note</span>
        <span id="mn-rev" class="pill">v1</span>
        <span id="mn-mode-badge" class="pill">Decrypted locally</span>
        <span id="mn-shell-time" class="pill" hidden></span>
      </div>
      <div class="actions">
        <a class="btn gh-link" href="${MYNOTE_GITHUB_URL}" target="_blank" rel="noopener noreferrer" aria-label="my-note on GitHub">${GITHUB_ICON_TOPBAR_SVG}<span class="gh-label">GitHub</span></a>
        <button type="button" id="mn-toggle-palette" class="btn">Warm</button>
        <button type="button" id="mn-toggle-theme" class="btn">Theme</button>
        <button type="button" id="mn-download-md" class="btn" hidden>.md</button>
        <button type="button" id="mn-copy-md" class="btn btn-primary" hidden>Copy Markdown</button>
      </div>
    </header>
    <iframe id="mn-frame" sandbox="allow-popups allow-popups-to-escape-sandbox" referrerpolicy="no-referrer" title="Shared note content"></iframe>
  </section>
  <script id="mn-meta" type="application/json">${metaJson}</script>
  <script>${scriptBody}</script>
</body>
</html>`;

  return new Response(html, {
    status: 200,
    headers: {
      "content-type": "text/html; charset=utf-8",
      "content-security-policy": csp,
      ...baseHeaders,
    },
  });
}

export function goneResponse(baseHeaders: Record<string, string>): Response {
  return new Response(GONE_HTML, {
    status: 410,
    headers: { "content-type": "text/html; charset=utf-8", ...baseHeaders },
  });
}
