import { t } from "../i18n";
import { createIcon } from "../icons";

export type FrontmatterValue =
  | { readonly kind: "bool"; readonly value: boolean }
  | { readonly kind: "number"; readonly raw: string }
  | { readonly kind: "list"; readonly items: readonly string[] }
  | { readonly kind: "code"; readonly value: string }
  | { readonly kind: "text"; readonly value: string }
  | { readonly kind: "empty" };

export interface FrontmatterField {
  readonly key: string;
  readonly value: FrontmatterValue;
}

export interface ParsedFrontmatter {
  readonly byteOffsetEnd: number;
  readonly body: string;
  readonly fields: readonly FrontmatterField[];
  readonly hasBody: boolean;
}

export interface FrontmatterSummary {
  readonly primaryTitle: string | null;
  readonly highlights: readonly FrontmatterField[];
}

const DEFAULT_EXPANDED_MAX_FIELDS = 4;
const SUMMARY_MAX_HIGHLIGHTS = 3;
const SUMMARY_VALUE_MAX_CHARS = 28;

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function displayPlain(value: FrontmatterValue): string {
  switch (value.kind) {
    case "bool":
      return value.value ? "true" : "false";
    case "number":
      return value.raw;
    case "list":
      return value.items.join(", ");
    case "code":
    case "text":
      return (value.value.split(/\r?\n/, 1)[0] ?? "").trim();
    case "empty":
      return "";
  }
}

function isValueEmpty(value: FrontmatterValue): boolean {
  switch (value.kind) {
    case "empty":
      return true;
    case "list":
      return value.items.length === 0;
    case "number":
      return value.raw.trim().length === 0;
    case "code":
    case "text":
      return value.value.trim().length === 0;
    case "bool":
      return false;
  }
}

function truncateChars(raw: string, maxChars: number): string {
  const chars = Array.from(raw);
  if (chars.length <= maxChars || maxChars <= 1) {
    return raw;
  }
  return `${chars.slice(0, maxChars - 1).join("")}…`;
}

function parseQuotedPrefix(
  s: string,
  quote: '"' | "'",
): { value: string; rest: string } | null {
  if (!s.startsWith(quote)) {
    return null;
  }
  let out = "";
  let i = 1;
  while (i < s.length) {
    const ch = s[i];
    if (quote === '"') {
      if (ch === "\\" && i + 1 < s.length) {
        const esc = s[i + 1];
        if (esc === '"') out += '"';
        else if (esc === "\\") out += "\\";
        else if (esc === "n") out += "\n";
        else if (esc === "r") out += "\r";
        else if (esc === "t") out += "\t";
        else out += `\\${esc}`;
        i += 2;
        continue;
      }
      if (ch === '"') {
        return { value: out, rest: s.slice(i + 1) };
      }
    } else if (ch === "'") {
      if (s[i + 1] === "'") {
        out += "'";
        i += 2;
        continue;
      }
      return { value: out, rest: s.slice(i + 1) };
    }
    out += ch;
    i += 1;
  }
  return null;
}

function unquoteScalar(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.startsWith('"')) {
    const parsed = parseQuotedPrefix(trimmed, '"');
    if (parsed && parsed.rest.trim() === "") {
      return parsed.value;
    }
  }
  if (trimmed.startsWith("'")) {
    const parsed = parseQuotedPrefix(trimmed, "'");
    if (parsed && parsed.rest.trim() === "") {
      return parsed.value;
    }
  }
  return trimmed;
}

function stripInlineComment(raw: string): string {
  let inSingle = false;
  let inDouble = false;
  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i];
    if (inDouble) {
      if (ch === "\\" && i + 1 < raw.length) {
        i += 1;
        continue;
      }
      if (ch === '"') inDouble = false;
      continue;
    }
    if (inSingle) {
      if (ch === "'") {
        if (raw[i + 1] === "'") {
          i += 1;
          continue;
        }
        inSingle = false;
      }
      continue;
    }
    if (ch === '"' && i === 0) inDouble = true;
    else if (ch === "'" && i === 0) inSingle = true;
    else if (ch === "#" && i > 0 && (raw[i - 1] === " " || raw[i - 1] === "\t")) {
      return raw.slice(0, i);
    }
  }
  return raw;
}

