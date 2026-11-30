import { LocalApiError, type LocalApiClient } from "../api";
import { formatClipBytes } from "../clipUtils";
import {
  formatHistoryTimestamp,
  formatLocalDateTime,
  getPlatformUpgradeCommand,
  normalizeVersionLabel,
  t,
} from "../i18n";
import { createIcon } from "../icons";
import type {
  DeviceActionPrepareResponse,
  DeviceInfoDto,
  DeviceRevokeReason,
  DeviceScopeValue,
  LocalDevicesListResponse,
  RecommendedFollowup,
  SpaceQuotaDto,
  SyncStatusDto,
} from "../types";

const SVG_NS = "http://www.w3.org/2000/svg";
const SAFE_VIEWBOX_RE = /^[-0-9.\s]+$/;
const SAFE_LENGTH_RE = /^[0-9.%-]+$/;
const SAFE_HEX_COLOR_RE = /^#[0-9a-fA-F]{3,8}$/;
const SAFE_PATH_D_RE = /^[MmLlHhVvZz0-9.,\s-]+$/;
const SAFE_RENDERING_VALUES = new Set(["crispEdges", "geometricPrecision", "optimizeSpeed", "auto"]);

/**
 * Parse and reconstruct a pure-local `<svg>` QR code with a strict element & attribute allowlist
 * (`modern-web-guidance`: `sanitize-untrusted-html`, `SEC-03` / `SEC-06` CSP zero-inline-style).
 *
 * - Allows ONLY `<svg>`, `<rect>`, and `<path>` elements created via `document.createElementNS`.
 * - Strips `<script>`, `<style>`, `<foreignObject>`, `<image>`, `<use>`, `<a>`, event handlers (`on*`),
 *   inline `style=` attributes, and non-hex `fill` values (`url(...)`).
 */
export function sanitizeQrSvgElement(rawSvg: string): SVGSVGElement | null {
  if (!rawSvg || typeof rawSvg !== "string") return null;
  const parser = new DOMParser();
  const doc = parser.parseFromString(rawSvg, "image/svg+xml");
  if (doc.querySelector("parsererror")) return null;
  const root = doc.documentElement;
  if (!root || root.tagName.toLowerCase() !== "svg") return null;

  const outSvg = document.createElementNS(SVG_NS, "svg");
  outSvg.setAttribute("class", "devices-qr-svg");
  outSvg.setAttribute("role", "img");
  outSvg.setAttribute("aria-label", t("devices.title"));

  const viewBox = root.getAttribute("viewBox")?.trim() ?? "";
  if (!viewBox || !SAFE_VIEWBOX_RE.test(viewBox)) return null;
  outSvg.setAttribute("viewBox", viewBox);

  const shapeRendering = root.getAttribute("shape-rendering")?.trim() ?? "";
  if (shapeRendering && SAFE_RENDERING_VALUES.has(shapeRendering)) {
    outSvg.setAttribute("shape-rendering", shapeRendering);
  } else {
    outSvg.setAttribute("shape-rendering", "crispEdges");
  }

  const appendAllowedChildren = (srcParent: Element, dstParent: SVGElement): void => {
    for (const child of Array.from(srcParent.children)) {
      const tag = child.tagName.toLowerCase();
      if (tag === "rect") {
        const rect = document.createElementNS(SVG_NS, "rect");
        for (const attr of ["x", "y", "width", "height", "rx"] as const) {
          const val = child.getAttribute(attr)?.trim();
          if (val && SAFE_LENGTH_RE.test(val)) {
            rect.setAttribute(attr, val);
          }
        }
        const fill = child.getAttribute("fill")?.trim();
        if (fill && SAFE_HEX_COLOR_RE.test(fill)) {
          rect.setAttribute("fill", fill);
        }
        dstParent.appendChild(rect);
      } else if (tag === "path") {
        const d = child.getAttribute("d")?.trim();
        if (!d || !SAFE_PATH_D_RE.test(d)) continue;
        const path = document.createElementNS(SVG_NS, "path");
        path.setAttribute("d", d);
        const fill = child.getAttribute("fill")?.trim();
        if (fill && SAFE_HEX_COLOR_RE.test(fill)) {
          path.setAttribute("fill", fill);
        }
        dstParent.appendChild(path);
      } else if (tag === "g") {
        appendAllowedChildren(child, dstParent);
      }
      // All other elements (<script>, <style>, <foreignObject>, <a>, <image>, etc.) are dropped.
    }
  };

  appendAllowedChildren(root, outSvg);
  if (outSvg.children.length === 0) return null;
  return outSvg;
}

export interface DevicesModalOptions {
  readonly api: LocalApiClient;
  readonly getSyncStatus: () => SyncStatusDto | null;
  readonly getPlatform?: () => string | undefined;
  readonly onSyncNow: () => Promise<void>;
  readonly onSpaceJoined?: (syncUrl?: string) => Promise<void>;
  readonly onDevicesUpdated?: (
    devices: readonly Pick<DeviceInfoDto, "device_id" | "device_name">[],
    syncUrl?: string | null,
  ) => void;
  readonly showToast: (msg: string, isError?: boolean) => void;
}

type ModalSubPanel =
  | { readonly kind: "none" }
  | { readonly kind: "add"; name: string; scope: DeviceScopeValue }
  | {
      readonly kind: "qr";
      readonly mode: "add" | "refresh";
      readonly deviceId: string;
      readonly scope: string;
      readonly expiresAtMs: number;
      readonly pairingCode: string;
      readonly qrSvg: string;
    }
  | {
      readonly kind: "revoke";
      readonly device: DeviceInfoDto;
      reason: DeviceRevokeReason;
      confirmSelf: boolean;
      prepared: DeviceActionPrepareResponse | null;
    };

function isPointInsideRect(ev: PointerEvent, rect: DOMRect): boolean {
  if (rect.width === 0 && rect.height === 0) return true;
  return (
    ev.clientX >= rect.left &&
    ev.clientX <= rect.right &&
    ev.clientY >= rect.top &&
    ev.clientY <= rect.bottom
  );
}

function formatScopeLabel(scope: string): string {
  switch (scope) {
    case "read-write":
      return t("devices.scopeReadWrite");
    case "read+clip":
      return t("devices.scopeReadClip");
    case "read":
      return t("devices.scopeRead");
    case "clip-write":
      return t("devices.scopeClipWrite");
    default:
      return scope;
  }
}

export class DevicesModalController {
  public readonly dialogEl: HTMLDialogElement;

  private headerTitleEl!: HTMLHeadingElement;
  private headerMetaEl!: HTMLElement;
  private syncNowBtnEl!: HTMLButtonElement;
  private syncNowLabelEl!: HTMLSpanElement;
  private addBtnEl!: HTMLButtonElement;
  private addBtnLabelEl!: HTMLSpanElement;
  private closeBtnEl!: HTMLButtonElement;
  private bodyEl!: HTMLElement;

  private loading = false;
  private syncBusy = false;
  private actionBusy = false;
  private modeState: "ready" | "unconfigured" | "revoked" | "upgrade_required" | "error" = "unconfigured";
  private data: LocalDevicesListResponse | null = null;
  private errorDetails: Record<string, unknown> | null = null;
  private errorMessage: string | null = null;
  private inlineError: string | null = null;
  private activeFollowup: RecommendedFollowup = "none";
  private subPanel: ModalSubPanel = { kind: "none" };
  private renamingDeviceId: string | null = null;
  private renameDraft = "";
  private onboardTab: "create" | "claim" | "recover" = "create";
  private onboardInviteCode = "";
  private onboardDeviceName = "";
  private onboardPairingCode = "";
  private onboardSpaceLocator = "";
  private onboardRecoveryWords = "";
  private onboardRevokeExisting = false;
  private createdSpaceLocator: string | null = null;
  private createdRecoveryWords: string | null = null;
  private pointerDownOutside = false;
  private loadSeq = 0;

  constructor(private readonly opts: DevicesModalOptions) {
    this.dialogEl = document.createElement("dialog");
    this.dialogEl.className = "modal devices-modal";
    this.dialogEl.dataset.testid = "devices-modal";
    this.dialogEl.setAttribute("aria-labelledby", "devices-modal-title");

    this.buildChrome();
    this.bindDialogEvents();
  }

