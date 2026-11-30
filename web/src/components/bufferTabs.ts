import { t } from "../i18n";
import { createIcon, type IconName } from "../icons";
import type { BufferDto } from "../types";
import { computeMoveTarget, type BufferMoveTarget } from "./bufferMatch";

export interface BufferTabsOptions {
  readonly onSelectBuffer: (bufferId: string) => void | Promise<void>;
  readonly onMoveBuffer: (bufferId: string, target: BufferMoveTarget) => void | Promise<void>;
  readonly onRequestRename: (bufferId: string) => void;
  readonly onRequestDelete: (buffer: BufferDto) => void;
  readonly onOverflowChange?: (overflowing: boolean) => void;
}

function supportsScrollTimeline(): boolean {
  return (
    typeof CSS !== "undefined" &&
    typeof CSS.supports === "function" &&
    CSS.supports("animation-timeline", "scroll()")
  );
}

/**
 * Topbar horizontal notebook tab strip with scrollability fades, overflow chevron controls,
 * mouse-wheel horizontal scrolling, drag-and-drop reordering, and right-click context menu.
 */
export class BufferTabsController {
  public readonly element: HTMLDivElement;
  public readonly contextMenuEl: HTMLDivElement;

  private readonly prevBtnEl: HTMLButtonElement;
  private readonly navEl: HTMLElement;
  private readonly nextBtnEl: HTMLButtonElement;

  private buffers: BufferDto[] = [];
  private lastActiveBufferId: string | null = null;
  private overflowing = false;

  private draggingId: string | null = null;
  private dropIndicator: { readonly targetId: string; readonly side: "before" | "after" } | null = null;

  private contextBufferId: string | null = null;
  private contextTriggerEl: HTMLButtonElement | null = null;
  private ctxStyleSheet: CSSStyleSheet | null = null;

  private resizeObserver: ResizeObserver | null = null;
  private edgeObserver: IntersectionObserver | null = null;
  private observedFirstEl: Element | null = null;
  private observedLastEl: Element | null = null;

  constructor(private readonly opts: BufferTabsOptions) {
    this.element = document.createElement("div");
    this.element.className = "buffer-tabs-wrap";

    this.prevBtnEl = document.createElement("button");
    this.prevBtnEl.type = "button";
    this.prevBtnEl.className = "btn btn-ghost btn-icon-only buf-tabs-scroll-btn buf-tabs-scroll-prev";
    this.prevBtnEl.dataset.testid = "buf-tabs-scroll-prev";
    this.prevBtnEl.hidden = true;
    this.prevBtnEl.setAttribute("aria-label", t("topbar.scrollTabsLeft"));
    this.prevBtnEl.title = t("topbar.scrollTabsLeft");
    this.prevBtnEl.appendChild(createIcon("chevron-left", "xs"));
    this.prevBtnEl.addEventListener("click", () => this.scrollByStep(-1));

    this.navEl = document.createElement("nav");
    this.navEl.className = "buffer-tabs";
    this.navEl.setAttribute("aria-label", t("topbar.buffersNav"));
    this.navEl.addEventListener("scroll", this.onNavScroll, { passive: true });
    this.navEl.addEventListener("wheel", this.onNavWheel, { passive: false });

    this.nextBtnEl = document.createElement("button");
    this.nextBtnEl.type = "button";
    this.nextBtnEl.className = "btn btn-ghost btn-icon-only buf-tabs-scroll-btn buf-tabs-scroll-next";
    this.nextBtnEl.dataset.testid = "buf-tabs-scroll-next";
    this.nextBtnEl.hidden = true;
    this.nextBtnEl.setAttribute("aria-label", t("topbar.scrollTabsRight"));
    this.nextBtnEl.title = t("topbar.scrollTabsRight");
    this.nextBtnEl.appendChild(createIcon("chevron-right", "xs"));
    this.nextBtnEl.addEventListener("click", () => this.scrollByStep(1));

    this.element.append(this.prevBtnEl, this.navEl, this.nextBtnEl);

    this.contextMenuEl = document.createElement("div");
    this.contextMenuEl.className = "buf-context-menu hidden";
    this.contextMenuEl.dataset.testid = "buf-context-menu";
    this.contextMenuEl.setAttribute("role", "menu");
    this.contextMenuEl.setAttribute("aria-label", t("buffer.contextMenuAria"));
    this.contextMenuEl.addEventListener("keydown", this.onContextMenuKeyDown);

    if (typeof ResizeObserver === "function") {
      this.resizeObserver = new ResizeObserver(() => this.updateScrollIndicators());
      this.resizeObserver.observe(this.navEl);
    }

    document.addEventListener("pointerdown", this.onDocumentPointerDown, true);
    window.addEventListener("blur", this.onWindowBlur);
    window.addEventListener("resize", this.onWindowResize);
  }