function parseMappingKeyValue(line: string): { key: string; rest: string } | null {
  if (line.startsWith('"') || line.startsWith("'")) {
    const parsed = parseQuotedPrefix(line, line[0] as '"' | "'");
    if (!parsed) return null;
    const afterQuote = parsed.rest.replace(/^[ \t]+/, "");
    if (!afterQuote.startsWith(":")) return null;
    const afterColon = afterQuote.slice(1);
    if (afterColon.length > 0 && afterColon[0] !== " " && afterColon[0] !== "\t") {
      return null;
    }
    if (parsed.value.trim() === "") return null;
    return { key: parsed.value, rest: afterColon };
  }
  if (line.startsWith("- ") || line.startsWith("? ") || line.startsWith(": ")) {
    return null;
  }
  const colonIdx = line.indexOf(":");
  if (colonIdx === -1) return null;
  const afterColon = line.slice(colonIdx + 1);
  if (afterColon.length > 0 && afterColon[0] !== " " && afterColon[0] !== "\t") {
    return null;
  }
  const key = line.slice(0, colonIdx).trim();
  if (!key || /[\[\]{}#\s]/.test(key)) {
    return null;
  }
  return { key, rest: afterColon };
}

type Chomp = "strip" | "clip" | "keep";

function parseBlockScalarHeader(raw: string): { folded: boolean; chomp: Chomp } | null {
  if (!raw.startsWith("|") && !raw.startsWith(">")) {
    return null;
  }
  const folded = raw[0] === ">";
  let chomp: Chomp = "clip";
  let seenDigit = false;
  let seenChomp = false;
  for (let i = 1; i < raw.length; i += 1) {
    const ch = raw[i];
    if (ch === "-" && !seenChomp) {
      chomp = "strip";
      seenChomp = true;
    } else if (ch === "+" && !seenChomp) {
      chomp = "keep";
      seenChomp = true;
    } else if (ch >= "1" && ch <= "9" && !seenDigit) {
      seenDigit = true;
    } else if (ch === " " || ch === "\t") {
      break;
    } else {
      return null;
    }
  }
  return { folded, chomp };
}

function dedentBlockLines(lines: readonly string[], folded: boolean): string {
  let minIndent = Infinity;
  for (const line of lines) {
    if (line.trim().length === 0) continue;
    let indent = 0;
    while (indent < line.length && (line[indent] === " " || line[indent] === "\t")) {
      indent += 1;
    }
    if (indent < minIndent) minIndent = indent;
  }
  if (!Number.isFinite(minIndent)) minIndent = 0;
  const trimmed = lines.map((line) => (line.trim().length === 0 ? "" : line.slice(minIndent)));
  if (!folded) {
    return trimmed.join("\n");
  }
  let out = "";
  for (let i = 0; i < trimmed.length; i += 1) {
    const line = trimmed[i];
    if (line === "") {
      out += "\n";
    } else {
      if (i > 0 && out.length > 0 && !out.endsWith("\n")) {
        out += " ";
      }
      out += line;
    }
  }
  return out;
}

function tryParseBlockSequence(lines: readonly string[]): string[] | null {
  const items: string[] = [];
  let sawItem = false;
  for (const line of lines) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    let itemRaw: string;
    if (trimmed.startsWith("- ")) itemRaw = trimmed.slice(2);
    else if (trimmed === "-") itemRaw = "";
    else return null;
    sawItem = true;
    items.push(unquoteScalar(stripInlineComment(itemRaw).trim()));
  }
  return sawItem ? items : null;
}

function parseFlowList(raw: string): string[] | null {
  if (!raw.startsWith("[") || !raw.endsWith("]")) return null;
  const inner = raw.slice(1, -1).trim();
  if (!inner) return [];
  const items: string[] = [];
  let buf = "";
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < inner.length; i += 1) {
    const ch = inner[i];
    if (quote) {
      if (quote === '"' && ch === "\\" && i + 1 < inner.length) {
        const esc = inner[i + 1];
        if (esc === '"') buf += '"';
        else if (esc === "\\") buf += "\\";
        else if (esc === "n") buf += "\n";
        else if (esc === "t") buf += "\t";
        else buf += esc;
        i += 1;
        continue;
      }
      if (ch === quote) {
        if (quote === "'" && inner[i + 1] === "'") {
          buf += "'";
          i += 1;
          continue;
        }
        quote = null;
        continue;
      }
      buf += ch;
      continue;
    }
    if ((ch === '"' || ch === "'") && buf.trim() === "") {
      buf = "";
      quote = ch;
    } else if (ch === ",") {
      const item = buf.trim();
      if (item) items.push(item);
      buf = "";
    } else {
      buf += ch;
    }
  }
  if (quote) return null;
  const tail = buf.trim();
  if (tail) items.push(tail);
  return items;
}

function isNumericScalar(s: string): boolean {
  return /^-?\d+(?:\.\d+)?$/.test(s);
}