  private buildChrome(): void {
    const header = document.createElement("div");
    header.className = "devices-modal-header";

    const titleWrap = document.createElement("div");
    titleWrap.className = "devices-modal-title-wrap";

    this.headerTitleEl = document.createElement("h2");
    this.headerTitleEl.id = "devices-modal-title";
    this.headerTitleEl.className = "devices-modal-title";
    this.headerTitleEl.textContent = t("devices.title");

    this.headerMetaEl = document.createElement("div");
    this.headerMetaEl.className = "devices-modal-meta";

    titleWrap.append(this.headerTitleEl, this.headerMetaEl);

    const actions = document.createElement("div");
    actions.className = "devices-modal-header-actions";

    this.syncNowBtnEl = document.createElement("button");
    this.syncNowBtnEl.type = "button";
    this.syncNowBtnEl.className = "btn btn-sm btn-has-icon";
    this.syncNowBtnEl.dataset.testid = "devices-sync-now-btn";
    this.syncNowLabelEl = document.createElement("span");
    this.syncNowLabelEl.textContent = t("devices.syncNow");
    this.syncNowBtnEl.append(createIcon("refresh-cw", "xs"), this.syncNowLabelEl);
    this.syncNowBtnEl.addEventListener("click", () => void this.handleSyncNowClick());

    this.addBtnEl = document.createElement("button");
    this.addBtnEl.type = "button";
    this.addBtnEl.className = "btn btn-primary btn-sm btn-has-icon";
    this.addBtnEl.dataset.testid = "devices-add-btn";
    this.addBtnLabelEl = document.createElement("span");
    this.addBtnLabelEl.textContent = t("devices.addBtn");
    this.addBtnEl.append(createIcon("plus", "xs"), this.addBtnLabelEl);
    this.addBtnEl.addEventListener("click", () => {
      if (this.modeState !== "ready") return;
      this.inlineError = null;
      this.subPanel = { kind: "add", name: "", scope: "read+clip" };
      this.renderBody();
      const input = this.bodyEl.querySelector<HTMLInputElement>('[data-testid="devices-add-name"]');
      input?.focus();
    });

    this.closeBtnEl = document.createElement("button");
    this.closeBtnEl.type = "button";
    this.closeBtnEl.className = "btn btn-ghost btn-icon btn-icon-only";
    this.closeBtnEl.dataset.testid = "devices-modal-close";
    this.closeBtnEl.setAttribute("autofocus", "");
    this.closeBtnEl.setAttribute("aria-label", t("topbar.close"));
    this.closeBtnEl.title = t("topbar.close");
    const sr = document.createElement("span");
    sr.className = "sr-only";
    sr.textContent = t("topbar.close");
    this.closeBtnEl.append(createIcon("x", "xs"), sr);
    this.closeBtnEl.addEventListener("click", () => this.close());

    actions.append(this.syncNowBtnEl, this.addBtnEl, this.closeBtnEl);
    header.append(titleWrap, actions);

    this.bodyEl = document.createElement("div");
    this.bodyEl.className = "devices-modal-body";

    this.dialogEl.append(header, this.bodyEl);
  }

  private bindDialogEvents(): void {
    // Pointerdown + pointerup bounding-rect light-dismiss (`modern-web-guidance/dialog`)
    this.dialogEl.addEventListener("pointerdown", (ev) => {
      this.pointerDownOutside =
        ev.target === this.dialogEl && !isPointInsideRect(ev, this.dialogEl.getBoundingClientRect());
    });
    this.dialogEl.addEventListener("pointerup", (ev) => {
      if (
        this.pointerDownOutside &&
        ev.target === this.dialogEl &&
        !isPointInsideRect(ev, this.dialogEl.getBoundingClientRect())
      ) {
        this.pointerDownOutside = false;
        this.close();
        return;
      }
      this.pointerDownOutside = false;
    });
    this.dialogEl.addEventListener("close", () => {
      this.onDialogClosed();
    });
  }

  private onDialogClosed(): void {
    const hadSecrets =
      this.subPanel.kind === "qr" ||
      this.createdRecoveryWords !== null ||
      this.onboardInviteCode.length > 0 ||
      this.onboardPairingCode.length > 0 ||
      this.onboardRecoveryWords.length > 0;
    this.subPanel = { kind: "none" };
    this.renamingDeviceId = null;
    this.renameDraft = "";
    this.createdRecoveryWords = null;
    this.clearSensitiveOnboardingInputs();
    this.inlineError = null;
    this.pointerDownOutside = false;
    for (const secretEl of this.bodyEl.querySelectorAll<HTMLElement>(
      '[data-testid="space-recovery-words-value"], [data-testid="devices-pairing-code"]',
    )) {
      secretEl.textContent = "";
    }
    if (hadSecrets) {
      this.renderBody();
    }
  }

  private clearSensitiveOnboardingInputs(): void {
    this.onboardInviteCode = "";
    this.onboardPairingCode = "";
    this.onboardRecoveryWords = "";
  }

  isOpen(): boolean {
    return this.dialogEl.open || this.dialogEl.hasAttribute("open");
  }

  async open(): Promise<void> {
    this.dialogEl.returnValue = "";
    this.inlineError = null;
    if (!this.isOpen()) {
      if (typeof this.dialogEl.showModal === "function") {
        try {
          this.dialogEl.showModal();
        } catch {
          this.dialogEl.setAttribute("open", "");
        }
      } else {
        this.dialogEl.setAttribute("open", "");
      }
    }
    await this.refresh();
  }

  close(): void {
    if (!this.isOpen()) return;
    this.onDialogClosed();
    if (typeof this.dialogEl.close === "function" && this.dialogEl.open) {
      this.dialogEl.close();
    } else {
      this.dialogEl.removeAttribute("open");
    }
  }

  /** Wipe one-time pairing codes, recovery words, & QR SVGs immediately on tab hide (`SEC-03`). */
  scrubSensitiveState(): void {
    const hadSecrets =
      this.subPanel.kind === "qr" ||
      this.createdRecoveryWords !== null ||
      this.onboardInviteCode.length > 0 ||
      this.onboardPairingCode.length > 0 ||
      this.onboardRecoveryWords.length > 0;
    this.clearSensitiveOnboardingInputs();
    this.createdRecoveryWords = null;
    if (this.subPanel.kind === "qr") {
      this.subPanel = { kind: "none" };
    }
    for (const secretEl of this.bodyEl.querySelectorAll<HTMLElement>(
      '[data-testid="space-recovery-words-value"], [data-testid="devices-pairing-code"]',
    )) {
      secretEl.textContent = "";
    }
    if (hadSecrets) {
      this.renderBody();
    }
  }

  refreshLocale(): void {
    this.headerTitleEl.textContent = t("devices.title");
    this.syncNowLabelEl.textContent = this.syncBusy ? t("devices.syncing") : t("devices.syncNow");
    this.addBtnLabelEl.textContent = t("devices.addBtn");
    this.closeBtnEl.setAttribute("aria-label", t("topbar.close"));
    this.closeBtnEl.title = t("topbar.close");
    const sr = this.closeBtnEl.querySelector<HTMLElement>(".sr-only");
    if (sr) sr.textContent = t("topbar.close");
    if (this.isOpen()) {
      this.renderHeaderMeta();
      this.renderBody();
    }
  }

  destroy(): void {
    this.close();
  }

  async refresh(): Promise<void> {
    const seq = ++this.loadSeq;
    const status = this.opts.getSyncStatus();
    if (!this.opts.api.listDevices) {
      this.modeState =
        status?.sync_state === "device_revoked"
          ? "revoked"
          : status?.sync_state === "upgrade_required" || status?.upgrade_required
            ? "upgrade_required"
            : "unconfigured";
      this.data = null;
      this.errorDetails = null;
      this.loading = false;
      this.renderHeaderMeta();
      this.renderBody();
      return;
    }

    this.loading = true;
    this.renderHeaderMeta();
    this.renderBody();
    try {
      const res = await this.opts.api.listDevices();
      if (seq !== this.loadSeq) return;
      this.data = res;
      this.modeState = "ready";
      this.errorDetails = null;
      this.errorMessage = null;
      this.opts.onDevicesUpdated?.(res.devices, res.sync_url);
    } catch (e) {
      if (seq !== this.loadSeq) return;
      this.data = null;
      if (e instanceof LocalApiError) {
        this.errorDetails = e.body.details ?? null;
        this.errorMessage = e.body.message;
        if (e.body.code === "DEVICE_REVOKED") {
          this.modeState = "revoked";
        } else if (e.status === 426 || e.body.code === "CLIENT_UPGRADE_REQUIRED") {
          this.modeState = "upgrade_required";
        } else if (e.body.code === "SYNC_OFFLINE") {
          this.modeState =
            status?.sync_state === "upgrade_required" || status?.upgrade_required
              ? "upgrade_required"
              : "unconfigured";
        } else {
          this.modeState =
            status?.sync_state === "upgrade_required" || status?.upgrade_required
              ? "upgrade_required"
              : "error";
        }
      } else {
        this.modeState =
          status?.sync_state === "device_revoked"
            ? "revoked"
            : status?.sync_state === "upgrade_required" || status?.upgrade_required
              ? "upgrade_required"
              : "error";
        this.errorMessage = e instanceof Error ? e.message : String(e);
      }
    } finally {
      if (seq === this.loadSeq) {
        this.loading = false;
        this.renderHeaderMeta();
        this.renderBody();
      }
    }
  }

  private resolvePlatform(): string | undefined {
    const status = this.opts.getSyncStatus();
    if (typeof this.data?.platform === "string" && this.data.platform.trim()) {
      return this.data.platform;
    }
    if (typeof this.errorDetails?.platform === "string" && this.errorDetails.platform.trim()) {
      return this.errorDetails.platform;
    }
    if (typeof status?.platform === "string" && status.platform.trim()) {
      return status.platform;
    }
    return this.opts.getPlatform?.();
  }

