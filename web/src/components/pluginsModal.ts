import { LocalApiError, type LocalApiClient } from "../api";
import { formatClipBytes } from "../clipUtils";
import { getLocale, t } from "../i18n";
import { createIcon } from "../icons";
import {
  getOfficialPluginMeta,
  pickLocalized,
  resolvePluginActionTitle,
  resolvePluginDescription,
  resolvePluginDisplayName,
  resolvePluginOptionCopy,
  type PluginScenarioSpec,
} from "../plugins/catalog";
import { mountPluginStoryboard, type MountedStoryboard } from "../plugins/storyboard";
import type {
  BlockDto,
  PluginDiagnostic,
  PluginDiscoveryReport,
  PluginOptionDef,
  PluginOptionsViewDto,
  PluginSlot,
  PluginSummaryDto,
  ReactorPluginStatsDto,
} from "../types";

export interface PluginsModalOptions {
  readonly api: LocalApiClient;
  readonly getActiveBlock: () => BlockDto | null;
  readonly isBlockEditable: (blockId: string) => boolean;
  readonly matchesPluginLangs: (declared: readonly string[] | undefined, blockLang: string) => boolean;
  readonly onExecuteAction: (plugin: PluginSummaryDto, slot: PluginSlot, actionId: string) => Promise<void>;
  readonly onTryScenario?: (plugin: PluginSummaryDto, scenario: PluginScenarioSpec) => Promise<void>;
  readonly onPluginsChanged: () => Promise<void>;
  readonly showToast: (msg: string, isError?: boolean) => void;
}

type ModalTab = "installed" | "guide";

function isPointInsideRect(ev: PointerEvent, rect: DOMRect): boolean {
  if (rect.width === 0 && rect.height === 0) return true;
  return (
    ev.clientX >= rect.left &&
    ev.clientX <= rect.right &&
    ev.clientY >= rect.top &&
    ev.clientY <= rect.bottom
  );
}

const GUIDE_CLI_SNIPPET = [
  "# 查看已安装插件与单个插件完整说明",
  "mynote ext ls",
  "mynote ext info json-inspect",
  "",
  "# 从本地文件夹校验并安装插件（--force 覆盖更新）",
  "mynote ext install ./my-plugin --force",
  "",
  "# 配置持久化参数或系统凭据库密钥（永不回显明文）",
  "mynote ext config clip-inbox --set target_buffer=inbox",
  "printf '%s' \"$API_TOKEN\" | mynote ext config query-runner --set-secret auth_header",
  "",
  "# 卸载插件（加 --purge-config 同时清除配置与系统凭据）",
  "mynote ext uninstall my-plugin --purge-config",
].join("\n");

const GUIDE_EXEC_SNIPPET = [
  "# ~/.config/mynote/plugins/word-count/plugin.toml",
  'schema_version = 1',
  'id = "word-count"',
  'name = "Word Counter"',
  'version = "0.1.0"',
  'description = "Count lines, words, and UTF-8 bytes in any block."',
  'slots = ["inspector"]',
  'runtime = "exec"',
  'scopes = []',
  "",
  "[entry]",
  'launcher = "python"',
  'script = "main.py"',
  "",
  "[[contributes.inspectors]]",
  'id = "stats"',
  'title = "Inspect Word & Byte Count"',
  "languages = []",
  "",
  "# ~/.config/mynote/plugins/word-count/main.py",
  "import json, sys",
  "req = json.loads(sys.stdin.read())",
  'text = req.get("content", "")',
  "items = [",
  '    {"key": "lines", "value": str(len(text.splitlines()) or (1 if text else 0))},',
  '    {"key": "words", "value": str(len(text.split()))},',
  '    {"key": "utf8_bytes", "value": str(len(text.encode("utf-8")))},',
  "]",
  'sys.stdout.write(json.dumps({"kind": "view", "title": "Block Stats", "view": {"kind": "kv", "items": items}}) + "\\n")',
].join("\n");

const GUIDE_WASM_SNIPPET = [
  "# ~/.config/mynote/plugins/my-wasm/plugin.toml",
  'schema_version = 1',
  'id = "my-wasm"',
  'name = "Vault Safe Transform"',
  'version = "0.1.0"',
  'slots = ["transform"]',
  'runtime = "wasm"',
  'module_rel_path = "plugin.wasm"',
  "tier2_capable = true",
  "fuel_limit = 50_000_000",
  "memory_limit_bytes = 4_194_304",
  "",
  "// Core WASM 3-Export ABI (wasm32-unknown-unknown, 0 imports):",
  '//   memory, mynote_abi_version() -> 1, mynote_alloc(len: i32) -> i32,',
  '//   mynote_invoke(ptr: i32, len: i32) -> i64 ((out_ptr << 32) | out_len)',
].join("\n");

export class PluginsModalController {
  public readonly dialogEl: HTMLDialogElement;

  private headerTitleEl!: HTMLHeadingElement;
  private countChipEl!: HTMLSpanElement;
  private tabInstalledBtnEl!: HTMLButtonElement;
  private tabGuideBtnEl!: HTMLButtonElement;
  private refreshBtnEl!: HTMLButtonElement;
  private refreshLabelEl!: HTMLSpanElement;
  private closeBtnEl!: HTMLButtonElement;
  private dirBarEl!: HTMLElement;
  private bodyEl!: HTMLElement;

  private activeTab: ModalTab = "installed";
  private report: PluginDiscoveryReport = { plugins_dir: null, plugins: [], errors: [] };
  private selectedPluginId: string | null = null;
  private optionsViewByPlugin = new Map<string, PluginOptionsViewDto>();
  private loadingOptionsFor: string | null = null;
  private savingOptions = false;
  private uninstallConfirmFor: string | null = null;
  private uninstallPurgeConfig = false;
  private uninstallBusy = false;
  private inlineError: string | null = null;

  private draftValues = new Map<string, string | number | boolean>();
  private draftSecrets = new Map<string, string>();
  private activeStoryboard: MountedStoryboard | null = null;
  private pointerDownOutside = false;
  private loadSeq = 0;

  constructor(private readonly opts: PluginsModalOptions) {
    this.dialogEl = document.createElement("dialog");
    this.dialogEl.className = "modal plugins-modal";
    this.dialogEl.dataset.testid = "plugins-modal";
    this.dialogEl.setAttribute("aria-labelledby", "plugins-modal-title");

    this.buildChrome();
    this.bindDialogEvents();
  }