const TECHNICAL_KEYS = new Set([
  "schema",
  "cron",
  "timezone",
  "tz",
  "id",
  "policy",
  "mode",
  "slug",
  "version",
  "lang",
  "type",
  "status",
  "model",
  "schedule",
  "channel",
  "target",
  "name",
]);

const PROSE_KEYS = new Set(["title", "description", "summary", "note", "notes"]);

function isCodeScalar(key: string, value: string): boolean {
  const k = key.toLowerCase();
  if (PROSE_KEYS.has(k) || value.includes("\n") || !/^[\x00-\x7F]*$/.test(value)) {
    return false;
  }
  if (value.startsWith("http://") || value.startsWith("https://")) {
    return false;
  }
  if (
    TECHNICAL_KEYS.has(k) ||
    k.endsWith("_id") ||
    k.endsWith("_policy") ||
    k.endsWith("_mode")
  ) {
    return true;
  }
  const fields = value.trim().split(/\s+/);
  if (
    (fields.length === 5 || fields.length === 6) &&
    fields.every((f) => /^[0-9*/,-]+$/.test(f))
  ) {
    return true;
  }
  if (
    fields.length === 1 &&
    (value.includes("/") || value.includes("_") || /^\d{4}-\d{2}-\d{2}/.test(value))
  ) {
    return true;
  }
  return false;
}

function classifyInlineValue(key: string, raw: string): FrontmatterValue {
  if (!raw) return { kind: "empty" };
  if (raw.startsWith("[") && raw.endsWith("]")) {
    const items = parseFlowList(raw);
    if (items !== null) {
      return items.length === 0 ? { kind: "empty" } : { kind: "list", items };
    }
  }
  const isQuoted =
    raw.length >= 2 &&
    ((raw.startsWith('"') && raw.endsWith('"')) ||
      (raw.startsWith("'") && raw.endsWith("'")));
  const unquoted = unquoteScalar(raw);
  if (!isQuoted) {
    const lower = unquoted.toLowerCase();
    if (lower === "null" || lower === "~") return { kind: "empty" };
    if (lower === "true" || lower === "false") {
      return { kind: "bool", value: lower === "true" };
    }
    if (isNumericScalar(unquoted)) {
      return { kind: "number", raw: unquoted };
    }
  }
  if (!unquoted) return { kind: "empty" };
  if (isCodeScalar(key, unquoted)) {
    return { kind: "code", value: unquoted };
  }
  return { kind: "text", value: unquoted };
}

function parseYamlBody(rawYaml: string): FrontmatterField[] | null {
  const lines = rawYaml.split(/\r?\n/);
  const fields: FrontmatterField[] = [];
  let idx = 0;

  while (idx < lines.length) {
    const line = lines[idx];
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) {
      idx += 1;
      continue;
    }
    if (line[0] === " " || line[0] === "\t") {
      return null;
    }
    const entry = parseMappingKeyValue(line);
    if (!entry) return null;
    idx += 1;

    const restStart = entry.rest.replace(/^[ \t]+/, "");
    let value: FrontmatterValue;
    if (!restStart || restStart.startsWith("#")) {
      const blockLines: string[] = [];
      while (idx < lines.length) {
        const next = lines[idx];
        const nt = next.trim();
        if (!nt) {
          blockLines.push("");
          idx += 1;
          continue;
        }
        if (
          next[0] === " " ||
          next[0] === "\t" ||
          (nt.startsWith("- ") && !nt.includes(": ")) ||
          nt === "-"
        ) {
          blockLines.push(next);
          idx += 1;
          continue;
        }
        break;
      }
      while (blockLines.length > 0 && blockLines[blockLines.length - 1] === "") {
        blockLines.pop();
      }
      if (blockLines.length === 0) {
        value = { kind: "empty" };
      } else {
        const seq = tryParseBlockSequence(blockLines);
        if (seq) {
          value = { kind: "list", items: seq };
        } else {
          const dedented = dedentBlockLines(blockLines, false);
          value = dedented.trim() ? { kind: "text", value: dedented } : { kind: "empty" };
        }
      }
    } else {
      const header = parseBlockScalarHeader(restStart);
      if (header) {
        const blockLines: string[] = [];
        while (idx < lines.length) {
          const next = lines[idx];
          if (!next.trim() || next[0] === " " || next[0] === "\t") {
            blockLines.push(next.trim() ? next : "");
            idx += 1;
          } else {
            break;
          }
        }
        let text = dedentBlockLines(blockLines, header.folded);
        text = text.replace(/\n+$/, "");
        value = text ? { kind: "text", value: text } : { kind: "empty" };
      } else {
        const cleaned = stripInlineComment(restStart).trim();
        value = classifyInlineValue(entry.key, cleaned);
      }
    }
    fields.push({ key: entry.key, value });
  }

  return fields.length > 0 ? fields : null;
}

