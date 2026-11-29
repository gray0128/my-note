/**
 * Safe declarative `DeclarativeView` & `PluginResult` renderers (`M5-P3`, `SEC-10`).
 *
 * Security invariants:
 * - Zero `innerHTML` with unsanitized strings across all 6 `DeclarativeView` kinds:
 *   1. `markdown` -> delegates to `mountMarkdownPreview` (DOMPurify + strict tag/attr allowlist + external image block)
 *   2. `mermaid` -> delegates to `mountDiagramWidget` (lazy Pele pure SVG + `sanitizeRenderedSvg` stripping `<foreignObject>`, `<script>`, `style=`, `on*`)
 *   3. `diff` -> `computeLineDiff` + pure `document.createElement` / `textContent`
 *   4. `table` -> pure `document.createElement("table" | "th" | "td")` / `textContent` + TSV/Markdown copy
 *   5. `kv` -> pure `<dl>` / `<dt>` / `<dd>` via `textContent` + per-value & JSON copy
 *   6. `code` -> pure `<pre><code>` via `textContent` + Lezer token spans with validated `tok-*` class names
 * - Zero inline `style=` attributes anywhere in rendered DOM (strict CSP compatibility in Chromium & WebKit).
 * - Views opened from unlocked Tier 2 blocks are scrubbed immediately on `scrubIfTier2()` (Vault lock / `visibilitychange`).
 */

import { t } from "../i18n";
import { createIcon, createIconSwap } from "../icons";
import { mountDiagramWidget, type DiagramRenderer, type DiagramWidgetHandle } from "../render/diagram";
import { computeLineDiff } from "../render/diff";
import { mountMarkdownPreview, type MountedMarkdownPreview } from "../render/markdown";
import type { DeclarativeView, KvEntry } from "../types";

const SAFE_TOKEN_CLASS_RE = /^tok-[a-z0-9-]+(?:\s+tok-[a-z0-9-]+)*$/;

export interface RenderDeclarativeViewOptions {
  readonly isTier2?: boolean;
  readonly onFeedback?: (msg: string, isError?: boolean) => void;
  readonly diagramRenderer?: DiagramRenderer;
}

export interface MountedDeclarativeView {
  destroy(): void;
  refreshLocale?(): void;
}