  public isOverflowing(): boolean {
    return this.overflowing;
  }

  public isContextMenuOpen(): boolean {
    return !this.contextMenuEl.classList.contains("hidden");
  }

  public closeContextMenu(restoreFocus = false): void {
    if (!this.isContextMenuOpen()) return;
    this.contextMenuEl.classList.add("hidden");
    this.contextMenuEl.replaceChildren();
    const trigger = this.contextTriggerEl;
    this.contextBufferId = null;
    this.contextTriggerEl = null;
    if (restoreFocus && trigger?.isConnected) {
      trigger.focus();
    }
  }

  public render(buffers: readonly BufferDto[], activeBufferId: string | null): void {
    const prevActive = this.lastActiveBufferId;
    this.buffers = [...buffers];
    this.lastActiveBufferId = activeBufferId;

    if (this.contextBufferId && !this.buffers.some((b) => b.id === this.contextBufferId)) {
      this.closeContextMenu();
    }

    this.navEl.replaceChildren();
    const canReorder = this.buffers.length > 1;
    let activeBtn: HTMLButtonElement | null = null;

    for (const buf of this.buffers) {
      const isActive = buf.id === activeBufferId;
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `buf-tab${isActive ? " active" : ""}`;
      btn.dataset.bufferId = buf.id;
      btn.title = buf.name;
      btn.draggable = canReorder;
      if (isActive) {
        btn.setAttribute("aria-current", "page");
        activeBtn = btn;
      }

      // Keep exact `.buf-tab` textContent === buf.name (no counts/icons/symbols inside tab)
      const label = document.createElement("span");
      label.className = "buf-tab-label";
      label.textContent = buf.name;
      btn.appendChild(label);

      btn.addEventListener("click", () => {
        this.closeContextMenu();
        void this.opts.onSelectBuffer(buf.id);
      });
      btn.addEventListener("contextmenu", (ev) => {
        ev.preventDefault();
        this.openContextMenu(buf, btn, ev.clientX, ev.clientY);
      });

      this.bindTabDragEvents(btn, buf);
      this.navEl.appendChild(btn);
    }

    this.rebindEdgeObserver();

    if (activeBtn && (activeBufferId !== prevActive || prevActive === null)) {
      this.scrollActiveTabIntoView(activeBtn);
    }
    this.updateScrollIndicators();
  }

  public refreshLocale(): void {
    this.navEl.setAttribute("aria-label", t("topbar.buffersNav"));
    this.prevBtnEl.setAttribute("aria-label", t("topbar.scrollTabsLeft"));
    this.prevBtnEl.title = t("topbar.scrollTabsLeft");
    this.nextBtnEl.setAttribute("aria-label", t("topbar.scrollTabsRight"));
    this.nextBtnEl.title = t("topbar.scrollTabsRight");
    this.contextMenuEl.setAttribute("aria-label", t("buffer.contextMenuAria"));
    if (this.isContextMenuOpen() && this.contextBufferId) {
      const buf = this.buffers.find((b) => b.id === this.contextBufferId);
      if (buf) {
        this.populateContextMenu(buf);
      } else {
        this.closeContextMenu();
      }
    }
  }

  public updateScrollIndicators(): void {
    const maxScroll = Math.max(0, this.navEl.scrollWidth - this.navEl.clientWidth);
    const hasOverflow = maxScroll > 1;
    const canPrev = hasOverflow && this.navEl.scrollLeft > 1;
    const canNext = hasOverflow && this.navEl.scrollLeft < maxScroll - 1;

    this.prevBtnEl.hidden = !canPrev;
    this.nextBtnEl.hidden = !canNext;

    if (!supportsScrollTimeline()) {
      this.navEl.classList.toggle("more-start", canPrev);
      this.navEl.classList.toggle("more-end", canNext);
    }

    if (hasOverflow !== this.overflowing) {
      this.overflowing = hasOverflow;
      this.opts.onOverflowChange?.(hasOverflow);
    }
  }

