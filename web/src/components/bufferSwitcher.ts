import { t } from "../i18n";
import { createIcon } from "../icons";
import { createShortcutHint, type ShortcutKeyToken } from "../shortcuts";
import type { BufferDto } from "../types";
import {
  computeMoveTarget,
  matchBufferName,
  splitHighlightSegments,
  type BufferMatchRange,
  type BufferMoveTarget,
} from "./bufferMatch";

export interface BufferSwitcherOptions {
  readonly getBuffers: () => readonly BufferDto[];
  readonly getActiveBufferId: () => string | null;
  readonly getBlockCount: (buffer: BufferDto) => number | undefined;
  readonly onSelectBuffer: (bufferId: string) => void | Promise<void>;
  readonly onCreateBuffer: (name: string) => Promise<void>;
  readonly onRenameBuffer: (bufferId: string, name: string) => Promise<void>;
  readonly onMoveBuffer: (bufferId: string, target: BufferMoveTarget) => Promise<void>;
  readonly onDeleteBuffer: (buffer: BufferDto) => Promise<void>;
}

type SwitcherOption =
  | {
      readonly kind: "buffer";
      readonly buffer: BufferDto;
      readonly ranges: readonly BufferMatchRange[];
    }
  | {
      readonly kind: "create";
      readonly name: string;
    };

function isPointerOutsideRect(ev: PointerEvent, rect: DOMRect): boolean {
  if (rect.width === 0 && rect.height === 0) return false;
  return ev.clientX < rect.left || ev.clientX > rect.right || ev.clientY < rect.top || ev.clientY > rect.bottom;
}

/**
 * Desktop `Mod+P` Notebook Quick Switcher + inline rename + drag/button/keyboard reorder
 * + native `<dialog>` destructive confirmation modal.
 */
export class BufferSwitcherController {
  public readonly backdropEl: HTMLDivElement;
  public readonly deleteDialogEl: HTMLDialogElement;

  private readonly modalEl: HTMLDivElement;
  private readonly closeBtnEl: HTMLButtonElement;
  private readonly filterInputEl: HTMLInputElement;
  private readonly listEl: HTMLDivElement;
  private readonly footerEl: HTMLDivElement;

  private readonly deleteTitleEl: HTMLHeadingElement;
  private readonly deleteBodyEl: HTMLParagraphElement;
  private readonly deleteCancelBtnEl: HTMLButtonElement;
  private readonly deleteConfirmBtnEl: HTMLButtonElement;

  private filterQuery = "";
  private activeIndex = 0;
  private creatingBuffer = false;
  private renamingId: string | null = null;
  private renamingBusy = false;

  private draggingId: string | null = null;
  private dropIndicator: { readonly targetId: string; readonly side: "before" | "after" } | null = null;

  private pendingDeleteBuffer: BufferDto | null = null;
  private deletePointerDownOutside = false;