async function copyTextSafe(text: string): Promise<boolean> {
  if (typeof navigator === "undefined" || !navigator.clipboard?.writeText) {
    return false;
  }
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

function createCopyButton(
  label: string,
  extraClass: string,
  getText: () => string,
  successMsg: () => string,
  onFeedback?: (msg: string, isError?: boolean) => void,
): { button: HTMLButtonElement; dispose: () => void } {
  let timer: ReturnType<typeof setTimeout> | null = null;
  const button = document.createElement("button");
  button.type = "button";
  button.className = `btn btn-icon btn-has-icon copy-button ${extraClass}`.trim();
  const labelEl = document.createElement("span");
  labelEl.className = "copy-btn-label";
  labelEl.textContent = label;
  button.append(createIconSwap("copy", "check", "xs"), labelEl);
  button.addEventListener("click", () => {
    void copyTextSafe(getText()).then((ok) => {
      if (timer !== null) clearTimeout(timer);
      button.removeAttribute("data-copied");
      button.removeAttribute("data-failed");
      button.setAttribute(ok ? "data-copied" : "data-failed", "");
      timer = setTimeout(() => {
        button.removeAttribute("data-copied");
        button.removeAttribute("data-failed");
        timer = null;
      }, 1600);
      onFeedback?.(ok ? successMsg() : t("md.copyFailed"), !ok);
    });
  });
  return {
    button,
    dispose: () => {
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
    },
  };
}

function escapeMarkdownCell(raw: string): string {
  return raw.replace(/\\/g, "\\\\").replace(/\|/g, "\\|").replace(/\r?\n/g, " ");
}

function formatTableAsTsv(columns: readonly string[], rows: readonly (readonly string[])[]): string {
  const lines: string[] = [];
  if (columns.length > 0) {
    lines.push(columns.map((c) => c.replace(/[\t\r\n]+/g, " ")).join("\t"));
  }
  for (const row of rows) {
    lines.push(row.map((c) => c.replace(/[\t\r\n]+/g, " ")).join("\t"));
  }
  return lines.join("\n");
}

function formatTableAsMarkdown(columns: readonly string[], rows: readonly (readonly string[])[]): string {
  const colCount = Math.max(
    columns.length,
    rows.reduce((acc, r) => Math.max(acc, r.length), 0),
  );
  if (colCount === 0) return "";
  const hdr = Array.from({ length: colCount }, (_, i) => escapeMarkdownCell(columns[i] ?? ""));
  const sep = Array.from({ length: colCount }, () => "---");
  const out = [`| ${hdr.join(" | ")} |`, `| ${sep.join(" | ")} |`];
  for (const r of rows) {
    const cells = Array.from({ length: colCount }, (_, i) => escapeMarkdownCell(r[i] ?? ""));
    out.push(`| ${cells.join(" | ")} |`);
  }
  return out.join("\n");
}

function formatKvAsJson(items: readonly KvEntry[]): string {
  const obj: Record<string, string> = {};
  for (const item of items) {
    obj[item.key] = item.value;
  }
  return JSON.stringify(obj, null, 2);
}

/**
 * Mount any of the 6 `DeclarativeView` variants into `container` with zero unsanitized HTML injection
 * and zero inline `style=` attributes (`SEC-10`).
 */
export function mountDeclarativeView(
  container: HTMLElement,
  view: DeclarativeView,
  opts: RenderDeclarativeViewOptions = {},
): MountedDeclarativeView {
  container.replaceChildren();
  const disposers: Array<() => void> = [];
  let destroyed = false;

  switch (view.kind) {
    case "markdown": {
      const host = document.createElement("div");
      host.className = "plugin-view-markdown";
      container.appendChild(host);
      const handle: MountedMarkdownPreview = mountMarkdownPreview(host, view.markdown, {
        readOnly: true,
        isTier2: opts.isTier2,
        diagramRenderer: opts.diagramRenderer,
        onCopyFeedback: opts.onFeedback,
      });
      return {
        destroy: () => {
          destroyed = true;
          handle.destroy();
          container.replaceChildren();
        },
        refreshLocale: () => handle.refreshLocale?.(),
      };
    }

    case "mermaid": {
      const host = document.createElement("div");
      host.className = "plugin-view-mermaid";
      container.appendChild(host);
      const handle: DiagramWidgetHandle = mountDiagramWidget(host, view.source, {
        readOnly: true,
        isTier2: opts.isTier2,
        renderer: opts.diagramRenderer,
        onFeedback: opts.onFeedback,
      });
      return {
        destroy: () => {
          destroyed = true;
          handle.destroy();
          container.replaceChildren();
        },
        refreshLocale: () => handle.refreshLocale?.(),
      };
    }

    case "diff": {
      const wrap = document.createElement("div");
      wrap.className = "plugin-view-diff";
      if (view.before_label || view.after_label) {
        const hdr = document.createElement("div");
        hdr.className = "plugin-diff-labels";
        const leftLbl = document.createElement("span");
        leftLbl.className = "plugin-diff-label-before";
        leftLbl.textContent = view.before_label ?? "";
        const arrow = document.createElement("span");
        arrow.className = "plugin-diff-arrow";
        arrow.textContent = "→";
        const rightLbl = document.createElement("span");
        rightLbl.className = "plugin-diff-label-after";
        rightLbl.textContent = view.after_label ?? "";
        hdr.append(leftLbl, arrow, rightLbl);
        wrap.appendChild(hdr);
      }

      const diffLines = computeLineDiff(view.before, view.after);
      const diffBox = document.createElement("div");
      diffBox.className = "diff-view";
      if (diffLines.length === 0) {
        const empty = document.createElement("div");
        empty.className = "history-diff-empty";
        empty.textContent = t("history.diffEmpty");
        diffBox.appendChild(empty);
      } else {
        for (const line of diffLines) {
          const row = document.createElement("div");
          row.className =
            line.kind === "add"
              ? "diff-line diff-add"
              : line.kind === "del"
                ? "diff-line diff-del"
                : "diff-line diff-ctx";
          const sign = document.createElement("span");
          sign.className = "diff-sign";
          sign.textContent = line.kind === "add" ? "+" : line.kind === "del" ? "-" : " ";
          const txt = document.createElement("span");
          txt.className = "diff-text";
          txt.textContent = line.text;
          row.append(sign, txt);
          diffBox.appendChild(row);
        }
      }
      wrap.appendChild(diffBox);
      container.appendChild(wrap);
      return {
        destroy: () => {
          destroyed = true;
          container.replaceChildren();
        },
      };
    }

    case "table": {
      if (view.columns.length === 0 && view.rows.length === 0) {
        const empty = document.createElement("div");
        empty.className = "plugin-view-empty";
        empty.textContent = t("plugin.viewEmptyTable");
        container.appendChild(empty);
        return {
          destroy: () => {
            destroyed = true;
            container.replaceChildren();
          },
        };
      }

      const wrap = document.createElement("div");
      wrap.className = "md-preview plugin-view-table";
      const tableWrap = document.createElement("div");
      tableWrap.className = "md-table-wrap";

      const toolbar = document.createElement("div");
      toolbar.className = "md-table-toolbar";
      const tsvCtrl = createCopyButton(
        t("md.copyTsv"),
        "md-copy-tsv",
        () => formatTableAsTsv(view.columns, view.rows),
        () => t("md.copiedTsv"),
        opts.onFeedback,
      );
      const mdCtrl = createCopyButton(
        t("md.copyMd"),
        "md-copy-md",
        () => formatTableAsMarkdown(view.columns, view.rows),
        () => t("md.copiedMd"),
        opts.onFeedback,
      );
      disposers.push(tsvCtrl.dispose, mdCtrl.dispose);
      toolbar.append(tsvCtrl.button, mdCtrl.button);

      const scroll = document.createElement("div");
      scroll.className = "md-table-scroll";
      const table = document.createElement("table");
      if (view.columns.length > 0) {
        const thead = document.createElement("thead");
        const tr = document.createElement("tr");
        for (const col of view.columns) {
          const th = document.createElement("th");
          th.textContent = col;
          tr.appendChild(th);
        }
        thead.appendChild(tr);
        table.appendChild(thead);
      }
      const tbody = document.createElement("tbody");
      for (const rowData of view.rows) {
        const tr = document.createElement("tr");
        const width = Math.max(view.columns.length, rowData.length);
        for (let i = 0; i < width; i++) {
          const td = document.createElement("td");
          td.textContent = rowData[i] ?? "";
          tr.appendChild(td);
        }
        tbody.appendChild(tr);
      }
      table.appendChild(tbody);
      scroll.appendChild(table);
      tableWrap.append(toolbar, scroll);
      wrap.appendChild(tableWrap);
      container.appendChild(wrap);
      return {
        destroy: () => {
          destroyed = true;
          for (const fn of disposers) fn();
          container.replaceChildren();
        },
      };
    }

    case "kv": {
      if (view.items.length === 0) {
        const empty = document.createElement("div");
        empty.className = "plugin-view-empty";
        empty.textContent = t("plugin.viewEmptyKv");
        container.appendChild(empty);
        return {
          destroy: () => {
            destroyed = true;
            container.replaceChildren();
          },
        };
      }

      const wrap = document.createElement("div");
      wrap.className = "plugin-view-kv";
      const topRow = document.createElement("div");
      topRow.className = "plugin-kv-toolbar";
      const copyJsonCtrl = createCopyButton(
        t("plugin.viewCopyJson"),
        "plugin-copy-json",
        () => formatKvAsJson(view.items),
        () => t("plugin.viewCopiedJson"),
        opts.onFeedback,
      );
      disposers.push(copyJsonCtrl.dispose);
      topRow.appendChild(copyJsonCtrl.button);

      const dl = document.createElement("dl");
      dl.className = "plugin-kv-list";
      for (const entry of view.items) {
        const row = document.createElement("div");
        row.className = "plugin-kv-row";
        const dt = document.createElement("dt");
        dt.className = "plugin-kv-key";
        dt.textContent = entry.key;
        const dd = document.createElement("dd");
        dd.className = "plugin-kv-val";
        const valText = document.createElement("span");
        valText.className = "plugin-kv-val-text";
        valText.textContent = entry.value;
        const rowCopy = createCopyButton(
          t("md.copyCode"),
          "plugin-kv-copy",
          () => entry.value,
          () => t("md.copied"),
          opts.onFeedback,
        );
        disposers.push(rowCopy.dispose);
        dd.append(valText, rowCopy.button);
        row.append(dt, dd);
        dl.appendChild(row);
      }
      wrap.append(topRow, dl);
      container.appendChild(wrap);
      return {
        destroy: () => {
          destroyed = true;
          for (const fn of disposers) fn();
          container.replaceChildren();
        },
      };
    }

    case "code": {
      const wrap = document.createElement("div");
      wrap.className = "md-preview plugin-view-code";
      const codeWrap = document.createElement("div");
      codeWrap.className = "md-code-wrap";

      const toolbar = document.createElement("div");
      toolbar.className = "md-code-toolbar";
      const langSpan = document.createElement("span");
      langSpan.className = "md-code-lang";
      langSpan.textContent = view.lang || "text";
      const copyCtrl = createCopyButton(
        t("md.copyCode"),
        "md-copy-code",
        () => view.code,
        () => t("md.copied"),
        opts.onFeedback,
      );
      disposers.push(copyCtrl.dispose);
      toolbar.append(langSpan, copyCtrl.button);

      const pre = document.createElement("pre");
      pre.tabIndex = 0;
      const codeEl = document.createElement("code");
      codeEl.textContent = view.code;
      pre.appendChild(codeEl);
      codeWrap.append(toolbar, pre);
      wrap.appendChild(codeWrap);
      container.appendChild(wrap);

      void import("../render/highlight")
        .then(({ highlightCodeSnippet }) => highlightCodeSnippet(view.code, view.lang))
        .then((tokens) => {
          if (destroyed || !tokens || tokens.length === 0) return;
        const frag = document.createDocumentFragment();
        for (const tok of tokens) {
          if (tok.cls && SAFE_TOKEN_CLASS_RE.test(tok.cls)) {
            const span = document.createElement("span");
            span.className = tok.cls;
            span.textContent = tok.text;
            frag.appendChild(span);
          } else {
            frag.appendChild(document.createTextNode(tok.text));
          }
        }
        codeEl.replaceChildren(frag);
      });

      return {
        destroy: () => {
          destroyed = true;
          for (const fn of disposers) fn();
          container.replaceChildren();
        },
      };
    }

    default: {
      const _exhaustive: never = view;
      return _exhaustive;
    }
  }
}

export interface OpenPluginViewParams {
  readonly title: string;
  readonly pluginName: string;
  readonly view: DeclarativeView;
  readonly isTier2: boolean;
}

/**
 * Accessible modal controller hosting declarative `PluginResult::View` outputs.
 * Automatically scrubs its DOM on `scrubIfTier2()` when opened from a locked Vault block (`SEC-03`).
 */
export class PluginViewModalController {
  public readonly backdropEl: HTMLDivElement;
  public readonly modalEl: HTMLDivElement;
  private readonly titleEl: HTMLSpanElement;
  private readonly pluginBadgeEl: HTMLSpanElement;
  private readonly closeBtnEl: HTMLButtonElement;
  private readonly closeSrEl: HTMLSpanElement;
  private readonly bodyEl: HTMLDivElement;
  private activeMount: MountedDeclarativeView | null = null;
  private currentParams: OpenPluginViewParams | null = null;

  constructor(private readonly onFeedback?: (msg: string, isError?: boolean) => void) {
    this.backdropEl = document.createElement("div");
    this.backdropEl.className = "modal-backdrop hidden";
    this.backdropEl.dataset.testid = "plugin-view-backdrop";
    this.backdropEl.addEventListener("click", (ev) => {
      if (ev.target === this.backdropEl) this.close();
    });

    this.modalEl = document.createElement("div");
    this.modalEl.className = "modal plugin-view-modal";
    this.modalEl.dataset.testid = "plugin-view-modal";
    this.modalEl.setAttribute("role", "dialog");
    this.modalEl.setAttribute("aria-modal", "true");

    const hdr = document.createElement("div");
    hdr.className = "drawer-header plugin-view-header";
    const titleGroup = document.createElement("div");
    titleGroup.className = "plugin-view-title-group";
    this.titleEl = document.createElement("span");
    this.titleEl.className = "drawer-header-title";
    this.pluginBadgeEl = document.createElement("span");
    this.pluginBadgeEl.className = "actor-badge";
    titleGroup.append(this.titleEl, this.pluginBadgeEl);

    this.closeBtnEl = document.createElement("button");
    this.closeBtnEl.type = "button";
    this.closeBtnEl.className = "btn btn-ghost btn-icon btn-icon-only";
    this.closeBtnEl.dataset.testid = "plugin-view-close";
    this.closeBtnEl.setAttribute("aria-label", t("topbar.close"));
    this.closeBtnEl.title = t("topbar.close");
    this.closeSrEl = document.createElement("span");
    this.closeSrEl.className = "sr-only";
    this.closeSrEl.textContent = t("topbar.close");
    this.closeBtnEl.append(createIcon("x", "xs"), this.closeSrEl);
    this.closeBtnEl.addEventListener("click", () => this.close());

    hdr.append(titleGroup, this.closeBtnEl);

    this.bodyEl = document.createElement("div");
    this.bodyEl.className = "plugin-view-body";
    this.bodyEl.dataset.testid = "plugin-view-body";

    this.modalEl.append(hdr, this.bodyEl);
    this.backdropEl.appendChild(this.modalEl);
  }

  open(params: OpenPluginViewParams): void {
    this.activeMount?.destroy();
    this.activeMount = null;
    this.currentParams = params;

    this.titleEl.textContent = params.title;
    this.pluginBadgeEl.textContent = params.pluginName;
    this.modalEl.setAttribute("aria-label", params.title);
    this.modalEl.dataset.viewKind = params.view.kind;
    this.modalEl.dataset.tier2 = String(params.isTier2);

    this.activeMount = mountDeclarativeView(this.bodyEl, params.view, {
      isTier2: params.isTier2,
      onFeedback: this.onFeedback,
    });
    this.backdropEl.classList.remove("hidden");
    this.closeBtnEl.focus();
  }

  close(): void {
    this.activeMount?.destroy();
    this.activeMount = null;
    this.currentParams = null;
    this.bodyEl.replaceChildren();
    this.titleEl.textContent = "";
    this.pluginBadgeEl.textContent = "";
    delete this.modalEl.dataset.viewKind;
    delete this.modalEl.dataset.tier2;
    this.backdropEl.classList.add("hidden");
  }

  isOpen(): boolean {
    return !this.backdropEl.classList.contains("hidden");
  }

  scrubIfTier2(): void {
    if (this.currentParams?.isTier2) {
      this.close();
    }
  }

  refreshLocale(): void {
    this.closeBtnEl.setAttribute("aria-label", t("topbar.close"));
    this.closeBtnEl.title = t("topbar.close");
    this.closeSrEl.textContent = t("topbar.close");
    if (this.isOpen() && this.currentParams) {
      if (this.activeMount?.refreshLocale) {
        this.activeMount.refreshLocale();
      } else {
        const snapshot = this.currentParams;
        this.open(snapshot);
      }
    }
  }

  destroy(): void {
    this.close();
  }
}