  private resolveVersionState(): {
    readonly isUpgradeRequired: boolean;
    readonly isUpdateAvailable: boolean;
    readonly minVersion: string | null;
    readonly latestVersion: string | null;
    readonly upgradeCommand: string;
  } {
    const status = this.opts.getSyncStatus();
    const isUpgradeRequired =
      this.modeState === "upgrade_required" ||
      status?.sync_state === "upgrade_required" ||
      status?.upgrade_required === true ||
      this.data?.sync_state === "upgrade_required" ||
      this.data?.upgrade_required === true;
    const minRaw =
      this.data?.min_client_version ??
      (typeof this.errorDetails?.min_version === "string" ? this.errorDetails.min_version : null) ??
      (typeof this.errorDetails?.min_client_version === "string"
        ? this.errorDetails.min_client_version
        : null) ??
      status?.min_client_version ??
      null;
    const latestRaw =
      this.data?.latest_client_version ??
      (typeof this.errorDetails?.latest_version === "string" ? this.errorDetails.latest_version : null) ??
      (typeof this.errorDetails?.latest_client_version === "string"
        ? this.errorDetails.latest_client_version
        : null) ??
      status?.latest_client_version ??
      null;
    const minVersion = normalizeVersionLabel(minRaw);
    const latestVersion = normalizeVersionLabel(latestRaw);
    const isUpdateAvailable =
      !isUpgradeRequired && Boolean(this.data?.update_available ?? status?.update_available);
    return {
      isUpgradeRequired,
      isUpdateAvailable,
      minVersion,
      latestVersion,
      upgradeCommand: getPlatformUpgradeCommand(this.resolvePlatform()),
    };
  }

  private async handleSyncNowClick(): Promise<void> {
    if (this.syncBusy || this.modeState === "revoked" || this.resolveVersionState().isUpgradeRequired) return;
    this.syncBusy = true;
    this.syncNowBtnEl.disabled = true;
    this.syncNowLabelEl.textContent = t("devices.syncing");
    try {
      await this.opts.onSyncNow();
      await this.refresh();
    } finally {
      this.syncBusy = false;
      this.renderHeaderMeta();
      this.syncNowLabelEl.textContent = t("devices.syncNow");
    }
  }

  private renderHeaderMeta(): void {
    this.headerMetaEl.replaceChildren();
    const { isUpgradeRequired } = this.resolveVersionState();
    const canManage = this.modeState === "ready" && !this.loading && !isUpgradeRequired;
    this.addBtnEl.disabled = !canManage;
    this.syncNowBtnEl.disabled =
      this.syncBusy ||
      isUpgradeRequired ||
      this.modeState === "revoked" ||
      this.modeState === "unconfigured";

    const spaceId =
      this.data?.space_id ??
      (typeof this.errorDetails?.space_id === "string" ? this.errorDetails.space_id : null);
    const syncUrl =
      this.data?.sync_url ??
      (typeof this.errorDetails?.sync_url === "string" ? this.errorDetails.sync_url : null);

    if (spaceId) {
      const chip = document.createElement("span");
      chip.className = "devices-meta-chip";
      chip.textContent = spaceId;
      this.headerMetaEl.appendChild(chip);
    }
    if (this.data?.space_locator) {
      const locator = this.data.space_locator;
      const copyLocBtn = document.createElement("button");
      copyLocBtn.type = "button";
      copyLocBtn.className = "btn btn-ghost btn-sm btn-has-icon devices-locator-chip-btn";
      copyLocBtn.dataset.testid = "space-copy-locator-chip";
      const lbl = document.createElement("span");
      lbl.textContent = t("devices.copyLocator");
      copyLocBtn.append(createIcon("copy", "xs"), lbl);
      copyLocBtn.addEventListener("click", () => this.copyToClipboard(locator, t("devices.copiedLocator")));
      this.headerMetaEl.appendChild(copyLocBtn);
    }
    if (syncUrl) {
      let hostLabel = syncUrl;
      try {
        hostLabel = new URL(syncUrl).host || syncUrl;
      } catch {
        // keep raw
      }
      const hostSpan = document.createElement("span");
      hostSpan.className = "devices-meta-url";
      hostSpan.textContent = hostLabel;
      this.headerMetaEl.appendChild(hostSpan);
    }
  }

  private renderBody(): void {
    this.bodyEl.replaceChildren();

    if (this.activeFollowup !== "none") {
      this.bodyEl.appendChild(this.renderFollowupBanner(this.activeFollowup));
    }

    if (this.inlineError) {
      const errBanner = document.createElement("div");
      errBanner.className = "devices-callout devices-callout-error";
      errBanner.dataset.testid = "devices-inline-error";
      errBanner.setAttribute("role", "alert");
      const msg = document.createElement("span");
      msg.textContent = this.inlineError;
      errBanner.append(createIcon("alert-triangle", "xs"), msg);
      this.bodyEl.appendChild(errBanner);
    }

    if (this.loading && !this.data) {
      const loadingEl = document.createElement("div");
      loadingEl.className = "modal-empty";
      loadingEl.textContent = t("devices.loading");
      this.bodyEl.appendChild(loadingEl);
      return;
    }

    if (this.modeState === "revoked") {
      this.bodyEl.appendChild(this.renderRevokedCallout());
      return;
    }

    const verState = this.resolveVersionState();

    if (this.modeState === "upgrade_required") {
      this.bodyEl.appendChild(this.renderUpgradeRequiredCard(verState));
      return;
    }

    if (this.modeState === "unconfigured") {
      if (verState.isUpdateAvailable && verState.latestVersion) {
        this.bodyEl.appendChild(this.renderUpdateAvailableCard(verState));
      }
      this.bodyEl.appendChild(this.renderUnconfiguredCallout());
      return;
    }

    if (this.modeState === "error" || !this.data) {
      const errBox = document.createElement("div");
      errBox.className = "devices-callout devices-callout-error";
      errBox.textContent = this.errorMessage ?? "Failed to load devices";
      this.bodyEl.appendChild(errBox);
      return;
    }

    if (verState.isUpgradeRequired) {
      this.bodyEl.appendChild(this.renderUpgradeRequiredCard(verState));
    } else if (verState.isUpdateAvailable) {
      this.bodyEl.appendChild(this.renderUpdateAvailableCard(verState));
    }

    if (this.createdSpaceLocator || this.createdRecoveryWords) {
      this.bodyEl.appendChild(
        this.renderLocatorCard(this.createdSpaceLocator ?? this.data.space_locator ?? "", this.createdRecoveryWords),
      );
    }

    if (this.data.space_quota) {
      this.bodyEl.appendChild(this.renderSpaceQuota(this.data.space_quota));
    }

    if (this.subPanel.kind === "add") {
      this.bodyEl.appendChild(this.renderAddPanel(this.subPanel));
    } else if (this.subPanel.kind === "qr") {
      this.bodyEl.appendChild(this.renderQrPanel(this.subPanel));
    } else if (this.subPanel.kind === "revoke") {
      this.bodyEl.appendChild(this.renderRevokePanel(this.subPanel));
    }

    this.bodyEl.appendChild(this.renderDevicesList(this.data.devices));
  }

  private renderFollowupBanner(followup: RecommendedFollowup): HTMLElement {
    const box = document.createElement("div");
    box.className = "devices-callout devices-callout-warn";
    box.dataset.testid = "devices-followup-banner";

    const head = document.createElement("div");
    head.className = "devices-callout-head";
    const title = document.createElement("strong");
    title.textContent = t("devices.followupTitle");
    const dismiss = document.createElement("button");
    dismiss.type = "button";
    dismiss.className = "btn btn-sm";
    dismiss.dataset.testid = "devices-followup-dismiss";
    dismiss.textContent = t("alert.dismiss");
    dismiss.addEventListener("click", () => {
      this.activeFollowup = "none";
      this.renderBody();
    });
    head.append(title, dismiss);
    box.appendChild(head);

    if (followup === "keyring_rotate" || followup === "both") {
      const p = document.createElement("p");
      p.className = "devices-callout-text";
      p.textContent = t("devices.followupKeyring");
      const pre = document.createElement("pre");
      pre.className = "devices-cli-code";
      pre.textContent = "mynote keyring rotate";
      box.append(p, pre);
    }
    if (followup === "clip_rotate" || followup === "both") {
      const p = document.createElement("p");
      p.className = "devices-callout-text";
      p.textContent = t("devices.followupClip");
      const pre = document.createElement("pre");
      pre.className = "devices-cli-code";
      pre.textContent = "mynote clip rotate-key";
      box.append(p, pre);
    }
    return box;
  }

  private renderRevokedCallout(): HTMLElement {
    const box = document.createElement("section");
    box.className = "devices-callout devices-callout-error";
    box.dataset.testid = "devices-revoked-callout";

    const head = document.createElement("div");
    head.className = "devices-callout-title-row";
    const h3 = document.createElement("h3");
    h3.textContent = t("devices.revokedTitle");
    head.append(createIcon("shield-alert", "sm"), h3);

    const body = document.createElement("p");
    body.className = "devices-callout-text";
    body.textContent = t("devices.revokedBody");

    const hint = document.createElement("p");
    hint.className = "devices-callout-text";
    hint.textContent = t("devices.revokedHint");

    const pre = document.createElement("pre");
    pre.className = "devices-cli-code";
    pre.textContent = "mynote device claim";

    box.append(head, body, hint, pre);
    return box;
  }