  private buildChrome(): void {
    const header = document.createElement("div");
    header.className = "plugins-modal-header";

    const titleRow = document.createElement("div");
    titleRow.className = "plugins-modal-title-wrap";

    this.headerTitleEl = document.createElement("h2");
    this.headerTitleEl.id = "plugins-modal-title";
    this.headerTitleEl.className = "plugins-modal-title";
    this.headerTitleEl.textContent = t("plugins.title");

    this.countChipEl = document.createElement("span");
    this.countChipEl.className = "plugins-count-chip";
    this.countChipEl.dataset.testid = "plugins-count-chip";

    const tabBar = document.createElement("div");
    tabBar.className = "plugins-tabs";
    tabBar.setAttribute("role", "tablist");

    this.tabInstalledBtnEl = document.createElement("button");
    this.tabInstalledBtnEl.type = "button";
    this.tabInstalledBtnEl.className = "plugins-tab is-active";
    this.tabInstalledBtnEl.dataset.testid = "plugins-tab-installed";
    this.tabInstalledBtnEl.setAttribute("role", "tab");
    this.tabInstalledBtnEl.setAttribute("aria-selected", "true");
    this.tabInstalledBtnEl.textContent = t("plugins.tabInstalled");
    this.tabInstalledBtnEl.addEventListener("click", () => this.switchTab("installed"));

    this.tabGuideBtnEl = document.createElement("button");
    this.tabGuideBtnEl.type = "button";
    this.tabGuideBtnEl.className = "plugins-tab";
    this.tabGuideBtnEl.dataset.testid = "plugins-tab-guide";
    this.tabGuideBtnEl.setAttribute("role", "tab");
    this.tabGuideBtnEl.setAttribute("aria-selected", "false");
    this.tabGuideBtnEl.textContent = t("plugins.tabGuide");
    this.tabGuideBtnEl.addEventListener("click", () => this.switchTab("guide"));

    tabBar.append(this.tabInstalledBtnEl, this.tabGuideBtnEl);
    titleRow.append(this.headerTitleEl, this.countChipEl, tabBar);

    const actions = document.createElement("div");
    actions.className = "plugins-modal-header-actions";

    this.refreshBtnEl = document.createElement("button");
    this.refreshBtnEl.type = "button";
    this.refreshBtnEl.className = "btn btn-sm btn-has-icon";
    this.refreshBtnEl.dataset.testid = "plugins-refresh-btn";
    this.refreshLabelEl = document.createElement("span");
    this.refreshLabelEl.textContent = t("plugins.refresh");
    this.refreshBtnEl.append(createIcon("refresh-cw", "xs"), this.refreshLabelEl);
    this.refreshBtnEl.addEventListener("click", () => void this.refresh());

    this.closeBtnEl = document.createElement("button");
    this.closeBtnEl.type = "button";
    this.closeBtnEl.className = "btn btn-ghost btn-icon btn-icon-only";
    this.closeBtnEl.dataset.testid = "plugins-modal-close";
    this.closeBtnEl.setAttribute("autofocus", "");
    this.closeBtnEl.setAttribute("aria-label", t("topbar.close"));
    this.closeBtnEl.title = t("topbar.close");
    const sr = document.createElement("span");
    sr.className = "sr-only";
    sr.textContent = t("topbar.close");
    this.closeBtnEl.append(createIcon("x", "xs"), sr);
    this.closeBtnEl.addEventListener("click", () => this.close());

    actions.append(this.refreshBtnEl, this.closeBtnEl);
    header.append(titleRow, actions);

    this.dirBarEl = document.createElement("div");
    this.dirBarEl.className = "plugins-dir-bar";

    this.bodyEl = document.createElement("div");
    this.bodyEl.className = "plugins-modal-body";

    this.dialogEl.append(header, this.dirBarEl, this.bodyEl);
  }