  constructor(private readonly opts: BufferSwitcherOptions) {
    // 1. Quick Switcher modal shell
    this.backdropEl = document.createElement("div");
    this.backdropEl.className = "modal-backdrop hidden";
    this.backdropEl.addEventListener("click", (ev) => {
      if (ev.target === this.backdropEl) this.close();
    });

    this.modalEl = document.createElement("div");
    this.modalEl.className = "modal buffer-switcher-modal";
    this.modalEl.setAttribute("role", "dialog");
    this.modalEl.setAttribute("aria-modal", "true");
    this.modalEl.setAttribute("aria-label", t("buffer.modalTitle"));

    const filterRow = document.createElement("div");
    filterRow.className = "modal-search-row";
    const filterWrap = document.createElement("div");
    filterWrap.className = "find-input-wrap modal-filter-wrap";
    filterWrap.appendChild(createIcon("search", "xs", "find-input-icon"));

    this.filterInputEl = document.createElement("input");
    this.filterInputEl.type = "search";
    this.filterInputEl.className = "input";
    this.filterInputEl.placeholder = t("buffer.filterPlaceholder");
    this.filterInputEl.dataset.testid = "buffer-filter-input";
    this.filterInputEl.addEventListener("input", () => {
      this.filterQuery = this.filterInputEl.value;
      this.renamingId = null;
      this.activeIndex = 0;
      this.renderList();
    });
    this.filterInputEl.addEventListener("keydown", this.onFilterKeyDown);
    filterWrap.appendChild(this.filterInputEl);

    this.closeBtnEl = document.createElement("button");
    this.closeBtnEl.type = "button";
    this.closeBtnEl.className = "btn btn-ghost btn-icon btn-icon-only";
    this.closeBtnEl.dataset.testid = "buffer-modal-close";
    this.closeBtnEl.setAttribute("aria-label", t("topbar.close"));
    this.closeBtnEl.title = t("topbar.close");
    const closeSr = document.createElement("span");
    closeSr.className = "sr-only";
    closeSr.textContent = t("topbar.close");
    this.closeBtnEl.append(createIcon("x", "xs"), closeSr);
    this.closeBtnEl.addEventListener("click", () => this.close());
    filterRow.append(filterWrap, this.closeBtnEl);

    this.listEl = document.createElement("div");
    this.listEl.className = "modal-list";
    this.listEl.setAttribute("role", "listbox");

    this.footerEl = document.createElement("div");
    this.footerEl.className = "modal-hints";

    this.modalEl.append(filterRow, this.listEl, this.footerEl);
    this.backdropEl.appendChild(this.modalEl);

    // 2. Native <dialog> delete confirmation (no role="dialog" or aria-modal per native modal spec)
    this.deleteDialogEl = document.createElement("dialog");
    this.deleteDialogEl.className = "buffer-delete-dialog";
    this.deleteDialogEl.dataset.testid = "buffer-delete-dialog";
    this.deleteDialogEl.setAttribute("aria-labelledby", "buffer-delete-dialog-title");
    this.deleteDialogEl.setAttribute("closedby", "any");

    this.deleteTitleEl = document.createElement("h1");
    this.deleteTitleEl.id = "buffer-delete-dialog-title";
    this.deleteTitleEl.className = "buffer-delete-title";

    this.deleteBodyEl = document.createElement("p");
    this.deleteBodyEl.className = "buffer-delete-body";

    const actions = document.createElement("div");
    actions.className = "dialog-actions buffer-delete-actions";

    this.deleteCancelBtnEl = document.createElement("button");
    this.deleteCancelBtnEl.type = "button";
    this.deleteCancelBtnEl.className = "btn";
    this.deleteCancelBtnEl.autofocus = true;
    this.deleteCancelBtnEl.setAttribute("autofocus", "");
    this.deleteCancelBtnEl.dataset.testid = "buffer-delete-cancel";
    this.deleteCancelBtnEl.textContent = t("common.cancel");
    this.deleteCancelBtnEl.addEventListener("click", () => this.closeDeleteDialog("cancel"));

    this.deleteConfirmBtnEl = document.createElement("button");
    this.deleteConfirmBtnEl.type = "button";
    this.deleteConfirmBtnEl.className = "btn btn-danger";
    this.deleteConfirmBtnEl.dataset.testid = "buffer-delete-confirm";
    this.deleteConfirmBtnEl.textContent = t("buffer.deleteDialogConfirm");
    this.deleteConfirmBtnEl.addEventListener("click", () => {
      void this.handleDeleteSubmit();
    });

    actions.append(this.deleteCancelBtnEl, this.deleteConfirmBtnEl);

    this.deleteDialogEl.append(this.deleteTitleEl, this.deleteBodyEl, actions);
    this.bindDeleteDialogEvents();
    this.renderFooter();
  }

  public isOpen(): boolean {
    return !this.backdropEl.classList.contains("hidden");
  }

  public isDeleteDialogOpen(): boolean {
    return this.deleteDialogEl.open || this.deleteDialogEl.hasAttribute("open");
  }