  private renderUpgradeRequiredCard(verState: {
    readonly minVersion: string | null;
    readonly latestVersion: string | null;
    readonly upgradeCommand: string;
  }): HTMLElement {
    const box = document.createElement("section");
    box.className = "devices-callout devices-callout-warn";
    box.dataset.testid = "devices-upgrade-required-card";
    box.setAttribute("role", "alert");

    const head = document.createElement("div");
    head.className = "devices-callout-head";
    const titleRow = document.createElement("div");
    titleRow.className = "devices-callout-title-row";
    const h3 = document.createElement("h3");
    h3.textContent = t("devices.upgradeRequiredTitle");
    titleRow.append(createIcon("alert-triangle", "sm"), h3);
    head.appendChild(titleRow);
    if (verState.latestVersion) {
      const badge = document.createElement("span");
      badge.className = "devices-badge";
      badge.textContent = `v${verState.latestVersion}`;
      head.appendChild(badge);
    }

    const body = document.createElement("p");
    body.className = "devices-callout-text";
    body.textContent = verState.minVersion
      ? t("devices.upgradeRequiredBody", { min: verState.minVersion })
      : t("devices.upgradeRequiredBodyNoMin");

    const pre = document.createElement("pre");
    pre.className = "devices-cli-code";
    pre.dataset.testid = "devices-upgrade-command";
    pre.textContent = verState.upgradeCommand;

    const actions = document.createElement("div");
    actions.className = "devices-form-actions";
    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "btn btn-primary btn-sm btn-has-icon";
    copyBtn.dataset.testid = "devices-copy-upgrade-cmd-btn";
    const copyLbl = document.createElement("span");
    copyLbl.textContent = t("upgrade.copyCmd");
    copyBtn.append(createIcon("copy", "xs"), copyLbl);
    copyBtn.addEventListener("click", () =>
      this.copyToClipboard(verState.upgradeCommand, t("upgrade.copiedCmd")),
    );
    actions.appendChild(copyBtn);

    box.append(head, body, pre, actions);
    return box;
  }

  private renderUpdateAvailableCard(verState: {
    readonly latestVersion: string | null;
    readonly upgradeCommand: string;
  }): HTMLElement {
    const latestLabel = verState.latestVersion ?? "latest";
    const box = document.createElement("section");
    box.className = "devices-callout devices-callout-info";
    box.dataset.testid = "devices-update-available-card";

    const head = document.createElement("div");
    head.className = "devices-callout-title-row";
    const h3 = document.createElement("h3");
    h3.textContent = t("devices.updateAvailableTitle", { latest: latestLabel });
    head.append(createIcon("download", "sm"), h3);

    const body = document.createElement("p");
    body.className = "devices-callout-text";
    body.textContent = t("devices.updateAvailableBody", { latest: latestLabel });

    const pre = document.createElement("pre");
    pre.className = "devices-cli-code";
    pre.dataset.testid = "devices-update-command";
    pre.textContent = verState.upgradeCommand;

    const actions = document.createElement("div");
    actions.className = "devices-form-actions";
    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "btn btn-primary btn-sm btn-has-icon";
    copyBtn.dataset.testid = "devices-copy-update-cmd-btn";
    const copyLbl = document.createElement("span");
    copyLbl.textContent = t("upgrade.copyCmd");
    copyBtn.append(createIcon("copy", "xs"), copyLbl);
    copyBtn.addEventListener("click", () =>
      this.copyToClipboard(verState.upgradeCommand, t("upgrade.copiedCmd")),
    );
    actions.appendChild(copyBtn);

    box.append(head, body, pre, actions);
    return box;
  }

  private copyToClipboard(text: string, okMsg: string): void {
    if (navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(text).then(
        () => this.opts.showToast(okMsg),
        () => this.opts.showToast(t("block.toastClipboardUnavailable"), true),
      );
    } else {
      this.opts.showToast(t("block.toastClipboardUnavailable"), true);
    }
  }

  private renderLocatorCard(locator: string, recoveryWords: string | null): HTMLElement {
    const card = document.createElement("section");
    card.className = "devices-callout devices-callout-warn";
    card.dataset.testid = "space-locator-card";

    const head = document.createElement("div");
    head.className = "devices-callout-head";
    const title = document.createElement("strong");
    title.textContent = recoveryWords ? t("devices.spaceRecoveryCardTitle") : t("devices.spaceLocatorCardTitle");
    const dismiss = document.createElement("button");
    dismiss.type = "button";
    dismiss.className = "btn btn-sm";
    dismiss.dataset.testid = "space-locator-dismiss-btn";
    dismiss.textContent = t("alert.dismiss");
    dismiss.addEventListener("click", () => {
      for (const secretEl of card.querySelectorAll<HTMLElement>('[data-testid="space-recovery-words-value"]')) {
        secretEl.textContent = "";
      }
      this.createdSpaceLocator = null;
      this.createdRecoveryWords = null;
      this.renderBody();
    });
    head.append(title, dismiss);
    card.appendChild(head);

    const actions = document.createElement("div");
    actions.className = "devices-form-actions";

    if (recoveryWords) {
      const wordsNotice = document.createElement("p");
      wordsNotice.className = "devices-callout-text";
      wordsNotice.textContent = t("devices.spaceRecoveryWordsNotice");

      const wordsPre = document.createElement("pre");
      wordsPre.className = "devices-pairing-code";
      wordsPre.dataset.testid = "space-recovery-words-value";
      wordsPre.textContent = recoveryWords;

      const copyWordsBtn = document.createElement("button");
      copyWordsBtn.type = "button";
      copyWordsBtn.className = "btn btn-primary btn-sm btn-has-icon";
      copyWordsBtn.dataset.testid = "space-recovery-words-copy-btn";
      const copyWordsLbl = document.createElement("span");
      copyWordsLbl.textContent = t("devices.copyRecoveryWords");
      copyWordsBtn.append(createIcon("copy", "xs"), copyWordsLbl);
      copyWordsBtn.addEventListener("click", () =>
        this.copyToClipboard(recoveryWords, t("devices.copiedRecoveryWords")),
      );
      actions.appendChild(copyWordsBtn);
      card.append(wordsNotice, wordsPre);
    }

    if (locator) {
      const body = document.createElement("p");
      body.className = "devices-callout-text";
      body.textContent = t("devices.spaceLocatorCardBody");

      const pre = document.createElement("pre");
      pre.className = "devices-pairing-code";
      pre.dataset.testid = "space-locator-value";
      pre.textContent = locator;

      const copyBtn = document.createElement("button");
      copyBtn.type = "button";
      copyBtn.className = recoveryWords ? "btn btn-sm btn-has-icon" : "btn btn-primary btn-sm btn-has-icon";
      copyBtn.dataset.testid = "space-locator-copy-btn";
      const copyLbl = document.createElement("span");
      copyLbl.textContent = t("devices.copyLocator");
      copyBtn.append(createIcon("copy", "xs"), copyLbl);
      copyBtn.addEventListener("click", () => this.copyToClipboard(locator, t("devices.copiedLocator")));
      actions.appendChild(copyBtn);
      card.append(body, pre);
    }

    card.appendChild(actions);
    return card;
  }

  private renderUnconfiguredCallout(): HTMLElement {
    const box = document.createElement("section");
    box.className = "devices-callout";
    box.dataset.testid = "devices-unconfigured-callout";

    const head = document.createElement("div");
    head.className = "devices-callout-title-row";
    const h3 = document.createElement("h3");
    h3.textContent = t("devices.unconfiguredTitle");
    head.append(createIcon("monitor", "sm"), h3);

    const body = document.createElement("p");
    body.className = "devices-callout-text";
    body.textContent = t("devices.unconfiguredBody");
    box.append(head, body);

    const unclaimedFresh =
      typeof this.errorDetails?.unclaimed_fresh === "boolean" ? this.errorDetails.unclaimed_fresh : true;

    const tabBar = document.createElement("div");
    tabBar.className = "devices-onboard-tabs";
    tabBar.setAttribute("role", "tablist");
    const tabs: ReadonlyArray<{ id: "create" | "claim" | "recover"; label: string }> = [
      { id: "create", label: t("devices.spaceTabCreate") },
      { id: "claim", label: t("devices.spaceTabClaim") },
      { id: "recover", label: t("devices.spaceTabRecover") },
    ];
    for (const tab of tabs) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.role = "tab";
      btn.setAttribute("aria-selected", String(this.onboardTab === tab.id));
      btn.className = `devices-onboard-tab${this.onboardTab === tab.id ? " is-active" : ""}`;
      btn.dataset.testid = `space-tab-${tab.id}`;
      btn.textContent = tab.label;
      btn.addEventListener("click", () => {
        if (this.onboardTab === tab.id) return;
        this.onboardTab = tab.id;
        this.inlineError = null;
        this.renderBody();
      });
      tabBar.appendChild(btn);
    }
    box.appendChild(tabBar);

    if (!unclaimedFresh && (this.onboardTab === "claim" || this.onboardTab === "recover")) {
      const warn = document.createElement("div");
      warn.className = "devices-callout devices-callout-warn";
      warn.dataset.testid = "space-dirty-warning";
      const warnText = document.createElement("span");
      warnText.textContent = t("devices.spaceDirtyWarning");
      warn.append(warnText);
      box.appendChild(warn);
    }

    const form = document.createElement("form");
    form.className = "devices-form";