export function parseLeadingFrontmatter(source: string): ParsedFrontmatter | null {
  if (!source) return null;
  const parts = source.split(/(\r?\n)/);
  const firstLine = (parts[0] ?? "").replace(/^\uFEFF/, "").replace(/[ \t]+$/, "");
  if (firstLine !== "---") {
    return null;
  }

  let closeLinePartIdx = -1;
  let offset = (parts[0]?.length ?? 0) + (parts[1]?.length ?? 0);
  const bodyStart = offset;
  let bodyEnd = bodyStart;

  for (let i = 2; i < parts.length; i += 2) {
    const lineText = parts[i] ?? "";
    const trimmed = lineText.replace(/[ \t]+$/, "");
    if (trimmed === "---" || trimmed === "...") {
      closeLinePartIdx = i;
      bodyEnd = offset;
      offset += lineText.length + (parts[i + 1]?.length ?? 0);
      break;
    }
    offset += lineText.length + (parts[i + 1]?.length ?? 0);
  }
  if (closeLinePartIdx === -1) {
    return null;
  }

  const rawYaml = source.slice(bodyStart, bodyEnd);
  const fields = parseYamlBody(rawYaml);
  if (!fields) {
    return null;
  }

  const body = source.slice(offset);
  return {
    byteOffsetEnd: offset,
    body,
    fields,
    hasBody: body.trim().length > 0,
  };
}

export function frontmatterDefaultExpanded(fm: ParsedFrontmatter): boolean {
  return !fm.hasBody || fm.fields.length <= DEFAULT_EXPANDED_MAX_FIELDS;
}

function highlightPriority(field: FrontmatterField): number {
  const k = field.key.toLowerCase();
  if (
    (k === "enabled" ||
      k === "active" ||
      k === "draft" ||
      k === "published" ||
      k === "archived") &&
    field.value.kind === "bool"
  ) {
    return 0;
  }
  if (
    k === "status" ||
    k === "type" ||
    k === "schema" ||
    k === "cron" ||
    k === "schedule" ||
    k === "date" ||
    k === "published" ||
    k === "updated" ||
    k === "author" ||
    k === "tags" ||
    k === "category" ||
    k === "categories" ||
    k === "policy" ||
    k === "model" ||
    k === "version" ||
    k === "lang"
  ) {
    return 1;
  }
  if (field.value.kind === "bool") return 2;
  return 3;
}

export function summarizeFrontmatter(fm: ParsedFrontmatter): FrontmatterSummary {
  let titleIdx = -1;
  let primaryTitle: string | null = null;
  for (const target of ["title", "name"]) {
    const foundIdx = fm.fields.findIndex(
      (f) => f.key.toLowerCase() === target && !isValueEmpty(f.value),
    );
    if (foundIdx !== -1) {
      const plain = displayPlain(fm.fields[foundIdx].value);
      if (plain) {
        titleIdx = foundIdx;
        primaryTitle = plain;
        break;
      }
    }
  }

  const ranked = fm.fields
    .map((field, idx) => ({ field, idx, prio: highlightPriority(field) }))
    .filter(({ field, idx }) => idx !== titleIdx && !isValueEmpty(field.value))
    .sort((a, b) => a.prio - b.prio || a.idx - b.idx);

  return {
    primaryTitle,
    highlights: ranked.slice(0, SUMMARY_MAX_HIGHLIGHTS).map((r) => r.field),
  };
}

function renderValueHtml(
  value: FrontmatterValue,
  sanitizeHref: (raw: string | null | undefined) => string | null,
): string {
  switch (value.kind) {
    case "bool":
      return value.value
        ? '<span class="md-fm-bool md-fm-bool-true">true</span>'
        : '<span class="md-fm-bool md-fm-bool-false">false</span>';
    case "number":
      return `<code class="md-fm-num">${escapeHtml(value.raw)}</code>`;
    case "code":
      return value.value.includes(" ")
        ? `<code class="md-fm-code md-fm-code-pill">${escapeHtml(value.value)}</code>`
        : `<code class="md-fm-code">${escapeHtml(value.value)}</code>`;
    case "list":
      return `<span class="md-fm-tags">${value.items
        .map((item) => `<span class="md-fm-tag">${escapeHtml(item)}</span>`)
        .join("")}</span>`;
    case "text": {
      const safeUrl = sanitizeHref(value.value.trim());
      if (safeUrl && (safeUrl.startsWith("http://") || safeUrl.startsWith("https://"))) {
        return `<a href="${escapeHtml(safeUrl)}" rel="noopener noreferrer" target="_blank">${escapeHtml(value.value)}</a>`;
      }
      return escapeHtml(value.value).replace(/\n/g, "<br />");
    }
    case "empty":
      return '<span class="md-fm-empty">—</span>';
  }
}