  public open(opts?: { readonly renameBufferId?: string }): void {
    this.filterQuery = "";
    this.filterInputEl.value = "";
    this.renamingId = null;
    this.renamingBusy = false;

    const buffers = this.opts.getBuffers();
    const focusId = opts?.renameBufferId ?? this.opts.getActiveBufferId();
    const idx = focusId ? buffers.findIndex((b) => b.id === focusId) : -1;
    this.activeIndex = idx >= 0 ? idx : 0;

    this.backdropEl.classList.remove("hidden");
    if (opts?.renameBufferId && idx >= 0) {
      this.startInlineRename(opts.renameBufferId);
      return;
    }
    this.renderList();
    this.renderFooter();
    this.filterInputEl.focus();
  }

  public close(): void {
    this.renamingId = null;
    this.renamingBusy = false;
    this.clearDragState();
    this.backdropEl.classList.add("hidden");
  }

  public openDeleteDialog(buffer: BufferDto): void {
    const buffers = this.opts.getBuffers();
    if (buffers.length <= 1) return;

    this.pendingDeleteBuffer = buffer;
    this.deleteDialogEl.returnValue = "";
    this.deleteConfirmBtnEl.disabled = false;
    this.updateDeleteDialogContent(buffer);

    if (!this.isDeleteDialogOpen()) {
      if (typeof this.deleteDialogEl.showModal === "function") {
        try {
          this.deleteDialogEl.showModal();
        } catch {
          this.deleteDialogEl.setAttribute("open", "");
        }
      } else {
        this.deleteDialogEl.setAttribute("open", "");
      }
    }
    this.deleteCancelBtnEl.focus();
  }

  public closeDeleteDialog(returnValue = ""): void {
    if (!this.isDeleteDialogOpen()) return;
    if (typeof this.deleteDialogEl.close === "function" && this.deleteDialogEl.open) {
      this.deleteDialogEl.close(returnValue);
    } else {
      this.deleteDialogEl.removeAttribute("open");
      this.deleteDialogEl.returnValue = "";
      this.pendingDeleteBuffer = null;
      this.deleteConfirmBtnEl.disabled = false;
      this.deletePointerDownOutside = false;
    }
  }

  public render(): void {
    if (this.isOpen()) {
      const stillRenaming =
        this.renamingId !== null && this.opts.getBuffers().some((b) => b.id === this.renamingId);
      if (this.renamingId !== null && !stillRenaming) {
        this.renamingId = null;
        this.renamingBusy = false;
      }
      if (!stillRenaming) {
        this.renderList();
      }
      this.renderFooter();
    }
    if (this.isDeleteDialogOpen() && this.pendingDeleteBuffer) {
      const fresh = this.opts.getBuffers().find((b) => b.id === this.pendingDeleteBuffer?.id);
      if (fresh) {
        this.pendingDeleteBuffer = fresh;
        this.updateDeleteDialogContent(fresh);
      } else {
        this.closeDeleteDialog();
      }
    }
  }

  public refreshLocale(): void {
    this.modalEl.setAttribute("aria-label", t("buffer.modalTitle"));
    this.closeBtnEl.setAttribute("aria-label", t("topbar.close"));
    this.closeBtnEl.title = t("topbar.close");
    const closeSr = this.closeBtnEl.querySelector<HTMLElement>(".sr-only");
    if (closeSr) closeSr.textContent = t("topbar.close");
    this.filterInputEl.placeholder = t("buffer.filterPlaceholder");
    this.deleteCancelBtnEl.textContent = t("common.cancel");
    this.deleteConfirmBtnEl.textContent = t("buffer.deleteDialogConfirm");
    this.renderFooter();
    if (this.isOpen()) {
      this.renderList();
    }
    if (this.isDeleteDialogOpen() && this.pendingDeleteBuffer) {
      this.updateDeleteDialogContent(this.pendingDeleteBuffer);
    }
  }

  public destroy(): void {
    this.close();
    this.closeDeleteDialog();
  }