    if (this.onboardTab === "create") {
      const hint = document.createElement("p");
      hint.className = "devices-callout-text";
      hint.textContent = t("devices.spaceCreateHint");

      const invLabel = document.createElement("label");
      invLabel.className = "devices-field-label";
      invLabel.textContent = t("devices.spaceInviteLabel");
      const invInput = document.createElement("input");
      invInput.type = "text";
      invInput.className = "input";
      invInput.autocomplete = "off";
      invInput.spellcheck = false;
      invInput.placeholder = t("devices.spaceInvitePlaceholder");
      invInput.value = this.onboardInviteCode;
      invInput.dataset.testid = "space-create-invite";

      const nameLabel = document.createElement("label");
      nameLabel.className = "devices-field-label";
      nameLabel.textContent = t("devices.nameLabel");
      const nameInput = document.createElement("input");
      nameInput.type = "text";
      nameInput.className = "input";
      nameInput.maxLength = 64;
      nameInput.placeholder = t("devices.namePlaceholder");
      nameInput.value = this.onboardDeviceName;
      nameInput.dataset.testid = "space-create-name";
      nameInput.addEventListener("input", () => {
        this.onboardDeviceName = nameInput.value;
      });

      const actions = document.createElement("div");
      actions.className = "devices-form-actions";
      const submitBtn = document.createElement("button");
      submitBtn.type = "submit";
      submitBtn.className = "btn btn-primary btn-sm";
      submitBtn.dataset.testid = "space-create-submit";
      submitBtn.disabled = this.actionBusy || this.onboardInviteCode.trim().length === 0;
      submitBtn.textContent = this.actionBusy ? t("devices.spaceCreating") : t("devices.spaceCreateSubmit");
      actions.appendChild(submitBtn);

      invInput.addEventListener("input", () => {
        this.onboardInviteCode = invInput.value;
        submitBtn.disabled = this.actionBusy || this.onboardInviteCode.trim().length === 0;
      });

      form.append(hint, invLabel, invInput, nameLabel, nameInput, actions);
      form.addEventListener("submit", (ev) => {
        ev.preventDefault();
        if (this.actionBusy || !this.onboardInviteCode.trim()) return;
        void this.executeSpaceCreate();
      });
    } else if (this.onboardTab === "claim") {
      const hint = document.createElement("p");
      hint.className = "devices-callout-text";
      hint.textContent = t("devices.spaceClaimHint");

      const codeLabel = document.createElement("label");
      codeLabel.className = "devices-field-label";
      codeLabel.textContent = t("devices.spaceClaimLabel");
      const codeInput = document.createElement("input");
      codeInput.type = "text";
      codeInput.className = "input";
      codeInput.autocomplete = "off";
      codeInput.spellcheck = false;
      codeInput.placeholder = t("devices.spaceClaimPlaceholder");
      codeInput.value = this.onboardPairingCode;
      codeInput.dataset.testid = "space-claim-code";

      const actions = document.createElement("div");
      actions.className = "devices-form-actions";
      const submitBtn = document.createElement("button");
      submitBtn.type = "submit";
      submitBtn.className = "btn btn-primary btn-sm";
      submitBtn.dataset.testid = "space-claim-submit";
      submitBtn.disabled = this.actionBusy || this.onboardPairingCode.trim().length === 0;
      submitBtn.textContent = this.actionBusy ? t("devices.spaceClaiming") : t("devices.spaceClaimSubmit");
      actions.appendChild(submitBtn);

      codeInput.addEventListener("input", () => {
        this.onboardPairingCode = codeInput.value;
        submitBtn.disabled = this.actionBusy || this.onboardPairingCode.trim().length === 0;
      });

      form.append(hint, codeLabel, codeInput, actions);
      form.addEventListener("submit", (ev) => {
        ev.preventDefault();
        if (this.actionBusy || !this.onboardPairingCode.trim()) return;
        void this.executeSpaceClaim();
      });
    } else {
      const locLabel = document.createElement("label");
      locLabel.className = "devices-field-label";
      locLabel.textContent = t("devices.spaceLocatorLabel");
      const locInput = document.createElement("input");
      locInput.type = "text";
      locInput.className = "input";
      locInput.autocomplete = "off";
      locInput.spellcheck = false;
      locInput.placeholder = t("devices.spaceLocatorPlaceholder");
      locInput.value = this.onboardSpaceLocator;
      locInput.dataset.testid = "space-recover-locator";

      const wordsLabel = document.createElement("label");
      wordsLabel.className = "devices-field-label";
      wordsLabel.textContent = t("devices.spaceWordsLabel");
      const wordsInput = document.createElement("textarea");
      wordsInput.className = "input devices-words-textarea";
      wordsInput.rows = 3;
      wordsInput.autocomplete = "off";
      wordsInput.spellcheck = false;
      wordsInput.placeholder = t("devices.spaceWordsPlaceholder");
      wordsInput.value = this.onboardRecoveryWords;
      wordsInput.dataset.testid = "space-recover-words";

      const nameLabel = document.createElement("label");
      nameLabel.className = "devices-field-label";
      nameLabel.textContent = t("devices.nameLabel");
      const nameInput = document.createElement("input");
      nameInput.type = "text";
      nameInput.className = "input";
      nameInput.maxLength = 64;
      nameInput.placeholder = t("devices.namePlaceholder");
      nameInput.value = this.onboardDeviceName;
      nameInput.dataset.testid = "space-recover-name";
      nameInput.addEventListener("input", () => {
        this.onboardDeviceName = nameInput.value;
      });

      const revLabel = document.createElement("label");
      revLabel.className = "devices-self-confirm";
      const revCb = document.createElement("input");
      revCb.type = "checkbox";
      revCb.checked = this.onboardRevokeExisting;
      revCb.dataset.testid = "space-recover-revoke-existing";
      revCb.addEventListener("change", () => {
        this.onboardRevokeExisting = revCb.checked;
      });
      const revSpan = document.createElement("span");
      revSpan.textContent = t("devices.spaceRevokeExisting");
      revLabel.append(revCb, revSpan);

      const actions = document.createElement("div");
      actions.className = "devices-form-actions";
      const submitBtn = document.createElement("button");
      submitBtn.type = "submit";
      submitBtn.className = "btn btn-primary btn-sm";
      submitBtn.dataset.testid = "space-recover-submit";
      const syncRecoverDisabled = (): void => {
        submitBtn.disabled =
          this.actionBusy ||
          this.onboardSpaceLocator.trim().length === 0 ||
          this.onboardRecoveryWords.trim().length === 0;
      };
      syncRecoverDisabled();
      submitBtn.textContent = this.actionBusy ? t("devices.spaceRecovering") : t("devices.spaceRecoverSubmit");
      actions.appendChild(submitBtn);

      locInput.addEventListener("input", () => {
        this.onboardSpaceLocator = locInput.value;
        syncRecoverDisabled();
      });
      wordsInput.addEventListener("input", () => {
        this.onboardRecoveryWords = wordsInput.value;
        syncRecoverDisabled();
      });

      form.append(locLabel, locInput, wordsLabel, wordsInput, nameLabel, nameInput, revLabel, actions);
      form.addEventListener("submit", (ev) => {
        ev.preventDefault();
        if (submitBtn.disabled) return;
        void this.executeSpaceRecover();
      });
    }

    box.appendChild(form);