/**
 * Emit strictly CSP/DOMPurify-safe semantic HTML (no `<button>`, `<svg>`, or inline styles).
 * `mountMarkdownPreview` progressively enhances the header into an accessible collapsible toggle.
 */
export function renderFrontmatterHtml(
  fm: ParsedFrontmatter,
  sanitizeHref: (raw: string | null | undefined) => string | null,
): string {
  const rows = fm.fields
    .map(
      (field) =>
        `<div class="md-fm-row"><dt class="md-fm-key">${escapeHtml(field.key)}</dt><dd class="md-fm-val">${renderValueHtml(field.value, sanitizeHref)}</dd></div>`,
    )
    .join("");
  return `<div class="md-frontmatter"><dl class="md-fm-list">${rows}</dl></div>\n`;
}

function createSummaryPillEl(field: FrontmatterField): HTMLSpanElement {
  const pill = document.createElement("span");
  if (field.value.kind === "bool") {
    pill.className = field.value.value
      ? "md-fm-pill md-fm-pill-true"
      : "md-fm-pill md-fm-pill-false";
    pill.textContent = `${field.key}: ${field.value.value ? "true" : "false"}`;
    return pill;
  }
  const plain = truncateChars(displayPlain(field.value), SUMMARY_VALUE_MAX_CHARS);
  pill.className =
    field.value.kind === "code" || field.value.kind === "number"
      ? "md-fm-pill md-fm-pill-mono"
      : "md-fm-pill";
  pill.textContent = plain;
  return pill;
}

export function hydrateFrontmatterPreview(
  previewRoot: HTMLElement,
  fm: ParsedFrontmatter,
  cleanups: Array<() => void>,
  localeRefreshes: Array<() => void>,
): void {
  const container = previewRoot.querySelector(".md-frontmatter") as HTMLDivElement | null;
  if (!container) return;

  const summary = summarizeFrontmatter(fm);
  let expanded = frontmatterDefaultExpanded(fm);

  const toggleBtn = document.createElement("button");
  toggleBtn.type = "button";
  toggleBtn.className = "md-fm-toggle";
  toggleBtn.title = t("md.frontmatterToggle");
  toggleBtn.setAttribute("aria-expanded", expanded ? "true" : "false");

  const lead = document.createElement("span");
  lead.className = "md-fm-header-lead";

  const chevronSlot = document.createElement("span");
  chevronSlot.className = "md-fm-chevron";

  const titleEl = document.createElement("span");
  titleEl.className = summary.primaryTitle ? "md-fm-title md-fm-title-mono" : "md-fm-title";
  titleEl.textContent = summary.primaryTitle ?? t("md.frontmatterTitle");

  const summaryWrap = document.createElement("span");
  summaryWrap.className = "md-fm-summary";
  for (const field of summary.highlights) {
    summaryWrap.appendChild(createSummaryPillEl(field));
  }

  lead.append(chevronSlot, titleEl, summaryWrap);

  const countEl = document.createElement("span");
  countEl.className = "md-fm-count";
  const updateCount = (): void => {
    countEl.textContent = t("md.frontmatterFields").replace(
      "{count}",
      String(fm.fields.length),
    );
  };
  updateCount();

  toggleBtn.append(lead, countEl);

  const syncVisualState = (): void => {
    container.classList.toggle("md-frontmatter-collapsed", !expanded);
    toggleBtn.setAttribute("aria-expanded", expanded ? "true" : "false");
    summaryWrap.hidden = expanded;
    chevronSlot.replaceChildren(
      createIcon(expanded ? "chevron-down" : "chevron-right", "xs"),
    );
  };
  syncVisualState();

  const onToggle = (): void => {
    expanded = !expanded;
    syncVisualState();
  };
  toggleBtn.addEventListener("click", onToggle);
  cleanups.push(() => toggleBtn.removeEventListener("click", onToggle));
  localeRefreshes.push(() => {
    toggleBtn.title = t("md.frontmatterToggle");
    if (!summary.primaryTitle) {
      titleEl.textContent = t("md.frontmatterTitle");
    }
    updateCount();
  });

  container.insertBefore(toggleBtn, container.firstChild);
}