  private bindDeleteDialogEvents(): void {
    this.deleteDialogEl.addEventListener("close", () => {
      this.deleteDialogEl.returnValue = "";
      this.pendingDeleteBuffer = null;
      this.deleteConfirmBtnEl.disabled = false;
      this.deletePointerDownOutside = false;
    });

    if (typeof HTMLDialogElement === "undefined" || !("closedBy" in HTMLDialogElement.prototype)) {
      this.deleteDialogEl.addEventListener("pointerdown", (ev) => {
        this.deletePointerDownOutside =
          ev.target === this.deleteDialogEl &&
          isPointerOutsideRect(ev, this.deleteDialogEl.getBoundingClientRect());
      });
      this.deleteDialogEl.addEventListener("pointerup", (ev) => {
        if (
          this.deletePointerDownOutside &&
          ev.target === this.deleteDialogEl &&
          isPointerOutsideRect(ev, this.deleteDialogEl.getBoundingClientRect())
        ) {
          this.deletePointerDownOutside = false;
          this.closeDeleteDialog("cancel");
          return;
        }
        this.deletePointerDownOutside = false;
      });
    }
  }

  private updateDeleteDialogContent(buffer: BufferDto): void {
    const count = this.opts.getBlockCount(buffer) ?? 0;
    this.deleteTitleEl.textContent = t("buffer.deleteDialogTitle", { name: buffer.name });
    this.deleteBodyEl.textContent =
      count > 0
        ? t("buffer.deleteDialogBodyWithBlocks", { name: buffer.name, count })
        : t("buffer.deleteDialogBodyEmpty", { name: buffer.name });
  }

  private async handleDeleteSubmit(): Promise<void> {
    const target = this.pendingDeleteBuffer;
    if (!target || this.deleteConfirmBtnEl.disabled) return;
    this.deleteConfirmBtnEl.disabled = true;
    try {
      await this.opts.onDeleteBuffer(target);
      this.closeDeleteDialog("delete");
      if (this.isOpen()) {
        this.renderList();
        this.renderFooter();
      }
    } catch {
      this.deleteConfirmBtnEl.disabled = false;
    }
  }

  private isFiltering(): boolean {
    return this.filterQuery.trim().length > 0;
  }

  private getOptions(): SwitcherOption[] {
    const buffers = this.opts.getBuffers();
    const trimmed = this.filterQuery.trim();
    const out: SwitcherOption[] = [];

    if (!trimmed) {
      for (const buffer of buffers) {
        out.push({ kind: "buffer", buffer, ranges: [] });
      }
      return out;
    }

    const scored: Array<{
      readonly buffer: BufferDto;
      readonly score: number;
      readonly ranges: readonly BufferMatchRange[];
    }> = [];
    for (const buffer of buffers) {
      const m = matchBufferName(buffer.name, trimmed);
      if (m) {
        scored.push({ buffer, score: m.score, ranges: m.ranges });
      }
    }
    scored.sort((a, b) => b.score - a.score);
    for (const entry of scored) {
      out.push({ kind: "buffer", buffer: entry.buffer, ranges: entry.ranges });
    }

    if (!buffers.some((b) => b.name.toLowerCase() === trimmed.toLowerCase())) {
      out.push({ kind: "create", name: trimmed });
    }
    return out;
  }

  private startInlineRename(bufferId: string): void {
    this.renamingId = bufferId;
    this.renamingBusy = false;
    const options = this.getOptions();
    const idx = options.findIndex((o) => o.kind === "buffer" && o.buffer.id === bufferId);
    if (idx >= 0) this.activeIndex = idx;
    this.renderList();
    this.renderFooter();
    const input = this.listEl.querySelector<HTMLInputElement>('[data-testid="buffer-rename-input"]');
    if (input) {
      input.focus();
      input.select();
    }
  }

  private cancelInlineRename(): void {
    this.renamingId = null;
    this.renamingBusy = false;
    this.renderList();
    this.filterInputEl.focus();
  }

  private async commitInlineRename(buffer: BufferDto, rawValue: string, inputEl: HTMLInputElement): Promise<void> {
    if (this.renamingBusy) return;
    const nextName = rawValue.trim();
    if (!nextName || nextName === buffer.name) {
      this.cancelInlineRename();
      return;
    }
    this.renamingBusy = true;
    inputEl.disabled = true;
    try {
      await this.opts.onRenameBuffer(buffer.id, nextName);
      this.renamingId = null;
      this.renamingBusy = false;
      if (this.isOpen()) {
        this.renderList();
        this.renderFooter();
        this.filterInputEl.focus();
      }
    } catch {
      this.renamingBusy = false;
      inputEl.disabled = false;
      inputEl.focus();
    }
  }