    const cliDetails = document.createElement("details");
    cliDetails.className = "devices-revoked-group";
    const summary = document.createElement("summary");
    summary.textContent = t("devices.cliToggle");
    const pre = document.createElement("pre");
    pre.className = "devices-cli-code";
    pre.textContent =
      "mynote space create mynote-invite:v1:...\nmynote device claim\nmynote space recover --space mynote-space:v1:...";
    cliDetails.append(summary, pre);
    box.appendChild(cliDetails);
    return box;
  }

  private renderSpaceQuota(quota: SpaceQuotaDto): HTMLElement {
    const grid = document.createElement("div");
    grid.className = "devices-quota-grid";
    grid.dataset.testid = "devices-space-quota";

    const unlimited = t("devices.unlimited");
    const mkCell = (label: string, val: string): HTMLElement => {
      const cell = document.createElement("div");
      cell.className = "devices-quota-cell";
      const k = document.createElement("span");
      k.className = "devices-quota-label";
      k.textContent = label;
      const v = document.createElement("span");
      v.className = "devices-quota-value";
      v.textContent = val;
      cell.append(k, v);
      return cell;
    };

    const devText =
      quota.max_devices !== null
        ? `${quota.active_devices} / ${quota.max_devices}`
        : `${quota.active_devices} / ${unlimited}`;
    const opsUsed = formatClipBytes(quota.ops_bytes_used) || "0 B";
    const opsText =
      quota.ops_bytes_limit !== null
        ? `${opsUsed} / ${formatClipBytes(quota.ops_bytes_limit)}`
        : `${opsUsed} / ${unlimited}`;
    const clipUsed = formatClipBytes(quota.clip_bytes_used) || "0 B";
    const clipText =
      quota.clip_bytes_limit !== null
        ? `${clipUsed} / ${formatClipBytes(quota.clip_bytes_limit)}`
        : `${clipUsed} / ${unlimited}`;

    grid.append(
      mkCell(t("devices.quotaDevices"), devText),
      mkCell(t("devices.quotaOps"), opsText),
      mkCell(t("devices.quotaClip"), clipText),
    );
    return grid;
  }

  private renderAddPanel(panel: Extract<ModalSubPanel, { kind: "add" }>): HTMLElement {
    const section = document.createElement("section");
    section.className = "devices-subpanel";
    section.dataset.testid = "devices-add-panel";

    const h3 = document.createElement("h3");
    h3.className = "devices-subpanel-title";
    h3.textContent = t("devices.addPanelTitle");

    const form = document.createElement("form");
    form.className = "devices-form";

    const nameLabel = document.createElement("label");
    nameLabel.className = "devices-field-label";
    nameLabel.textContent = t("devices.nameLabel");

    const nameInput = document.createElement("input");
    nameInput.type = "text";
    nameInput.className = "input";
    nameInput.maxLength = 64;
    nameInput.placeholder = t("devices.namePlaceholder");
    nameInput.value = panel.name;
    nameInput.dataset.testid = "devices-add-name";

    const scopeLabel = document.createElement("div");
    scopeLabel.className = "devices-field-label";
    scopeLabel.textContent = t("devices.scopeLabel");

    const scopeGrid = document.createElement("div");
    scopeGrid.className = "devices-scope-grid";
    const scopes: readonly DeviceScopeValue[] = ["read+clip", "read-write", "read", "clip-write"];
    for (const sc of scopes) {
      const optLabel = document.createElement("label");
      optLabel.className = `devices-scope-option${panel.scope === sc ? " is-selected" : ""}`;
      optLabel.dataset.testid = `devices-scope-option-${sc}`;
      const radio = document.createElement("input");
      radio.type = "radio";
      radio.name = "mynote-device-scope";
      radio.value = sc;
      radio.checked = panel.scope === sc;
      radio.addEventListener("change", () => {
        if (radio.checked) {
          panel.scope = sc;
          for (const el of scopeGrid.querySelectorAll(".devices-scope-option")) {
            el.classList.remove("is-selected");
          }
          optLabel.classList.add("is-selected");
        }
      });
      const txt = document.createElement("span");
      txt.textContent = formatScopeLabel(sc);
      optLabel.append(radio, txt);
      scopeGrid.appendChild(optLabel);
    }

    const btnRow = document.createElement("div");
    btnRow.className = "devices-form-actions";

    const cancelBtn = document.createElement("button");
    cancelBtn.type = "button";
    cancelBtn.className = "btn btn-sm";
    cancelBtn.dataset.testid = "devices-add-cancel";
    cancelBtn.textContent = t("common.cancel");
    cancelBtn.addEventListener("click", () => {
      this.subPanel = { kind: "none" };
      this.inlineError = null;
      this.renderBody();
    });

    const submitBtn = document.createElement("button");
    submitBtn.type = "submit";
    submitBtn.className = "btn btn-primary btn-sm btn-has-icon";
    submitBtn.dataset.testid = "devices-add-submit";
    submitBtn.disabled = this.actionBusy || panel.name.trim().length === 0;
    const submitSpan = document.createElement("span");
    submitSpan.textContent = this.actionBusy ? t("devices.generatingQr") : t("devices.generateQr");
    submitBtn.append(createIcon("qr-code", "xs"), submitSpan);

    nameInput.addEventListener("input", () => {
      panel.name = nameInput.value;
      submitBtn.disabled = this.actionBusy || panel.name.trim().length === 0;
    });

    btnRow.append(cancelBtn, submitBtn);
    form.append(nameLabel, nameInput, scopeLabel, scopeGrid, btnRow);

    form.addEventListener("submit", (ev) => {
      ev.preventDefault();
      const trimmed = panel.name.trim();
      if (!trimmed || this.actionBusy) return;
      void this.executeAddOrRefresh({
        action: "add",
        device_name: trimmed,
        scope: panel.scope,
      });
    });

    section.append(h3, form);
    return section;
  }

  private renderQrPanel(panel: Extract<ModalSubPanel, { kind: "qr" }>): HTMLElement {
    const section = document.createElement("section");
    section.className = "devices-subpanel devices-qr-panel";
    section.dataset.testid = "devices-qr-panel";

    const head = document.createElement("div");
    head.className = "devices-qr-head";
    const h3 = document.createElement("h3");
    h3.className = "devices-subpanel-title";
    h3.textContent = panel.mode === "add" ? t("devices.addPanelTitle") : t("devices.refreshPanelTitle");

    const expBadge = document.createElement("span");
    expBadge.className = "devices-badge";
    expBadge.textContent = t("devices.expiresAt", { time: formatLocalDateTime(panel.expiresAtMs) });
    head.append(h3, expBadge);

    const note = document.createElement("p");
    note.className = "devices-callout-text";
    note.textContent = t("devices.qrInstruction");

    const qrLayout = document.createElement("div");
    qrLayout.className = "devices-qr-layout";

    const qrHost = document.createElement("div");
    qrHost.className = "devices-qr-svg-host";
    qrHost.dataset.testid = "devices-qr-svg-host";
    const safeSvg = sanitizeQrSvgElement(panel.qrSvg);
    if (safeSvg) {
      qrHost.appendChild(safeSvg);
    }

    const codeSide = document.createElement("div");
    codeSide.className = "devices-qr-code-side";

    const metaRow = document.createElement("div");
    metaRow.className = "devices-qr-meta";
    const idChip = document.createElement("code");
    idChip.textContent = panel.deviceId;
    const scopeChip = document.createElement("span");
    scopeChip.className = "devices-badge";
    scopeChip.textContent = formatScopeLabel(panel.scope);
    metaRow.append(idChip, scopeChip);

    const codePre = document.createElement("pre");
    codePre.className = "devices-pairing-code";
    codePre.dataset.testid = "devices-pairing-code";
    codePre.textContent = panel.pairingCode;

    const actions = document.createElement("div");
    actions.className = "devices-form-actions";

    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "btn btn-primary btn-sm btn-has-icon";
    copyBtn.dataset.testid = "devices-copy-code-btn";
    const copySpan = document.createElement("span");
    copySpan.textContent = t("devices.copyCode");
    copyBtn.append(createIcon("copy", "xs"), copySpan);
    copyBtn.addEventListener("click", () => {
      if (navigator.clipboard?.writeText) {
        void navigator.clipboard.writeText(panel.pairingCode).then(
          () => this.opts.showToast(t("devices.copiedCode")),
          () => this.opts.showToast(t("block.toastClipboardUnavailable"), true),
        );
      } else {
        this.opts.showToast(t("block.toastClipboardUnavailable"), true);
      }
    });

    const doneBtn = document.createElement("button");
    doneBtn.type = "button";
    doneBtn.className = "btn btn-sm";
    doneBtn.dataset.testid = "devices-qr-done-btn";
    doneBtn.textContent = t("devices.done");
    doneBtn.addEventListener("click", () => {
      this.subPanel = { kind: "none" };
      void this.refresh();
    });

    actions.append(copyBtn, doneBtn);
    codeSide.append(metaRow, codePre, actions);
    qrLayout.append(qrHost, codeSide);

    section.append(head, note, qrLayout);
    return section;
  }

  private renderRevokePanel(panel: Extract<ModalSubPanel, { kind: "revoke" }>): HTMLElement {
    const section = document.createElement("section");
    section.className = "devices-subpanel devices-revoke-panel";
    section.dataset.testid = "devices-revoke-panel";

    const h3 = document.createElement("h3");
    h3.className = "devices-subpanel-title";
    h3.textContent = t("devices.revokeTitle", { name: panel.device.device_name || panel.device.device_id });

    const reasonLabel = document.createElement("div");
    reasonLabel.className = "devices-field-label";
    reasonLabel.textContent = t("devices.revokeReasonLabel");

    const reasonStack = document.createElement("div");
    reasonStack.className = "devices-reason-stack";

    const mkReasonOption = (
      val: DeviceRevokeReason,
      title: string,
      hintText: string,
      testId: string,
    ): HTMLElement => {
      const lbl = document.createElement("label");
      lbl.className = `devices-reason-option${panel.reason === val ? " is-selected" : ""}`;
      lbl.dataset.testid = testId;
      const radio = document.createElement("input");
      radio.type = "radio";
      radio.name = "mynote-revoke-reason";
      radio.value = val;
      radio.checked = panel.reason === val;
      radio.addEventListener("change", () => {
        if (radio.checked) {
          panel.reason = val;
          panel.prepared = null;
          this.inlineError = null;
          this.renderBody();
        }
      });
      const textWrap = document.createElement("div");
      textWrap.className = "devices-reason-text";
      const tSpan = document.createElement("strong");
      tSpan.textContent = title;
      const hSpan = document.createElement("span");
      hSpan.textContent = hintText;
      textWrap.append(tSpan, hSpan);
      lbl.append(radio, textWrap);
      return lbl;
    };

    reasonStack.append(
      mkReasonOption("retire", t("devices.reasonRetire"), t("devices.reasonRetireHint"), "revoke-reason-retire"),
      mkReasonOption("lost_or_stolen", t("devices.reasonLost"), t("devices.reasonLostHint"), "revoke-reason-lost"),
    );

    section.append(h3, reasonLabel, reasonStack);

    if (panel.device.is_current) {
      const selfLabel = document.createElement("label");
      selfLabel.className = "devices-self-confirm";
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = panel.confirmSelf;
      cb.dataset.testid = "revoke-confirm-self";
      cb.addEventListener("change", () => {
        panel.confirmSelf = cb.checked;
        panel.prepared = null;
        this.inlineError = null;
        this.renderBody();
      });
      const txt = document.createElement("span");
      txt.textContent = t("devices.confirmSelfLabel");
      selfLabel.append(cb, txt);
      section.appendChild(selfLabel);
    }

    if (panel.prepared) {
      const summaryBox = document.createElement("div");
      summaryBox.className = "devices-confirm-summary";
      summaryBox.dataset.testid = "devices-revoke-summary";
      const sTitle = document.createElement("div");
      sTitle.className = "devices-confirm-summary-label";
      sTitle.textContent = t("devices.confirmSummaryLabel");
      const sDesc = document.createElement("div");
      sDesc.className = "devices-confirm-summary-desc";
      sDesc.textContent =
        typeof panel.prepared.summary.description === "string"
          ? panel.prepared.summary.description
          : `${panel.device.device_id} (${panel.reason})`;
      summaryBox.append(sTitle, sDesc);
      section.appendChild(summaryBox);
    }

    const actions = document.createElement("div");
    actions.className = "devices-form-actions";

    const cancelBtn = document.createElement("button");
    cancelBtn.type = "button";
    cancelBtn.className = "btn btn-sm";
    cancelBtn.dataset.testid = "devices-revoke-cancel-btn";
    cancelBtn.textContent = t("common.cancel");
    cancelBtn.addEventListener("click", () => {
      this.subPanel = { kind: "none" };
      this.inlineError = null;
      this.renderBody();
    });
    actions.appendChild(cancelBtn);

    if (!panel.prepared) {
      const prepBtn = document.createElement("button");
      prepBtn.type = "button";
      prepBtn.className = "btn btn-danger btn-sm";
      prepBtn.dataset.testid = "devices-revoke-prepare-btn";
      prepBtn.disabled = this.actionBusy || (panel.device.is_current && !panel.confirmSelf);
      prepBtn.textContent = t("devices.reviewRevoke");
      prepBtn.addEventListener("click", () => void this.prepareRevoke(panel));
      actions.appendChild(prepBtn);
    } else {
      const commitBtn = document.createElement("button");
      commitBtn.type = "button";
      commitBtn.className = "btn btn-danger btn-sm";
      commitBtn.dataset.testid = "devices-revoke-commit-btn";
      commitBtn.disabled = this.actionBusy;
      commitBtn.textContent = t("devices.confirmRevoke");
      commitBtn.addEventListener("click", () => void this.commitRevoke(panel));
      actions.appendChild(commitBtn);
    }

    section.appendChild(actions);
    return section;
  }

  private renderDevicesList(devices: readonly DeviceInfoDto[]): HTMLElement {
    const wrap = document.createElement("div");
    wrap.className = "devices-list-wrap";
    wrap.dataset.testid = "devices-list";

    const activeOrPending = devices.filter((d) => d.status !== "revoked");
    const revoked = devices.filter((d) => d.status === "revoked");

    const list = document.createElement("div");
    list.className = "devices-list";
    for (const dev of activeOrPending) {
      list.appendChild(this.renderDeviceRow(dev));
    }
    wrap.appendChild(list);

    if (revoked.length > 0) {
      const details = document.createElement("details");
      details.className = "devices-revoked-group";
      const summary = document.createElement("summary");
      summary.textContent = t("devices.revokedSection", { count: revoked.length });
      const revList = document.createElement("div");
      revList.className = "devices-list";
      for (const dev of revoked) {
        revList.appendChild(this.renderDeviceRow(dev));
      }
      details.append(summary, revList);
      wrap.appendChild(details);
    }

    return wrap;
  }

  private renderDeviceRow(dev: DeviceInfoDto): HTMLElement {
    const row = document.createElement("div");
    row.className = `device-row${dev.is_current ? " is-current" : ""}${dev.status === "revoked" ? " is-revoked" : ""}`;
    row.dataset.testid = `device-row-${dev.device_id}`;

    const main = document.createElement("div");
    main.className = "device-row-main";

    const topLine = document.createElement("div");
    topLine.className = "device-row-top";

    const dot = document.createElement("span");
    dot.className = `device-online-dot${dev.online ? " is-online" : ""}`;
    dot.dataset.testid = `device-online-${dev.device_id}`;
    dot.dataset.online = String(dev.online);
    dot.title = dev.online ? t("devices.online") : t("devices.offline");

    topLine.appendChild(dot);

    if (this.renamingDeviceId === dev.device_id) {
      const renameForm = document.createElement("form");
      renameForm.className = "device-rename-form";
      const inp = document.createElement("input");
      inp.type = "text";
      inp.className = "input device-rename-input";
      inp.maxLength = 64;
      inp.value = this.renameDraft;
      inp.dataset.testid = `device-rename-input-${dev.device_id}`;
      inp.addEventListener("input", () => {
        this.renameDraft = inp.value;
      });
      const saveBtn = document.createElement("button");
      saveBtn.type = "submit";
      saveBtn.className = "btn btn-primary btn-sm";
      saveBtn.dataset.testid = `device-rename-save-${dev.device_id}`;
      saveBtn.textContent = t("devices.save");
      const cancelBtn = document.createElement("button");
      cancelBtn.type = "button";
      cancelBtn.className = "btn btn-sm";
      cancelBtn.textContent = t("common.cancel");
      cancelBtn.addEventListener("click", () => {
        this.renamingDeviceId = null;
        this.renameDraft = "";
        this.renderBody();
      });
      renameForm.append(inp, saveBtn, cancelBtn);
      renameForm.addEventListener("submit", (ev) => {
        ev.preventDefault();
        void this.executeRename(dev.device_id, this.renameDraft);
      });
      topLine.appendChild(renameForm);
    } else {
      const nameSpan = document.createElement("span");
      nameSpan.className = "device-row-name";
      nameSpan.textContent = dev.device_name || dev.device_id;
      topLine.appendChild(nameSpan);

      if (dev.is_current) {
        const curBadge = document.createElement("span");
        curBadge.className = "devices-badge devices-badge-current";
        curBadge.dataset.testid = `device-current-badge-${dev.device_id}`;
        curBadge.textContent = t("devices.thisDevice");
        topLine.appendChild(curBadge);
      }

      const scopeBadge = document.createElement("span");
      scopeBadge.className = "devices-badge";
      scopeBadge.textContent = dev.scope;
      topLine.appendChild(scopeBadge);

      if (dev.status === "pending_claim") {
        const pendBadge = document.createElement("span");
        pendBadge.className = "devices-badge devices-badge-warn";
        pendBadge.textContent = t("devices.statusPending");
        topLine.appendChild(pendBadge);
      } else if (dev.status === "revoked") {
        const revBadge = document.createElement("span");
        revBadge.className = "devices-badge devices-badge-danger";
        revBadge.textContent = t("devices.statusRevoked");
        topLine.appendChild(revBadge);
      }
    }

    const subLine = document.createElement("div");
    subLine.className = "device-row-sub";
    const idCode = document.createElement("code");
    idCode.textContent = dev.device_id;
    const onlineTxt = document.createElement("span");
    onlineTxt.textContent = dev.online ? t("devices.online") : t("devices.offline");
    subLine.append(idCode, document.createTextNode(" · "), onlineTxt);

    if (dev.status === "pending_claim" && dev.pending_ticket_expires_at_ms) {
      subLine.append(
        document.createTextNode(
          ` · ${t("devices.expiresAt", { time: formatLocalDateTime(dev.pending_ticket_expires_at_ms) })}`,
        ),
      );
    } else if (dev.last_seen_at_ms) {
      subLine.append(document.createTextNode(` · ${formatHistoryTimestamp(dev.last_seen_at_ms)}`));
    }

    main.append(topLine, subLine);
    row.appendChild(main);

    if (dev.status !== "revoked" && this.renamingDeviceId !== dev.device_id) {
      const actions = document.createElement("div");
      actions.className = "device-row-actions";

      const renameBtn = document.createElement("button");
      renameBtn.type = "button";
      renameBtn.className = "btn btn-ghost btn-sm";
      renameBtn.dataset.testid = `device-rename-${dev.device_id}`;
      renameBtn.textContent = t("devices.rename");
      renameBtn.addEventListener("click", () => {
        this.renamingDeviceId = dev.device_id;
        this.renameDraft = dev.device_name;
        this.inlineError = null;
        this.renderBody();
        const inp = this.bodyEl.querySelector<HTMLInputElement>(
          `[data-testid="device-rename-input-${dev.device_id}"]`,
        );
        inp?.focus();
      });
      actions.appendChild(renameBtn);

      if (dev.status === "pending_claim") {
        const cancelTicketBtn = document.createElement("button");
        cancelTicketBtn.type = "button";
        cancelTicketBtn.className = "btn btn-danger btn-sm";
        cancelTicketBtn.dataset.testid = `device-cancel-${dev.device_id}`;
        cancelTicketBtn.disabled = this.actionBusy;
        cancelTicketBtn.textContent = t("devices.cancelTicket");
        cancelTicketBtn.addEventListener("click", () => void this.executeCancelTicket(dev.device_id));
        actions.appendChild(cancelTicketBtn);
      } else {
        if (!dev.is_current) {
          const refreshBtn = document.createElement("button");
          refreshBtn.type = "button";
          refreshBtn.className = "btn btn-ghost btn-sm";
          refreshBtn.dataset.testid = `device-refresh-${dev.device_id}`;
          refreshBtn.disabled = this.actionBusy;
          refreshBtn.textContent = t("devices.refreshKeys");
          refreshBtn.addEventListener("click", () =>
            void this.executeAddOrRefresh({
              action: "refresh",
              device_id: dev.device_id,
              scope: dev.scope,
            }),
          );
          actions.appendChild(refreshBtn);
        }

        const revokeBtn = document.createElement("button");
        revokeBtn.type = "button";
        revokeBtn.className = "btn btn-ghost btn-sm device-revoke-btn";
        revokeBtn.dataset.testid = `device-revoke-${dev.device_id}`;
        revokeBtn.disabled = this.actionBusy;
        revokeBtn.textContent = t("devices.revoke");
        revokeBtn.addEventListener("click", () => {
          this.inlineError = null;
          this.subPanel = {
            kind: "revoke",
            device: dev,
            reason: "retire",
            confirmSelf: false,
            prepared: null,
          };
          this.renderBody();
        });
        actions.appendChild(revokeBtn);
      }

      row.appendChild(actions);
    }

    return row;
  }

  private async executeAddOrRefresh(
    input:
      | { readonly action: "add"; readonly device_name: string; readonly scope: DeviceScopeValue }
      | { readonly action: "refresh"; readonly device_id: string; readonly scope: string },
  ): Promise<void> {
    if (!this.opts.api.prepareDeviceAction || !this.opts.api.commitDeviceAction) return;
    this.actionBusy = true;
    this.inlineError = null;
    this.renderBody();
    try {
      const prep = await this.opts.api.prepareDeviceAction(input);
      const committed = await this.opts.api.commitDeviceAction({ confirm_nonce: prep.confirm_nonce });
      if (committed.action === "add" || committed.action === "refresh") {
        this.subPanel = {
          kind: "qr",
          mode: committed.action,
          deviceId: committed.device_id,
          scope: committed.scope,
          expiresAtMs: committed.expires_at_ms,
          pairingCode: committed.pairing_code,
          qrSvg: committed.qr_svg,
        };
      }
      await this.refresh();
    } catch (e) {
      this.inlineError = e instanceof Error ? e.message : String(e);
      this.renderBody();
    } finally {
      this.actionBusy = false;
      this.renderBody();
    }
  }

  private async executeRename(deviceId: string, rawName: string): Promise<void> {
    if (!this.opts.api.prepareDeviceAction || !this.opts.api.commitDeviceAction) return;
    const trimmed = rawName.trim();
    if (!trimmed) return;
    this.actionBusy = true;
    this.inlineError = null;
    try {
      const prep = await this.opts.api.prepareDeviceAction({
        action: "rename",
        device_id: deviceId,
        device_name: trimmed,
      });
      const res = await this.opts.api.commitDeviceAction({ confirm_nonce: prep.confirm_nonce });
      this.renamingDeviceId = null;
      this.renameDraft = "";
      if (res.action === "rename") {
        this.opts.onDevicesUpdated?.([{ device_id: res.device_id, device_name: res.device_name }]);
        this.opts.showToast(t("devices.toastRenamed", { name: res.device_name }));
      }
      await this.refresh();
    } catch (e) {
      this.inlineError = e instanceof Error ? e.message : String(e);
      this.renderBody();
    } finally {
      this.actionBusy = false;
      this.renderBody();
    }
  }

  private async executeCancelTicket(deviceId: string): Promise<void> {
    if (!this.opts.api.prepareDeviceAction || !this.opts.api.commitDeviceAction) return;
    this.actionBusy = true;
    this.inlineError = null;
    this.renderBody();
    try {
      const prep = await this.opts.api.prepareDeviceAction({
        action: "cancel_ticket",
        device_id: deviceId,
      });
      await this.opts.api.commitDeviceAction({ confirm_nonce: prep.confirm_nonce });
      this.opts.showToast(t("devices.toastCancelledTicket"));
      await this.refresh();
    } catch (e) {
      this.inlineError = e instanceof Error ? e.message : String(e);
      this.renderBody();
    } finally {
      this.actionBusy = false;
      this.renderBody();
    }
  }

  private async prepareRevoke(panel: Extract<ModalSubPanel, { kind: "revoke" }>): Promise<void> {
    if (!this.opts.api.prepareDeviceAction) return;
    this.actionBusy = true;
    this.inlineError = null;
    this.renderBody();
    try {
      const prep = await this.opts.api.prepareDeviceAction({
        action: "revoke",
        device_id: panel.device.device_id,
        scope: panel.device.scope,
        reason: panel.reason,
        confirm_self: panel.confirmSelf,
      });
      panel.prepared = prep;
    } catch (e) {
      this.inlineError = e instanceof Error ? e.message : String(e);
    } finally {
      this.actionBusy = false;
      this.renderBody();
    }
  }

  private async commitRevoke(panel: Extract<ModalSubPanel, { kind: "revoke" }>): Promise<void> {
    if (!this.opts.api.commitDeviceAction || !panel.prepared) return;
    this.actionBusy = true;
    this.inlineError = null;
    this.renderBody();
    try {
      const res = await this.opts.api.commitDeviceAction({
        confirm_nonce: panel.prepared.confirm_nonce,
      });
      this.subPanel = { kind: "none" };
      if (res.action === "revoke" || res.action === "cancel_ticket") {
        this.activeFollowup = res.recommended_followup;
        this.opts.showToast(t("devices.toastRevoked", { id: res.device_id }));
      }
      await this.refresh();
    } catch (e) {
      panel.prepared = null;
      this.inlineError = e instanceof Error ? e.message : String(e);
      this.renderBody();
    } finally {
      this.actionBusy = false;
      this.renderBody();
    }
  }

  private async executeSpaceCreate(): Promise<void> {
    if (!this.opts.api.prepareDeviceAction || !this.opts.api.createSpace) return;
    const inviteCode = this.onboardInviteCode.trim();
    const deviceName = this.onboardDeviceName.trim() || undefined;
    if (!inviteCode) return;
    this.actionBusy = true;
    this.inlineError = null;
    this.renderBody();
    try {
      const prep = await this.opts.api.prepareDeviceAction({
        action: "space_create",
        device_name: deviceName,
      });
      const res = await this.opts.api.createSpace({
        confirm_nonce: prep.confirm_nonce,
        invite_code: inviteCode,
        device_name: deviceName,
      });
      this.clearSensitiveOnboardingInputs();
      this.createdSpaceLocator = res.space_locator;
      this.createdRecoveryWords =
        typeof res.recovery_words === "string" && res.recovery_words.trim().length > 0
          ? res.recovery_words.trim()
          : null;
      this.opts.showToast(t("devices.toastSpaceCreated", { id: res.space_id }));
      await this.opts.onSpaceJoined?.(res.sync_url);
      await this.refresh();
    } catch (e) {
      this.inlineError = e instanceof Error ? e.message : String(e);
      this.renderBody();
    } finally {
      this.actionBusy = false;
      this.renderBody();
    }
  }

  private async executeSpaceClaim(): Promise<void> {
    if (!this.opts.api.prepareDeviceAction || !this.opts.api.claimSpace) return;
    const pairingCode = this.onboardPairingCode.trim();
    if (!pairingCode) return;
    this.actionBusy = true;
    this.inlineError = null;
    this.renderBody();
    try {
      const prep = await this.opts.api.prepareDeviceAction({ action: "space_claim" });
      const res = await this.opts.api.claimSpace({
        confirm_nonce: prep.confirm_nonce,
        pairing_code: pairingCode,
      });
      this.clearSensitiveOnboardingInputs();
      this.opts.showToast(t("devices.toastSpaceJoined", { id: res.space_id }));
      await this.opts.onSpaceJoined?.(res.sync_url);
      await this.refresh();
    } catch (e) {
      this.inlineError = e instanceof Error ? e.message : String(e);
      this.renderBody();
    } finally {
      this.actionBusy = false;
      this.renderBody();
    }
  }

  private async executeSpaceRecover(): Promise<void> {
    if (!this.opts.api.prepareDeviceAction || !this.opts.api.recoverSpace) return;
    const spaceLocator = this.onboardSpaceLocator.trim();
    const recoveryWords = this.onboardRecoveryWords.trim();
    const deviceName = this.onboardDeviceName.trim() || undefined;
    const revokeExisting = this.onboardRevokeExisting;
    if (!spaceLocator || !recoveryWords) return;
    this.actionBusy = true;
    this.inlineError = null;
    this.renderBody();
    try {
      const prep = await this.opts.api.prepareDeviceAction({
        action: "space_recover",
        device_name: deviceName,
        confirm_self: revokeExisting,
      });
      const res = await this.opts.api.recoverSpace({
        confirm_nonce: prep.confirm_nonce,
        space_locator: spaceLocator,
        recovery_words: recoveryWords,
        device_name: deviceName,
        revoke_existing: revokeExisting,
      });
      this.clearSensitiveOnboardingInputs();
      this.createdSpaceLocator = res.space_locator;
      this.opts.showToast(t("devices.toastSpaceRecovered", { id: res.space_id }));
      await this.opts.onSpaceJoined?.(res.sync_url);
      await this.refresh();
    } catch (e) {
      this.onboardRecoveryWords = "";
      this.inlineError = e instanceof Error ? e.message : String(e);
      this.renderBody();
    } finally {
      this.actionBusy = false;
      this.renderBody();
    }
  }
}