  public destroy(): void {
    this.closeContextMenu();
    this.resizeObserver?.disconnect();
    this.resizeObserver = null;
    this.edgeObserver?.disconnect();
    this.edgeObserver = null;
    this.observedFirstEl = null;
    this.observedLastEl = null;
    this.navEl.removeEventListener("scroll", this.onNavScroll);
    this.navEl.removeEventListener("wheel", this.onNavWheel);
    document.removeEventListener("pointerdown", this.onDocumentPointerDown, true);
    window.removeEventListener("blur", this.onWindowBlur);
    window.removeEventListener("resize", this.onWindowResize);
    if (this.ctxStyleSheet && typeof document !== "undefined" && "adoptedStyleSheets" in document) {
      try {
        document.adoptedStyleSheets = Array.from(document.adoptedStyleSheets).filter(
          (sheet) => sheet !== this.ctxStyleSheet,
        );
      } catch {
        // ignore non-writable adoptedStyleSheets shims
      }
      this.ctxStyleSheet = null;
    }
  }

  private scrollActiveTabIntoView(tabEl: HTMLButtonElement): void {
    if (typeof tabEl.scrollIntoView !== "function") return;
    const opts = {
      block: "nearest",
      inline: "nearest",
      container: "nearest",
    } as ScrollIntoViewOptions;
    tabEl.scrollIntoView(opts);
  }

  private scrollByStep(dir: -1 | 1): void {
    const step = Math.max(120, Math.round((this.navEl.clientWidth || 240) * 0.65));
    const delta = dir * step;
    if (typeof this.navEl.scrollBy === "function") {
      try {
        this.navEl.scrollBy({ left: delta, behavior: "smooth" });
      } catch {
        this.navEl.scrollLeft += delta;
      }
    } else {
      this.navEl.scrollLeft += delta;
    }
    this.updateScrollIndicators();
  }