  private async triggerCreate(rawName: string): Promise<void> {
    const name = rawName.trim();
    if (!name || this.creatingBuffer) return;
    this.creatingBuffer = true;
    try {
      await this.opts.onCreateBuffer(name);
      this.filterQuery = "";
      this.filterInputEl.value = "";
      this.close();
    } finally {
      this.creatingBuffer = false;
    }
  }

  private async triggerMove(bufferId: string, targetIndex: number): Promise<void> {
    const buffers = this.opts.getBuffers();
    const target = computeMoveTarget(buffers, bufferId, targetIndex);
    if (!target) return;
    this.activeIndex = Math.max(0, Math.min(buffers.length - 1, targetIndex));
    await this.opts.onMoveBuffer(bufferId, target);
    if (this.isOpen()) {
      const updated = this.opts.getBuffers();
      const nextIdx = updated.findIndex((b) => b.id === bufferId);
      if (nextIdx >= 0) this.activeIndex = nextIdx;
      this.renderList();
      this.syncHighlight();
    }
  }

  private renderFooter(): void {
    this.footerEl.replaceChildren();
    const keysWrap = document.createElement("div");
    keysWrap.className = "modal-hints-keys";
    const mkHint = (tokens: readonly ShortcutKeyToken[], labelText: string): HTMLSpanElement => {
      const span = document.createElement("span");
      span.className = "modal-hint-item";
      const lbl = document.createElement("span");
      lbl.textContent = labelText;
      span.append(createShortcutHint(tokens), lbl);
      return span;
    };
    keysWrap.append(
      mkHint([{ kind: "up" }, { kind: "down" }], t("buffer.hintNavigate")),
      mkHint([{ kind: "enter" }], t("buffer.hintOpen")),
      mkHint([{ kind: "alt" }, { kind: "up" }, { kind: "down" }], t("buffer.hintReorder")),
      mkHint([{ kind: "esc" }], t("buffer.hintClose")),
    );

    const total = this.opts.getBuffers().length;
    const countEl = document.createElement("span");
    countEl.className = "modal-hints-count";
    countEl.dataset.testid = "buffer-switcher-total-count";
    countEl.textContent = total === 1 ? t("buffer.totalCountOne") : t("buffer.totalCount", { count: total });

    this.footerEl.append(keysWrap, countEl);
  }