  private bindDialogEvents(): void {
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
      this.scrubSensitiveDrafts();
    });
  }

  private destroyActiveStoryboard(): void {
    if (this.activeStoryboard) {
      this.activeStoryboard.destroy();
      this.activeStoryboard = null;
    }
  }

  scrubSensitiveDrafts(): void {
    this.destroyActiveStoryboard();
    const hadSecretDrafts = this.draftSecrets.size > 0;
    this.draftSecrets.clear();
    this.uninstallConfirmFor = null;
    this.uninstallPurgeConfig = false;
    this.inlineError = null;
    this.pointerDownOutside = false;
    for (const input of this.bodyEl.querySelectorAll<HTMLInputElement>('input[type="password"]')) {
      input.value = "";
    }
    if (hadSecretDrafts && this.isOpen()) {
      this.renderBody();
    }
  }

  isOpen(): boolean {
    return this.dialogEl.open || this.dialogEl.hasAttribute("open");
  }

  async open(initialPluginId?: string, initialTab: ModalTab = "installed"): Promise<void> {
    this.dialogEl.returnValue = "";
    this.inlineError = null;
    this.activeTab = initialTab;
    if (initialPluginId) {
      this.selectedPluginId = initialPluginId;
    }
    this.syncChromeLocale();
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
    this.scrubSensitiveDrafts();
    if (typeof this.dialogEl.close === "function" && this.dialogEl.open) {
      this.dialogEl.close();
    } else {
      this.dialogEl.removeAttribute("open");
    }
  }

  destroy(): void {
    this.close();
    this.dialogEl.remove();
  }

  syncLocale(): void {
    this.syncChromeLocale();
    if (this.isOpen()) {
      this.renderDirBar();
      this.renderBody();
    }
  }

  private syncChromeLocale(): void {
    this.headerTitleEl.textContent = t("plugins.title");
    this.countChipEl.textContent = t("plugins.countChip", { count: this.report.plugins.length });
    this.tabInstalledBtnEl.textContent = t("plugins.tabInstalled");
    this.tabGuideBtnEl.textContent = t("plugins.tabGuide");
    this.tabInstalledBtnEl.classList.toggle("is-active", this.activeTab === "installed");
    this.tabInstalledBtnEl.setAttribute("aria-selected", String(this.activeTab === "installed"));
    this.tabGuideBtnEl.classList.toggle("is-active", this.activeTab === "guide");
    this.tabGuideBtnEl.setAttribute("aria-selected", String(this.activeTab === "guide"));
    this.refreshLabelEl.textContent = t("plugins.refresh");
    this.closeBtnEl.setAttribute("aria-label", t("topbar.close"));
    this.closeBtnEl.title = t("topbar.close");
    const sr = this.closeBtnEl.querySelector<HTMLElement>(".sr-only");
    if (sr) sr.textContent = t("topbar.close");
  }

  private switchTab(tab: ModalTab): void {
    if (this.activeTab === tab) return;
    this.activeTab = tab;
    this.inlineError = null;
    this.syncChromeLocale();
    this.renderBody();
  }

  async refresh(): Promise<void> {
    if (!this.opts.api.listPlugins) return;
    const seq = ++this.loadSeq;
    try {
      const report = await this.opts.api.listPlugins();
      if (seq !== this.loadSeq) return;
      this.report = report;
      this.optionsViewByPlugin.clear();
      if (
        !this.selectedPluginId ||
        !report.plugins.some((p) => p.id === this.selectedPluginId)
      ) {
        this.selectedPluginId = report.plugins[0]?.id ?? null;
        this.resetDraftsForPlugin(report.plugins[0] ?? null, null);
      }
      this.syncChromeLocale();
      this.renderDirBar();
      this.renderBody();
      if (this.selectedPluginId) {
        await this.loadOptionsForPlugin(this.selectedPluginId);
      }
    } catch (err) {
      if (seq !== this.loadSeq) return;
      this.inlineError = err instanceof Error ? err.message : String(err);
      this.renderBody();
    }
  }

  private selectPlugin(plugin: PluginSummaryDto): void {
    if (this.selectedPluginId === plugin.id) return;
    this.selectedPluginId = plugin.id;
    this.uninstallConfirmFor = null;
    this.uninstallPurgeConfig = false;
    this.inlineError = null;
    const cached = this.optionsViewByPlugin.get(plugin.id) ?? null;
    this.resetDraftsForPlugin(plugin, cached);
    this.renderBody();
    if (!cached) {
      void this.loadOptionsForPlugin(plugin.id);
    }
  }

  private resetDraftsForPlugin(plugin: PluginSummaryDto | null, view: PluginOptionsViewDto | null): void {
    this.draftValues.clear();
    this.draftSecrets.clear();
    if (!plugin) return;
    for (const opt of plugin.options) {
      if (opt.kind === "secret") continue;
      const eff = view?.effective_values?.[opt.key] ?? opt.default;
      if (opt.kind === "boolean") {
        this.draftValues.set(opt.key, Boolean(eff));
      } else if (opt.kind === "number") {
        this.draftValues.set(opt.key, typeof eff === "number" ? eff : Number(eff ?? 0));
      } else {
        this.draftValues.set(opt.key, eff !== undefined && eff !== null ? String(eff) : "");
      }
    }
  }

  private async loadOptionsForPlugin(pluginId: string): Promise<void> {
    if (!this.opts.api.getPluginOptions) return;
    const plugin = this.report.plugins.find((p) => p.id === pluginId);
    if (!plugin || plugin.options.length === 0) return;
    this.loadingOptionsFor = pluginId;
    this.renderBody();
    try {
      const view = await this.opts.api.getPluginOptions(pluginId);
      this.optionsViewByPlugin.set(pluginId, view);
      if (this.selectedPluginId === pluginId) {
        this.resetDraftsForPlugin(plugin, view);
      }
    } catch {
      // Keep manifest defaults if options endpoint is unavailable
    } finally {
      if (this.loadingOptionsFor === pluginId) {
        this.loadingOptionsFor = null;
      }
      if (this.isOpen() && this.selectedPluginId === pluginId) {
        this.renderBody();
      }
    }
  }

  private copyText(text: string, toastMsg: string): void {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      void navigator.clipboard
        .writeText(text)
        .then(() => this.opts.showToast(toastMsg))
        .catch(() => this.opts.showToast(t("md.copyFailed"), true));
    } else {
      this.opts.showToast(t("md.copyFailed"), true);
    }
  }

  private renderDirBar(): void {
    this.dirBarEl.replaceChildren();
    const dir = this.report.plugins_dir ?? "~/.config/mynote/plugins";
    const pathEl = document.createElement("code");
    pathEl.className = "plugins-dir-code";
    pathEl.dataset.testid = "plugins-dir-path";
    pathEl.textContent = dir;

    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "btn btn-xs btn-ghost btn-has-icon";
    copyBtn.dataset.testid = "plugins-copy-dir-btn";
    const lbl = document.createElement("span");
    lbl.textContent = t("plugins.copyDir");
    copyBtn.append(createIcon("copy", "xs"), lbl);
    copyBtn.addEventListener("click", () => this.copyText(dir, t("plugins.copiedPath")));

    this.dirBarEl.append(pathEl, copyBtn);
  }

  private renderBody(): void {
    this.destroyActiveStoryboard();
    this.bodyEl.replaceChildren();

    if (this.inlineError) {
      const errBanner = document.createElement("div");
      errBanner.className = "plugins-inline-error";
      errBanner.dataset.testid = "plugins-inline-error";
      errBanner.append(createIcon("alert-triangle", "xs"), document.createTextNode(this.inlineError));
      this.bodyEl.appendChild(errBanner);
    }

    if (this.activeTab === "guide") {
      this.renderGuideTab();
      return;
    }

    if (this.report.errors.length > 0) {
      this.bodyEl.appendChild(this.buildDiagnosticsBanner(this.report.errors));
    }

    if (this.report.plugins.length === 0) {
      const empty = document.createElement("div");
      empty.className = "plugins-empty";
      const h = document.createElement("p");
      h.className = "plugins-empty-title";
      h.textContent = t("plugins.emptyTitle");
      const sub = document.createElement("p");
      sub.className = "plugins-empty-sub";
      sub.textContent = t("plugins.emptyBody");
      empty.append(h, sub);
      this.bodyEl.appendChild(empty);
      return;
    }

    const split = document.createElement("div");
    split.className = "plugins-split";

    const listEl = document.createElement("div");
    listEl.className = "plugins-sidebar";
    listEl.setAttribute("role", "listbox");

    for (const plugin of this.report.plugins) {
      const item = document.createElement("button");
      item.type = "button";
      const selected = plugin.id === this.selectedPluginId;
      item.className = `plugins-list-item${selected ? " is-selected" : ""}`;
      item.dataset.testid = `plugin-item-${plugin.id}`;
      item.setAttribute("role", "option");
      item.setAttribute("aria-selected", String(selected));

      const top = document.createElement("div");
      top.className = "plugins-list-item-top";
      const nameEl = document.createElement("span");
      nameEl.className = "plugins-list-item-name";
      nameEl.textContent = resolvePluginDisplayName(plugin);
      const verEl = document.createElement("span");
      verEl.className = "plugins-list-item-ver";
      verEl.textContent = t("plugins.metaVersion", { version: plugin.version });
      top.append(nameEl, verEl);

      const sub = document.createElement("div");
      sub.className = "plugins-list-item-sub";
      const idEl = document.createElement("code");
      idEl.className = "plugins-list-item-id";
      idEl.textContent = plugin.id;
      const badgeEl = document.createElement("span");
      badgeEl.className =
        plugin.runtime === "wasm" && plugin.tier2_capable
          ? "cmd-badge cmd-badge-tier2"
          : "cmd-badge cmd-badge-muted";
      badgeEl.textContent =
        plugin.runtime === "wasm" && plugin.tier2_capable
          ? t("cmd.badgeTier2")
          : t("cmd.badgeExec");
      sub.append(idEl, badgeEl);

      item.append(top, sub);
      item.addEventListener("click", () => this.selectPlugin(plugin));
      listEl.appendChild(item);
    }

    const selectedPlugin =
      this.report.plugins.find((p) => p.id === this.selectedPluginId) ?? this.report.plugins[0]!;
    const detailEl = this.buildPluginDetailPane(selectedPlugin);

    split.append(listEl, detailEl);
    this.bodyEl.appendChild(split);
  }

  private buildDiagnosticsBanner(errors: readonly PluginDiagnostic[]): HTMLElement {
    const wrap = document.createElement("section");
    wrap.className = "plugins-diag-banner";
    wrap.dataset.testid = "plugins-diag-banner";

    const title = document.createElement("div");
    title.className = "plugins-diag-title";
    title.append(
      createIcon("alert-triangle", "xs"),
      document.createTextNode(t("plugins.diagHeading", { count: errors.length })),
    );
    wrap.appendChild(title);

    for (const diag of errors) {
      const row = document.createElement("div");
      row.className = "plugins-diag-row";
      const msg = document.createElement("span");
      msg.className = "plugins-diag-msg";
      msg.textContent = `[${diag.code}] ${diag.message} (${diag.manifest_path})`;
      row.appendChild(msg);

      if (diag.plugin_id && this.opts.api.uninstallPlugin) {
        const rmBtn = document.createElement("button");
        rmBtn.type = "button";
        rmBtn.className = "btn btn-xs btn-danger-ghost";
        rmBtn.dataset.testid = `plugin-remove-broken-${diag.plugin_id}`;
        rmBtn.textContent = t("plugins.diagUninstallBroken");
        rmBtn.addEventListener("click", () => void this.handleUninstall(diag.plugin_id!, false));
        row.appendChild(rmBtn);
      }
      wrap.appendChild(row);
    }
    return wrap;
  }

  private buildPluginDetailPane(plugin: PluginSummaryDto): HTMLElement {
    const pane = document.createElement("div");
    pane.className = "plugins-detail";
    pane.dataset.testid = `plugin-detail-${plugin.id}`;

    // 1. Overview & Security Boundary
    const hero = document.createElement("section");
    hero.className = "plugins-detail-hero";

    const heroTop = document.createElement("div");
    heroTop.className = "plugins-detail-hero-top";
    const nameH = document.createElement("h3");
    nameH.className = "plugins-detail-name";
    nameH.textContent = resolvePluginDisplayName(plugin);
    const idChip = document.createElement("code");
    idChip.className = "plugins-id-chip";
    idChip.textContent = plugin.id;
    const verChip = document.createElement("span");
    verChip.className = "cmd-badge";
    verChip.textContent = t("plugins.metaVersion", { version: plugin.version });
    const rtBadge = document.createElement("span");
    rtBadge.className =
      plugin.runtime === "wasm" && plugin.tier2_capable
        ? "cmd-badge cmd-badge-tier2"
        : "cmd-badge cmd-badge-muted";
    rtBadge.textContent =
      plugin.runtime === "wasm"
        ? plugin.tier2_capable
          ? t("plugins.runtimeWasmTier2")
          : t("plugins.runtimeWasmTier1")
        : t("plugins.runtimeExec");
    heroTop.append(nameH, idChip, verChip, rtBadge);

    const descP = document.createElement("p");
    descP.className = "plugins-detail-desc";
    descP.textContent = resolvePluginDescription(plugin, t("plugins.noDescription"));

    const metaRow = document.createElement("div");
    metaRow.className = "plugins-detail-meta";
    if (plugin.wasm_size_bytes !== undefined) {
      const sz = document.createElement("span");
      sz.textContent = t("plugins.metaWasmSize", { size: formatClipBytes(plugin.wasm_size_bytes) });
      metaRow.appendChild(sz);
    }
    if (plugin.scopes && plugin.scopes.length > 0) {
      const sc = document.createElement("span");
      sc.textContent = t("plugins.metaScopes", { scopes: plugin.scopes.join(", ") });
      metaRow.appendChild(sc);
    }
    const rStats: ReactorPluginStatsDto | undefined = this.report.reactor_stats?.[plugin.id];
    if (rStats) {
      const rs = document.createElement("span");
      rs.textContent = t("plugins.metaReactorStats", { runs: rStats.invocations });
      metaRow.appendChild(rs);
    }

    const secNote = document.createElement("p");
    secNote.className = "plugins-security-note";
    secNote.textContent =
      plugin.runtime === "wasm" && plugin.tier2_capable
        ? t("plugins.tier2Note")
        : t("plugins.tier1Note");

    hero.append(heroTop, descP);
    if (metaRow.childElementCount > 0) hero.appendChild(metaRow);
    hero.appendChild(secNote);
    pane.appendChild(hero);

    // 1b. Interactive Workflow Preview & Real-World Scenarios (for official plugins)
    const officialMeta = getOfficialPluginMeta(plugin.id);
    if (officialMeta) {
      const animSec = document.createElement("section");
      animSec.className = "plugins-section";
      const animTitle = document.createElement("h4");
      animTitle.className = "plugins-section-title";
      animTitle.textContent = t("plugins.sectionStoryboard");
      this.activeStoryboard = mountPluginStoryboard(plugin.id, officialMeta.storyboard);
      animSec.append(animTitle, this.activeStoryboard.element);
      pane.appendChild(animSec);

      if (officialMeta.scenarios.length > 0) {
        pane.appendChild(this.buildScenariosSection(plugin, officialMeta.scenarios));
      }
    }

    // 2. Capabilities & How to Use
    const usageSec = document.createElement("section");
    usageSec.className = "plugins-section";
    const usageTitle = document.createElement("h4");
    usageTitle.className = "plugins-section-title";
    usageTitle.textContent = t("plugins.sectionUsage");
    const usageHint = document.createElement("p");
    usageHint.className = "plugins-section-hint";
    usageHint.textContent = t("plugins.howToHint");
    usageSec.append(usageTitle, usageHint);

    const appendActionGroup = (
      heading: string,
      slot: PluginSlot,
      items: readonly { readonly id: string; readonly title: string; readonly languages?: readonly string[] }[],
    ) => {
      if (items.length === 0) return;
      const group = document.createElement("div");
      group.className = "plugins-action-group";
      const gh = document.createElement("div");
      gh.className = "plugins-action-group-label";
      gh.textContent = heading;
      group.appendChild(gh);

      for (const act of items) {
        const row = document.createElement("div");
        row.className = "plugins-action-row";

        const info = document.createElement("div");
        info.className = "plugins-action-info";
        const localizedActTitle = resolvePluginActionTitle(plugin.id, slot, act.id, act.title);
        const actTitle = document.createElement("span");
        actTitle.className = "plugins-action-title";
        actTitle.textContent = localizedActTitle;
        const actId = document.createElement("code");
        actId.className = "plugins-action-id";
        actId.textContent = act.id;
        const langChip = document.createElement("span");
        langChip.className = "cmd-badge cmd-badge-muted";
        langChip.textContent =
          act.languages && act.languages.length > 0 ? act.languages.join(", ") : t("plugins.anyLang");
        info.append(actTitle, actId, langChip);

        const btns = document.createElement("div");
        btns.className = "plugins-action-btns";

        const cliCmd = this.buildCliCommand(plugin.id, slot, act.id, act.languages);
        const copyCliBtn = document.createElement("button");
        copyCliBtn.type = "button";
        copyCliBtn.className = "btn btn-xs btn-ghost btn-has-icon";
        copyCliBtn.title = cliCmd;
        const copyLbl = document.createElement("span");
        copyLbl.textContent = t("plugins.copyCli");
        copyCliBtn.append(createIcon("copy", "xs"), copyLbl);
        copyCliBtn.addEventListener("click", () => this.copyText(cliCmd, t("plugins.copiedCmd")));

        const runBtn = document.createElement("button");
        runBtn.type = "button";
        runBtn.className = "btn btn-xs btn-has-icon";
        runBtn.dataset.testid = `plugin-detail-run-${plugin.id}-${slot}-${act.id}`;
        const runDisableReason = this.computeRunDisabledReason(plugin, slot, act.languages);
        const runLbl = document.createElement("span");
        runLbl.textContent = t("plugins.runNow");
        runBtn.append(createIcon("play", "xs"), runLbl);
        if (runDisableReason) {
          runBtn.disabled = true;
          runBtn.title = runDisableReason;
        } else {
          runBtn.title = `${resolvePluginDisplayName(plugin)} · ${localizedActTitle}`;
          runBtn.addEventListener("click", () => {
            this.close();
            void this.opts.onExecuteAction(plugin, slot, act.id);
          });
        }

        btns.append(copyCliBtn, runBtn);
        row.append(info, btns);
        group.appendChild(row);
      }
      usageSec.appendChild(group);
    };

    appendActionGroup(t("plugins.slotTransform"), "transform", plugin.contributes.transforms ?? []);
    appendActionGroup(t("plugins.slotCommand"), "command", plugin.contributes.commands ?? []);
    appendActionGroup(t("plugins.slotInspector"), "inspector", plugin.contributes.inspectors ?? []);

    const reactors = plugin.contributes.reactors ?? [];
    if (reactors.length > 0) {
      const group = document.createElement("div");
      group.className = "plugins-action-group";
      const gh = document.createElement("div");
      gh.className = "plugins-action-group-label";
      gh.textContent = t("plugins.slotReactor");
      group.appendChild(gh);
      for (const rc of reactors) {
        const row = document.createElement("div");
        row.className = "plugins-action-row";
        const info = document.createElement("div");
        info.className = "plugins-action-info";
        const rcId = document.createElement("code");
        rcId.className = "plugins-action-id";
        rcId.textContent = rc.id;
        const evSpan = document.createElement("span");
        evSpan.className = "cmd-badge cmd-badge-muted";
        evSpan.textContent = t("plugins.eventsLabel", { events: rc.events.join(", ") });
        info.append(rcId, evSpan);
        row.appendChild(info);
        group.appendChild(row);
      }
      usageSec.appendChild(group);
    }

    pane.appendChild(usageSec);

    // 3. Options & Credentials
    pane.appendChild(this.buildOptionsSection(plugin));

    // 4. Uninstall
    if (this.opts.api.uninstallPlugin) {
      pane.appendChild(this.buildUninstallSection(plugin));
    }

    return pane;
  }

  private computeRunDisabledReason(
    plugin: PluginSummaryDto,
    slot: PluginSlot,
    languages: readonly string[] | undefined,
  ): string | undefined {
    const blk = this.opts.getActiveBlock();
    const needsBlock = slot !== "command" || Boolean(languages && languages.length > 0);
    if (!blk) {
      return needsBlock ? t("plugin.errNoActiveBlock") : undefined;
    }
    if (languages && languages.length > 0 && !this.opts.matchesPluginLangs(languages, blk.lang)) {
      return t("cmd.requiresLang", { lang: languages.join("/") });
    }
    if (blk.is_locked) {
      if (plugin.runtime !== "wasm" || !plugin.tier2_capable) {
        return t("cmd.lockedUnsupported");
      }
    } else if (needsBlock && !this.opts.isBlockEditable(blk.id)) {
      return t("plugin.errNoActiveBlock");
    }
    return undefined;
  }

  private buildCliCommand(
    pluginId: string,
    slot: PluginSlot,
    actionId: string,
    languages: readonly string[] | undefined,
  ): string {
    const blk = this.opts.getActiveBlock();
    const blkArg = blk ? `--block ${blk.id}` : "--block <block_id>";
    if (slot === "command" && (!languages || languages.length === 0)) {
      return `mynote ext run ${pluginId} ${actionId}`;
    }
    if (slot === "command") {
      return `mynote ext run ${pluginId} ${actionId} ${blkArg}`;
    }
    return `mynote ext run ${pluginId} ${actionId} --slot ${slot} ${blkArg}`;
  }

  private buildScenariosSection(
    plugin: PluginSummaryDto,
    scenarios: readonly PluginScenarioSpec[],
  ): HTMLElement {
    const locale = getLocale();
    const sec = document.createElement("section");
    sec.className = "plugins-section";
    sec.dataset.testid = `plugin-scenarios-${plugin.id}`;

    const title = document.createElement("h4");
    title.className = "plugins-section-title";
    title.textContent = t("plugins.sectionScenarios");
    sec.appendChild(title);

    const grid = document.createElement("div");
    grid.className = "plugins-scenarios-grid";

    scenarios.forEach((sc, idx) => {
      const card = document.createElement("div");
      card.className = "plugins-scenario-card";

      const head = document.createElement("div");
      head.className = "plugins-scenario-head";

      const titleGroup = document.createElement("div");
      titleGroup.className = "plugins-scenario-title-group";
      const h = document.createElement("span");
      h.className = "plugins-scenario-title";
      h.textContent = pickLocalized(sc.title, locale);
      const langBadge = document.createElement("span");
      langBadge.className = "cmd-badge cmd-badge-muted";
      langBadge.textContent = sc.sampleLang;
      titleGroup.append(h, langBadge);
      head.appendChild(titleGroup);

      if (this.opts.onTryScenario) {
        const tryBtn = document.createElement("button");
        tryBtn.type = "button";
        tryBtn.className = "btn btn-xs btn-has-icon";
        tryBtn.dataset.testid = `plugin-try-scenario-${plugin.id}-${idx}`;
        const autoRun = sc.recommendedAction?.slot === "inspector";
        const lbl = document.createElement("span");
        lbl.textContent = autoRun ? t("plugins.tryAndRun") : t("plugins.trySample");
        tryBtn.append(createIcon(autoRun ? "play" : "plus", "xs"), lbl);
        tryBtn.addEventListener("click", () => {
          this.close();
          void this.opts.onTryScenario?.(plugin, sc);
        });
        head.appendChild(tryBtn);
      }

      const summary = document.createElement("p");
      summary.className = "plugins-scenario-summary";
      summary.textContent = pickLocalized(sc.summary, locale);

      const pre = document.createElement("pre");
      pre.className = "plugins-scenario-sample";
      const code = document.createElement("code");
      code.textContent = sc.sampleContent;
      pre.appendChild(code);

      card.append(head, summary, pre);
      grid.appendChild(card);
    });

    sec.appendChild(grid);
    return sec;
  }

  private buildOptionsSection(plugin: PluginSummaryDto): HTMLElement {
    const sec = document.createElement("section");
    sec.className = "plugins-section";
    sec.dataset.testid = `plugin-options-section-${plugin.id}`;

    const title = document.createElement("h4");
    title.className = "plugins-section-title";
    title.textContent = t("plugins.sectionOptions");
    sec.appendChild(title);

    if (plugin.options.length === 0) {
      const empty = document.createElement("p");
      empty.className = "plugins-section-hint";
      empty.textContent = t("plugins.optionsEmpty");
      sec.appendChild(empty);
      return sec;
    }

    if (this.loadingOptionsFor === plugin.id && !this.optionsViewByPlugin.has(plugin.id)) {
      const loading = document.createElement("p");
      loading.className = "plugins-section-hint";
      loading.textContent = t("plugins.optionsLoading");
      sec.appendChild(loading);
      return sec;
    }

    const view = this.optionsViewByPlugin.get(plugin.id) ?? null;
    const configuredSecrets = new Set(
      view?.configured_secrets ?? plugin.configured_secrets ?? [],
    );

    const grid = document.createElement("div");
    grid.className = "plugins-options-grid";

    for (const opt of plugin.options) {
      grid.appendChild(this.buildOptionRow(plugin, opt, view, configuredSecrets));
    }
    sec.appendChild(grid);

    if (this.opts.api.putPluginOptions) {
      const footer = document.createElement("div");
      footer.className = "plugins-options-footer";
      const saveBtn = document.createElement("button");
      saveBtn.type = "button";
      saveBtn.className = "btn btn-primary btn-sm";
      saveBtn.dataset.testid = `plugin-options-save-${plugin.id}`;
      saveBtn.disabled = this.savingOptions;
      saveBtn.textContent = this.savingOptions ? t("plugins.savingOptions") : t("plugins.saveOptions");
      saveBtn.addEventListener("click", () => void this.handleSaveOptions(plugin));
      footer.appendChild(saveBtn);
      sec.appendChild(footer);
    }

    return sec;
  }

  private buildOptionRow(
    plugin: PluginSummaryDto,
    opt: PluginOptionDef,
    view: PluginOptionsViewDto | null,
    configuredSecrets: ReadonlySet<string>,
  ): HTMLElement {
    const row = document.createElement("div");
    row.className = "plugins-option-row";

    const optCopy = resolvePluginOptionCopy(plugin.id, opt);
    const header = document.createElement("div");
    header.className = "plugins-option-header";
    const lbl = document.createElement("label");
    lbl.className = "plugins-option-label";
    const inputId = `plugin-opt-${plugin.id}-${opt.key}`;
    lbl.htmlFor = inputId;
    lbl.textContent = optCopy.label;

    const keyCode = document.createElement("code");
    keyCode.className = "plugins-action-id";
    keyCode.textContent = opt.key;
    header.append(lbl, keyCode);

    if (opt.kind === "secret") {
      const isSet = configuredSecrets.has(opt.key);
      const statusChip = document.createElement("span");
      statusChip.className = isSet ? "cmd-badge plugins-secret-set" : "cmd-badge cmd-badge-muted";
      statusChip.dataset.testid = `plugin-secret-status-${plugin.id}-${opt.key}`;
      statusChip.textContent = isSet ? t("plugins.secretConfigured") : t("plugins.secretUnset");
      header.appendChild(statusChip);
    } else if (view && Object.prototype.hasOwnProperty.call(view.values, opt.key) && this.opts.api.putPluginOptions) {
      const resetBtn = document.createElement("button");
      resetBtn.type = "button";
      resetBtn.className = "btn btn-xs btn-ghost";
      resetBtn.textContent = t("plugins.resetDefault");
      resetBtn.addEventListener("click", () => void this.handleUnsetOption(plugin, opt.key, false));
      header.appendChild(resetBtn);
    }

    row.appendChild(header);

    if (optCopy.description) {
      const desc = document.createElement("p");
      desc.className = "plugins-option-desc";
      desc.textContent = optCopy.description;
      row.appendChild(desc);
    }

    const ctrlRow = document.createElement("div");
    ctrlRow.className = "plugins-option-ctrl";

    if (opt.kind === "boolean") {
      const chk = document.createElement("input");
      chk.type = "checkbox";
      chk.id = inputId;
      chk.dataset.testid = `plugin-opt-input-${plugin.id}-${opt.key}`;
      chk.checked = Boolean(this.draftValues.get(opt.key));
      chk.addEventListener("change", () => {
        this.draftValues.set(opt.key, chk.checked);
      });
      ctrlRow.appendChild(chk);
    } else if (opt.kind === "number") {
      const inp = document.createElement("input");
      inp.type = "number";
      inp.id = inputId;
      inp.className = "input input-sm";
      inp.dataset.testid = `plugin-opt-input-${plugin.id}-${opt.key}`;
      inp.value = String(this.draftValues.get(opt.key) ?? 0);
      inp.addEventListener("input", () => {
        const parsed = Number(inp.value);
        if (Number.isFinite(parsed)) {
          this.draftValues.set(opt.key, parsed);
        }
      });
      ctrlRow.appendChild(inp);
    } else if (opt.kind === "secret") {
      const isSet = configuredSecrets.has(opt.key);
      const inp = document.createElement("input");
      inp.type = "password";
      inp.id = inputId;
      inp.className = "input input-sm";
      inp.autocomplete = "new-password";
      inp.dataset.testid = `plugin-opt-input-${plugin.id}-${opt.key}`;
      inp.placeholder = isSet ? t("plugins.secretPlaceholderSet") : t("plugins.secretPlaceholderUnset");
      inp.value = this.draftSecrets.get(opt.key) ?? "";
      inp.addEventListener("input", () => {
        if (inp.value) {
          this.draftSecrets.set(opt.key, inp.value);
        } else {
          this.draftSecrets.delete(opt.key);
        }
      });
      ctrlRow.appendChild(inp);

      if (isSet && this.opts.api.putPluginOptions) {
        const clrBtn = document.createElement("button");
        clrBtn.type = "button";
        clrBtn.className = "btn btn-xs btn-danger-ghost";
        clrBtn.dataset.testid = `plugin-secret-clear-${plugin.id}-${opt.key}`;
        clrBtn.textContent = t("plugins.clearSecret");
        clrBtn.addEventListener("click", () => void this.handleUnsetOption(plugin, opt.key, true));
        ctrlRow.appendChild(clrBtn);
      }
    } else {
      const inp = document.createElement("input");
      inp.type = "text";
      inp.id = inputId;
      inp.className = "input input-sm";
      inp.dataset.testid = `plugin-opt-input-${plugin.id}-${opt.key}`;
      inp.value = String(this.draftValues.get(opt.key) ?? "");
      inp.addEventListener("input", () => {
        this.draftValues.set(opt.key, inp.value);
      });
      ctrlRow.appendChild(inp);
    }

    row.appendChild(ctrlRow);
    return row;
  }

  private async handleSaveOptions(plugin: PluginSummaryDto): Promise<void> {
    if (!this.opts.api.putPluginOptions || this.savingOptions) return;
    this.savingOptions = true;
    this.inlineError = null;
    this.renderBody();

    const values: Record<string, string | number | boolean> = {};
    for (const opt of plugin.options) {
      if (opt.kind === "secret") continue;
      const v = this.draftValues.get(opt.key);
      if (v !== undefined) {
        values[opt.key] = v;
      }
    }
    const secrets: Record<string, string> = {};
    for (const [k, v] of this.draftSecrets.entries()) {
      if (v.length > 0) {
        secrets[k] = v;
      }
    }

    try {
      const updated = await this.opts.api.putPluginOptions(plugin.id, {
        values,
        ...(Object.keys(secrets).length > 0 ? { secrets } : {}),
      });
      this.draftSecrets.clear();
      this.optionsViewByPlugin.set(plugin.id, updated);
      this.resetDraftsForPlugin(plugin, updated);
      await this.opts.onPluginsChanged();
      this.opts.showToast(t("plugins.toastOptionsSaved", { name: plugin.name }));
    } catch (err) {
      this.inlineError = err instanceof LocalApiError ? err.message : String(err);
    } finally {
      this.savingOptions = false;
      if (this.isOpen()) {
        this.renderBody();
      }
    }
  }

  private async handleUnsetOption(plugin: PluginSummaryDto, key: string, isSecret: boolean): Promise<void> {
    if (!this.opts.api.putPluginOptions || this.savingOptions) return;
    this.savingOptions = true;
    this.inlineError = null;
    try {
      const updated = await this.opts.api.putPluginOptions(plugin.id, { unset: [key] });
      this.draftSecrets.delete(key);
      this.optionsViewByPlugin.set(plugin.id, updated);
      this.resetDraftsForPlugin(plugin, updated);
      await this.opts.onPluginsChanged();
      if (isSecret) {
        this.opts.showToast(t("plugins.toastSecretCleared", { key }));
      } else {
        this.opts.showToast(t("plugins.toastOptionsSaved", { name: plugin.name }));
      }
    } catch (err) {
      this.inlineError = err instanceof LocalApiError ? err.message : String(err);
    } finally {
      this.savingOptions = false;
      if (this.isOpen()) {
        this.renderBody();
      }
    }
  }

  private buildUninstallSection(plugin: PluginSummaryDto): HTMLElement {
    const sec = document.createElement("section");
    sec.className = "plugins-section plugins-danger-section";

    const title = document.createElement("h4");
    title.className = "plugins-section-title";
    title.textContent = t("plugins.sectionDanger");
    const hint = document.createElement("p");
    hint.className = "plugins-section-hint";
    hint.textContent = t("plugins.uninstallHint", { id: plugin.id });
    sec.append(title, hint);

    if (this.uninstallConfirmFor !== plugin.id) {
      const triggerBtn = document.createElement("button");
      triggerBtn.type = "button";
      triggerBtn.className = "btn btn-sm btn-danger-ghost btn-has-icon";
      triggerBtn.dataset.testid = `plugin-uninstall-trigger-${plugin.id}`;
      const lbl = document.createElement("span");
      lbl.textContent = t("plugins.uninstallBtn");
      triggerBtn.append(createIcon("trash", "xs"), lbl);
      triggerBtn.addEventListener("click", () => {
        this.uninstallConfirmFor = plugin.id;
        this.uninstallPurgeConfig = false;
        this.renderBody();
      });
      sec.appendChild(triggerBtn);
      return sec;
    }

    const confirmBox = document.createElement("div");
    confirmBox.className = "plugins-uninstall-confirm";

    const purgeLabel = document.createElement("label");
    purgeLabel.className = "plugins-purge-check";
    const purgeChk = document.createElement("input");
    purgeChk.type = "checkbox";
    purgeChk.dataset.testid = `plugin-uninstall-purge-${plugin.id}`;
    purgeChk.checked = this.uninstallPurgeConfig;
    purgeChk.addEventListener("change", () => {
      this.uninstallPurgeConfig = purgeChk.checked;
    });
    const purgeTxt = document.createElement("span");
    purgeTxt.textContent = t("plugins.uninstallPurgeLabel");
    purgeLabel.append(purgeChk, purgeTxt);

    const actions = document.createElement("div");
    actions.className = "plugins-uninstall-actions";

    const confirmBtn = document.createElement("button");
    confirmBtn.type = "button";
    confirmBtn.className = "btn btn-sm btn-danger";
    confirmBtn.dataset.testid = `plugin-uninstall-confirm-${plugin.id}`;
    confirmBtn.disabled = this.uninstallBusy;
    confirmBtn.textContent = t("plugins.uninstallConfirm");
    confirmBtn.addEventListener("click", () =>
      void this.handleUninstall(plugin.id, this.uninstallPurgeConfig),
    );

    const cancelBtn = document.createElement("button");
    cancelBtn.type = "button";
    cancelBtn.className = "btn btn-sm btn-ghost";
    cancelBtn.disabled = this.uninstallBusy;
    cancelBtn.textContent = t("plugins.uninstallCancel");
    cancelBtn.addEventListener("click", () => {
      this.uninstallConfirmFor = null;
      this.uninstallPurgeConfig = false;
      this.renderBody();
    });

    actions.append(confirmBtn, cancelBtn);
    confirmBox.append(purgeLabel, actions);
    sec.appendChild(confirmBox);
    return sec;
  }

  private async handleUninstall(pluginId: string, purgeConfig: boolean): Promise<void> {
    if (!this.opts.api.uninstallPlugin || this.uninstallBusy) return;
    this.uninstallBusy = true;
    this.inlineError = null;
    try {
      await this.opts.api.uninstallPlugin(pluginId, { purge_config: purgeConfig });
      this.uninstallConfirmFor = null;
      this.uninstallPurgeConfig = false;
      this.optionsViewByPlugin.delete(pluginId);
      if (this.selectedPluginId === pluginId) {
        this.selectedPluginId = null;
      }
      await this.opts.onPluginsChanged();
      await this.refresh();
      this.opts.showToast(t("plugins.toastUninstalled", { id: pluginId }));
    } catch (err) {
      this.inlineError = err instanceof LocalApiError ? err.message : String(err);
      if (this.isOpen()) this.renderBody();
    } finally {
      this.uninstallBusy = false;
    }
  }

  private renderGuideTab(): void {
    const wrap = document.createElement("div");
    wrap.className = "plugins-guide";
    wrap.dataset.testid = "plugins-guide-content";

    const appendCard = (title: string, body: string, codeSnippet?: string) => {
      const card = document.createElement("section");
      card.className = "plugins-guide-card";
      const h = document.createElement("h3");
      h.className = "plugins-guide-title";
      h.textContent = title;
      const p = document.createElement("p");
      p.className = "plugins-guide-body";
      p.textContent = body;
      card.append(h, p);

      if (codeSnippet) {
        const preWrap = document.createElement("div");
        preWrap.className = "plugins-guide-code-wrap";
        const copyBtn = document.createElement("button");
        copyBtn.type = "button";
        copyBtn.className = "btn btn-xs btn-ghost btn-has-icon plugins-guide-copy";
        const lbl = document.createElement("span");
        lbl.textContent = t("md.copyCode");
        copyBtn.append(createIcon("copy", "xs"), lbl);
        copyBtn.addEventListener("click", () => this.copyText(codeSnippet, t("plugins.copiedCmd")));

        const pre = document.createElement("pre");
        pre.className = "plugins-guide-pre";
        const code = document.createElement("code");
        code.textContent = codeSnippet;
        pre.appendChild(code);
        preWrap.append(copyBtn, pre);
        card.appendChild(preWrap);
      }
      wrap.appendChild(card);
    };

    appendCard(t("plugins.guideInstallTitle"), t("plugins.guideInstallBody"), GUIDE_CLI_SNIPPET);
    appendCard(t("plugins.guideUseTitle"), t("plugins.guideUseBody"));
    appendCard(t("plugins.guideExecTitle"), t("plugins.guideExecBody"), GUIDE_EXEC_SNIPPET);
    appendCard(t("plugins.guideWasmTitle"), t("plugins.guideWasmBody"), GUIDE_WASM_SNIPPET);

    this.bodyEl.appendChild(wrap);
  }
}