  private rebindEdgeObserver(): void {
    this.edgeObserver?.disconnect();
    this.edgeObserver = null;
    this.observedFirstEl = null;
    this.observedLastEl = null;

    if (supportsScrollTimeline() || typeof IntersectionObserver !== "function") {
      return;
    }
    const first = this.navEl.firstElementChild;
    const last = this.navEl.lastElementChild;
    if (!first || !last) {
      this.navEl.classList.remove("more-start", "more-end");
      return;
    }
    this.observedFirstEl = first;
    this.observedLastEl = last;
    this.edgeObserver = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.target === this.observedFirstEl) {
            this.navEl.classList.toggle("more-start", entry.intersectionRatio < 1);
          }
          if (entry.target === this.observedLastEl) {
            this.navEl.classList.toggle("more-end", entry.intersectionRatio < 1);
          }
        }
      },
      { root: this.navEl, threshold: 1, rootMargin: "1px" },
    );
    this.edgeObserver.observe(first);
    if (last !== first) {
      this.edgeObserver.observe(last);
    }
  }

  private computeDropSide(targetBtn: HTMLButtonElement, movingId: string, targetId: string, clientX: number): "before" | "after" {
    const rect = targetBtn.getBoundingClientRect();
    if (rect.width > 0) {
      return clientX >= rect.left + rect.width / 2 ? "after" : "before";
    }
    const movingIdx = this.buffers.findIndex((b) => b.id === movingId);
    const targetIdx = this.buffers.findIndex((b) => b.id === targetId);
    return movingIdx >= 0 && targetIdx >= 0 && movingIdx < targetIdx ? "after" : "before";
  }

  private clearDropIndicator(): void {
    if (!this.dropIndicator) return;
    for (const tab of this.navEl.querySelectorAll<HTMLElement>(".buf-tab.is-drop-before, .buf-tab.is-drop-after")) {
      tab.classList.remove("is-drop-before", "is-drop-after");
    }
    this.dropIndicator = null;
  }

  private setDropIndicator(targetBtn: HTMLButtonElement, targetId: string, side: "before" | "after"): void {
    if (this.dropIndicator?.targetId === targetId && this.dropIndicator.side === side) {
      return;
    }
    this.clearDropIndicator();
    this.dropIndicator = { targetId, side };
    targetBtn.classList.add(side === "after" ? "is-drop-after" : "is-drop-before");
  }

  private clearDragState(): void {
    this.draggingId = null;
    this.clearDropIndicator();
    for (const tab of this.navEl.querySelectorAll<HTMLElement>(".buf-tab.is-dragging")) {
      tab.classList.remove("is-dragging");
    }
  }

  private bindTabDragEvents(btn: HTMLButtonElement, buf: BufferDto): void {
    btn.addEventListener("dragstart", (ev) => {
      if (this.buffers.length <= 1) {
        ev.preventDefault();
        return;
      }
      this.closeContextMenu();
      this.draggingId = buf.id;
      btn.classList.add("is-dragging");
      if (ev.dataTransfer) {
        ev.dataTransfer.effectAllowed = "move";
        try {
          ev.dataTransfer.setData("text/plain", buf.id);
        } catch {
          // ignore synthetic DragEvent without mutable dataTransfer
        }
      }
    });

    btn.addEventListener("dragover", (ev) => {
      const movingId = this.draggingId || ev.dataTransfer?.getData("text/plain") || "";
      if (!movingId || movingId === buf.id) return;
      ev.preventDefault();
      if (ev.dataTransfer) {
        ev.dataTransfer.dropEffect = "move";
      }
      const side = this.computeDropSide(btn, movingId, buf.id, ev.clientX);
      this.setDropIndicator(btn, buf.id, side);
    });

    btn.addEventListener("dragleave", (ev) => {
      const related = ev.relatedTarget as Node | null;
      if (related && btn.contains(related)) return;
      if (this.dropIndicator?.targetId === buf.id) {
        this.clearDropIndicator();
      }
    });

    btn.addEventListener("drop", (ev) => {
      const movingId = this.draggingId || ev.dataTransfer?.getData("text/plain") || "";
      if (!movingId || movingId === buf.id) {
        this.clearDragState();
        return;
      }
      ev.preventDefault();
      const side =
        this.dropIndicator?.targetId === buf.id
          ? this.dropIndicator.side
          : this.computeDropSide(btn, movingId, buf.id, ev.clientX);
      const remaining = this.buffers.filter((b) => b.id !== movingId);
      const remIdx = remaining.findIndex((b) => b.id === buf.id);
      this.clearDragState();
      if (remIdx < 0) return;

      const targetIndex = side === "after" ? remIdx + 1 : remIdx;
      const moveTarget = computeMoveTarget(this.buffers, movingId, targetIndex);
      if (moveTarget) {
        void this.opts.onMoveBuffer(movingId, moveTarget);
      }
    });

    btn.addEventListener("dragend", () => {
      this.clearDragState();
    });
  }

  private ensureContextStyleSheet(): CSSStyleSheet | null {
    if (this.ctxStyleSheet) return this.ctxStyleSheet;
    if (
      typeof CSSStyleSheet !== "function" ||
      typeof document === "undefined" ||
      !("adoptedStyleSheets" in document)
    ) {
      return null;
    }
    try {
      const sheet = new CSSStyleSheet();
      if (typeof sheet.replaceSync !== "function") return null;
      const current = document.adoptedStyleSheets;
      if (!current) return null;
      document.adoptedStyleSheets = [...Array.from(current), sheet];
      this.ctxStyleSheet = sheet;
      return sheet;
    } catch {
      return null;
    }
  }

  private positionContextMenu(clientX: number, clientY: number): void {
    const vw = typeof window !== "undefined" ? window.innerWidth || 1280 : 1280;
    const vh = typeof window !== "undefined" ? window.innerHeight || 800 : 800;
    const rect = this.contextMenuEl.getBoundingClientRect();
    const menuW = rect.width > 0 ? rect.width : 176;
    const menuH = rect.height > 0 ? rect.height : 156;
    const x = Math.max(8, Math.min(vw - menuW - 8, Math.round(clientX)));
    const y = Math.max(8, Math.min(vh - menuH - 8, Math.round(clientY)));
    const sheet = this.ensureContextStyleSheet();
    if (sheet) {
      try {
        sheet.replaceSync(`.buf-context-menu { --ctx-x: ${x}px; --ctx-y: ${y}px; }`);
      } catch {
        // ignore environments where replaceSync fails
      }
    }
  }

  private populateContextMenu(buf: BufferDto): void {
    this.contextMenuEl.replaceChildren();
    const idx = this.buffers.findIndex((b) => b.id === buf.id);
    const isFirst = idx <= 0;
    const isLast = idx < 0 || idx >= this.buffers.length - 1;
    const isOnly = this.buffers.length <= 1;

    const addItem = (spec: {
      readonly testId: string;
      readonly icon: IconName;
      readonly label: string;
      readonly danger?: boolean;
      readonly disabled?: boolean;
      readonly title?: string;
      readonly onClick: () => void;
    }): void => {
      const item = document.createElement("button");
      item.type = "button";
      item.setAttribute("role", "menuitem");
      item.className = `menu-item${spec.danger ? " menu-item-danger" : ""}`;
      item.dataset.testid = spec.testId;
      item.disabled = Boolean(spec.disabled);
      if (spec.title) item.title = spec.title;
      const lbl = document.createElement("span");
      lbl.className = "menu-item-label";
      lbl.textContent = spec.label;
      item.append(createIcon(spec.icon, "xs", "menu-item-icon"), lbl);
      item.addEventListener("click", () => {
        if (item.disabled) return;
        this.closeContextMenu();
        spec.onClick();
      });
      this.contextMenuEl.appendChild(item);
    };

    const addSep = (): void => {
      const sep = document.createElement("div");
      sep.className = "menu-sep";
      sep.setAttribute("role", "separator");
      this.contextMenuEl.appendChild(sep);
    };

    addItem({
      testId: "buf-ctx-rename",
      icon: "pencil",
      label: t("buffer.rename"),
      onClick: () => this.opts.onRequestRename(buf.id),
    });

    addSep();

    addItem({
      testId: "buf-ctx-move-left",
      icon: "chevron-left",
      label: t("buffer.moveLeft"),
      disabled: isFirst,
      title: isFirst ? t("buffer.cannotMoveLeft") : undefined,
      onClick: () => {
        const target = computeMoveTarget(this.buffers, buf.id, idx - 1);
        if (target) void this.opts.onMoveBuffer(buf.id, target);
      },
    });

    addItem({
      testId: "buf-ctx-move-right",
      icon: "chevron-right",
      label: t("buffer.moveRight"),
      disabled: isLast,
      title: isLast ? t("buffer.cannotMoveRight") : undefined,
      onClick: () => {
        const target = computeMoveTarget(this.buffers, buf.id, idx + 1);
        if (target) void this.opts.onMoveBuffer(buf.id, target);
      },
    });

    addSep();

    addItem({
      testId: "buf-ctx-delete",
      icon: "trash",
      label: t("buffer.delete"),
      danger: true,
      disabled: isOnly,
      title: isOnly ? t("buffer.deleteLastDisabled") : undefined,
      onClick: () => this.opts.onRequestDelete(buf),
    });
  }

  private openContextMenu(buf: BufferDto, trigger: HTMLButtonElement, clientX: number, clientY: number): void {
    this.contextBufferId = buf.id;
    this.contextTriggerEl = trigger;
    this.populateContextMenu(buf);
    this.contextMenuEl.classList.remove("hidden");
    const rect = trigger.getBoundingClientRect();
    const x = clientX > 0 ? clientX : rect.left;
    const y = clientY > 0 ? clientY : rect.bottom + 4;
    this.positionContextMenu(x, y);
    const firstEnabled = this.contextMenuEl.querySelector<HTMLButtonElement>(".menu-item:not(:disabled)");
    firstEnabled?.focus();
  }

  private onNavScroll = (): void => {
    this.closeContextMenu();
    this.updateScrollIndicators();
  };

  private onNavWheel = (ev: WheelEvent): void => {
    if (this.navEl.scrollWidth <= this.navEl.clientWidth + 1) return;
    if (Math.abs(ev.deltaY) > Math.abs(ev.deltaX) && ev.deltaY !== 0) {
      ev.preventDefault();
      this.navEl.scrollLeft += ev.deltaY;
      this.updateScrollIndicators();
    }
  };

  private onDocumentPointerDown = (ev: PointerEvent): void => {
    if (!this.isContextMenuOpen()) return;
    if (ev.target instanceof Node && this.contextMenuEl.contains(ev.target)) return;
    this.closeContextMenu();
  };

  private onWindowBlur = (): void => {
    this.closeContextMenu();
  };

  private onWindowResize = (): void => {
    this.closeContextMenu();
    this.updateScrollIndicators();
  };

  private onContextMenuKeyDown = (ev: KeyboardEvent): void => {
    if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      this.closeContextMenu(true);
      return;
    }
    if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
      ev.preventDefault();
      const items = Array.from(this.contextMenuEl.querySelectorAll<HTMLButtonElement>(".menu-item:not(:disabled)"));
      if (items.length === 0) return;
      const curIdx = items.indexOf(document.activeElement as HTMLButtonElement);
      const delta = ev.key === "ArrowDown" ? 1 : -1;
      const nextIdx = curIdx < 0 ? 0 : (curIdx + delta + items.length) % items.length;
      items[nextIdx]?.focus();
    }
  };
}