  private renderList(): void {
    this.listEl.replaceChildren();
    const options = this.getOptions();
    if (options.length === 0) {
      const empty = document.createElement("div");
      empty.className = "modal-empty";
      empty.textContent = t("buffer.emptyFilter");
      this.listEl.appendChild(empty);
      return;
    }
    if (this.activeIndex >= options.length) {
      this.activeIndex = 0;
    }

    const buffers = this.opts.getBuffers();
    const activeBufferId = this.opts.getActiveBufferId();
    const isFiltering = this.isFiltering();
    const canReorder = !isFiltering && buffers.length > 1 && this.renamingId === null;
    const canDelete = buffers.length > 1;

    options.forEach((opt, idx) => {
      const isHighlighted = idx === this.activeIndex;
      if (opt.kind === "create") {
        const row = document.createElement("div");
        row.className = `modal-row modal-row-create${isHighlighted ? " is-highlighted" : ""}`;
        row.setAttribute("role", "option");
        row.setAttribute("aria-selected", String(isHighlighted));
        row.dataset.testid = "buffer-create-inline-row";

        const leftGroup = document.createElement("span");
        leftGroup.className = "modal-row-main";
        leftGroup.appendChild(createIcon("plus", "xs", "modal-row-create-icon"));
        const name = document.createElement("span");
        name.className = "modal-row-name";
        name.textContent = t("buffer.createInline", { name: opt.name });
        leftGroup.appendChild(name);
        row.appendChild(leftGroup);

        row.addEventListener("mouseenter", () => {
          if (this.activeIndex !== idx) {
            this.activeIndex = idx;
            this.syncHighlight();
          }
        });
        row.addEventListener("click", () => {
          void this.triggerCreate(opt.name);
        });
        this.listEl.appendChild(row);
        return;
      }

      const buf = opt.buffer;
      const isCurrent = buf.id === activeBufferId;
      const isRenaming = this.renamingId === buf.id;
      const row = document.createElement("div");
      row.className = `modal-row${isCurrent ? " is-current" : ""}${isHighlighted ? " is-highlighted" : ""}${isRenaming ? " is-renaming" : ""}`;
      row.setAttribute("role", "option");
      row.setAttribute("aria-selected", String(isHighlighted));
      row.dataset.bufferId = buf.id;
      row.draggable = canReorder;

      const leftGroup = document.createElement("span");
      leftGroup.className = "modal-row-main";

      if (!isFiltering && buffers.length > 1) {
        const grip = document.createElement("span");
        grip.className = "modal-row-drag";
        grip.setAttribute("aria-hidden", "true");
        grip.appendChild(createIcon("grip-vertical", "xs"));
        leftGroup.appendChild(grip);
      }

      if (isCurrent) {
        leftGroup.appendChild(createIcon("check", "xs", "modal-row-check"));
      } else {
        const spacer = document.createElement("span");
        spacer.className = "modal-row-check-spacer";
        spacer.setAttribute("aria-hidden", "true");
        leftGroup.appendChild(spacer);
      }

      if (isRenaming) {
        const renameInput = document.createElement("input");
        renameInput.type = "text";
        renameInput.className = "input modal-row-rename-input";
        renameInput.dataset.testid = "buffer-rename-input";
        renameInput.setAttribute("aria-label", t("buffer.renameInputAria"));
        renameInput.value = buf.name;
        renameInput.addEventListener("click", (ev) => ev.stopPropagation());
        renameInput.addEventListener("keydown", (ev) => {
          if (ev.isComposing || ev.keyCode === 229) return;
          if (ev.key === "Enter") {
            ev.preventDefault();
            ev.stopPropagation();
            void this.commitInlineRename(buf, renameInput.value, renameInput);
          } else if (ev.key === "Escape") {
            ev.preventDefault();
            ev.stopPropagation();
            this.cancelInlineRename();
          }
        });
        leftGroup.appendChild(renameInput);
      } else {
        const nameEl = document.createElement("span");
        nameEl.className = "modal-row-name";
        nameEl.title = buf.name;
        for (const seg of splitHighlightSegments(buf.name, opt.ranges)) {
          if (seg.highlighted) {
            const mark = document.createElement("mark");
            mark.className = "match-hl";
            mark.textContent = seg.text;
            nameEl.appendChild(mark);
          } else {
            nameEl.appendChild(document.createTextNode(seg.text));
          }
        }
        leftGroup.appendChild(nameEl);
      }

      const right = document.createElement("div");
      right.className = "modal-row-actions";

      const count = this.opts.getBlockCount(buf);
      if (count !== undefined) {
        const countEl = document.createElement("span");
        countEl.className = "modal-row-count";
        countEl.textContent = count === 1 ? t("buffer.blockCountOne") : t("buffer.blockCount", { count });
        right.appendChild(countEl);
      }

      if (!isRenaming) {
        const btnGroup = document.createElement("div");
        btnGroup.className = "modal-row-btn-group";

        if (!isFiltering && buffers.length > 1) {
          const upBtn = document.createElement("button");
          upBtn.type = "button";
          upBtn.className = "btn btn-ghost btn-icon btn-icon-only modal-row-action";
          upBtn.dataset.testid = `buffer-move-up-${buf.id}`;
          upBtn.disabled = idx === 0;
          upBtn.setAttribute("aria-label", t("buffer.moveUp"));
          upBtn.title = t("buffer.moveUp");
          upBtn.appendChild(createIcon("arrow-up", "xs"));
          upBtn.addEventListener("click", (ev) => {
            ev.stopPropagation();
            if (!upBtn.disabled) void this.triggerMove(buf.id, idx - 1);
          });

          const downBtn = document.createElement("button");
          downBtn.type = "button";
          downBtn.className = "btn btn-ghost btn-icon btn-icon-only modal-row-action";
          downBtn.dataset.testid = `buffer-move-down-${buf.id}`;
          downBtn.disabled = idx === buffers.length - 1;
          downBtn.setAttribute("aria-label", t("buffer.moveDown"));
          downBtn.title = t("buffer.moveDown");
          downBtn.appendChild(createIcon("arrow-down", "xs"));
          downBtn.addEventListener("click", (ev) => {
            ev.stopPropagation();
            if (!downBtn.disabled) void this.triggerMove(buf.id, idx + 1);
          });

          btnGroup.append(upBtn, downBtn);
        }

        const renBtn = document.createElement("button");
        renBtn.type = "button";
        renBtn.className = "btn btn-ghost btn-icon btn-icon-only modal-row-action modal-row-rename";
        renBtn.dataset.testid = `buffer-rename-${buf.id}`;
        renBtn.setAttribute("aria-label", t("buffer.rename"));
        renBtn.title = t("buffer.rename");
        renBtn.appendChild(createIcon("pencil", "xs"));
        renBtn.addEventListener("click", (ev) => {
          ev.stopPropagation();
          this.startInlineRename(buf.id);
        });

        const delBtn = document.createElement("button");
        delBtn.type = "button";
        delBtn.className = "btn btn-ghost btn-danger btn-icon btn-icon-only modal-row-action modal-row-delete";
        delBtn.dataset.testid = `buffer-delete-${buf.id}`;
        delBtn.disabled = !canDelete;
        delBtn.setAttribute("aria-label", t("buffer.delete"));
        delBtn.title = canDelete ? t("buffer.delete") : t("buffer.deleteLastDisabled");
        delBtn.appendChild(createIcon("trash", "xs"));
        delBtn.addEventListener("click", (ev) => {
          ev.stopPropagation();
          if (!delBtn.disabled) this.openDeleteDialog(buf);
        });

        btnGroup.append(renBtn, delBtn);
        right.appendChild(btnGroup);
      }

      row.append(leftGroup, right);

      if (canReorder) {
        this.bindRowDragEvents(row, buf);
      }

      row.addEventListener("mouseenter", () => {
        if (this.renamingId === null && this.activeIndex !== idx) {
          this.activeIndex = idx;
          this.syncHighlight();
        }
      });
      row.addEventListener("click", () => {
        if (isRenaming) return;
        this.close();
        void this.opts.onSelectBuffer(buf.id);
      });
      this.listEl.appendChild(row);
    });
  }

  private syncHighlight(): void {
    const rows = Array.from(this.listEl.querySelectorAll<HTMLElement>(".modal-row"));
    rows.forEach((row, i) => {
      const active = i === this.activeIndex;
      row.classList.toggle("is-highlighted", active);
      row.setAttribute("aria-selected", String(active));
      if (active && typeof row.scrollIntoView === "function") {
        row.scrollIntoView({ block: "nearest" });
      }
    });
  }

  private computeRowDropSide(row: HTMLElement, movingId: string, targetId: string, clientY: number): "before" | "after" {
    const rect = row.getBoundingClientRect();
    if (rect.height > 0) {
      return clientY >= rect.top + rect.height / 2 ? "after" : "before";
    }
    const buffers = this.opts.getBuffers();
    const movingIdx = buffers.findIndex((b) => b.id === movingId);
    const targetIdx = buffers.findIndex((b) => b.id === targetId);
    return movingIdx >= 0 && targetIdx >= 0 && movingIdx < targetIdx ? "after" : "before";
  }

  private clearDropIndicator(): void {
    if (!this.dropIndicator) return;
    for (const el of this.listEl.querySelectorAll<HTMLElement>(".modal-row.is-drop-before, .modal-row.is-drop-after")) {
      el.classList.remove("is-drop-before", "is-drop-after");
    }
    this.dropIndicator = null;
  }

  private setDropIndicator(row: HTMLElement, targetId: string, side: "before" | "after"): void {
    if (this.dropIndicator?.targetId === targetId && this.dropIndicator.side === side) return;
    this.clearDropIndicator();
    this.dropIndicator = { targetId, side };
    row.classList.add(side === "after" ? "is-drop-after" : "is-drop-before");
  }

  private clearDragState(): void {
    this.draggingId = null;
    this.clearDropIndicator();
    for (const el of this.listEl.querySelectorAll<HTMLElement>(".modal-row.is-dragging")) {
      el.classList.remove("is-dragging");
    }
  }

  private bindRowDragEvents(row: HTMLElement, buf: BufferDto): void {
    row.addEventListener("dragstart", (ev) => {
      if (this.isFiltering() || this.renamingId !== null || this.opts.getBuffers().length <= 1) {
        ev.preventDefault();
        return;
      }
      this.draggingId = buf.id;
      row.classList.add("is-dragging");
      if (ev.dataTransfer) {
        ev.dataTransfer.effectAllowed = "move";
        try {
          ev.dataTransfer.setData("text/plain", buf.id);
        } catch {
          // ignore synthetic DragEvent without mutable dataTransfer
        }
      }
    });

    row.addEventListener("dragover", (ev) => {
      if (this.isFiltering()) return;
      const movingId = this.draggingId || ev.dataTransfer?.getData("text/plain") || "";
      if (!movingId || movingId === buf.id) return;
      ev.preventDefault();
      if (ev.dataTransfer) {
        ev.dataTransfer.dropEffect = "move";
      }
      const side = this.computeRowDropSide(row, movingId, buf.id, ev.clientY);
      this.setDropIndicator(row, buf.id, side);
    });

    row.addEventListener("dragleave", (ev) => {
      const related = ev.relatedTarget as Node | null;
      if (related && row.contains(related)) return;
      if (this.dropIndicator?.targetId === buf.id) {
        this.clearDropIndicator();
      }
    });

    row.addEventListener("drop", (ev) => {
      if (this.isFiltering()) {
        this.clearDragState();
        return;
      }
      const movingId = this.draggingId || ev.dataTransfer?.getData("text/plain") || "";
      if (!movingId || movingId === buf.id) {
        this.clearDragState();
        return;
      }
      ev.preventDefault();
      const side =
        this.dropIndicator?.targetId === buf.id
          ? this.dropIndicator.side
          : this.computeRowDropSide(row, movingId, buf.id, ev.clientY);
      const buffers = this.opts.getBuffers();
      const remaining = buffers.filter((b) => b.id !== movingId);
      const remIdx = remaining.findIndex((b) => b.id === buf.id);
      this.clearDragState();
      if (remIdx < 0) return;

      const targetIndex = side === "after" ? remIdx + 1 : remIdx;
      void this.triggerMove(movingId, targetIndex);
    });

    row.addEventListener("dragend", () => {
      this.clearDragState();
    });
  }

  private onFilterKeyDown = (ev: KeyboardEvent): void => {
    if (ev.isComposing || ev.keyCode === 229) return;
    if (this.renamingId !== null) return;

    const options = this.getOptions();
    if (ev.altKey && !ev.metaKey && !ev.ctrlKey && (ev.key === "ArrowUp" || ev.key === "ArrowDown")) {
      if (!this.isFiltering() && this.opts.getBuffers().length > 1) {
        ev.preventDefault();
        const picked = options[this.activeIndex];
        if (picked && picked.kind === "buffer") {
          const delta = ev.key === "ArrowUp" ? -1 : 1;
          void this.triggerMove(picked.buffer.id, this.activeIndex + delta);
        }
      }
      return;
    }

    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      if (options.length > 0) {
        this.activeIndex = (this.activeIndex + 1) % options.length;
        this.syncHighlight();
      }
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      if (options.length > 0) {
        this.activeIndex = (this.activeIndex - 1 + options.length) % options.length;
        this.syncHighlight();
      }
    } else if (ev.key === "F2") {
      const picked = options[this.activeIndex];
      if (picked && picked.kind === "buffer") {
        ev.preventDefault();
        this.startInlineRename(picked.buffer.id);
      }
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      const picked = options[this.activeIndex];
      if (!picked) return;
      if (picked.kind === "buffer") {
        this.close();
        void this.opts.onSelectBuffer(picked.buffer.id);
      } else {
        void this.triggerCreate(picked.name);
      }
    } else if (ev.key === "Escape") {
      ev.preventDefault();
      this.close();
    }
  };
}
