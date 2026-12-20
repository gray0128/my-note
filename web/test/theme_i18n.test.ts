import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { MobilePwaApp } from "../src/pwa/pwaApp";
import {
  getLocale,
  LOCALE_STORAGE_KEY,
  setLocale,
  subscribeLocale,
  toggleLocale,
} from "../src/i18n";
import {
  getResolvedTheme,
  getThemePalette,
  getThemePreference,
  initTheme,
  PALETTE_STORAGE_KEY,
  setThemePalette,
  setThemePreference,
  subscribeTheme,
  THEME_COLOR_DARK,
  THEME_COLOR_LIGHT,
  THEME_COLOR_QUARTZ_DARK,
  THEME_COLOR_QUARTZ_LIGHT,
  THEME_STORAGE_KEY,
} from "../src/theme";
import type { BlockDto, BootstrapResponse, BufferDto, SyncStatusDto } from "../src/types";

const FORBIDDEN_EMOJIS = ["🔒", "🔓", "⚡", "⚠", "🖼"];

function createMemoryStorage(): Storage {
  const map = new Map<string, string>();
  return {
    get length() {
      return map.size;
    },
    clear() {
      map.clear();
    },
    getItem(key: string) {
      return map.has(key) ? map.get(key)! : null;
    },
    key(index: number) {
      return [...map.keys()][index] ?? null;
    },
    removeItem(key: string) {
      map.delete(key);
    },
    setItem(key: string, value: string) {
      map.set(key, String(value));
    },
  };
}

function ensureTestLocalStorage(): Storage {
  const existing = window.localStorage;
  if (
    existing &&
    typeof existing.getItem === "function" &&
    typeof existing.setItem === "function" &&
    typeof existing.removeItem === "function" &&
    typeof existing.clear === "function"
  ) {
    existing.clear();
    return existing;
  }
  const mem = createMemoryStorage();
  Object.defineProperty(window, "localStorage", { value: mem, configurable: true });
  Object.defineProperty(globalThis, "localStorage", { value: mem, configurable: true });
  return mem;
}

function installFakeMatchMedia(initialDark: boolean) {
  let darkMatches = initialDark;
  const listeners = new Set<() => void>();
  const mql = {
    media: "(prefers-color-scheme: dark)",
    get matches() {
      return darkMatches;
    },
    onchange: null,
    addEventListener: (_type: string, fn: () => void) => {
      listeners.add(fn);
    },
    removeEventListener: (_type: string, fn: () => void) => {
      listeners.delete(fn);
    },
    addListener: (fn: () => void) => {
      listeners.add(fn);
    },
    removeListener: (fn: () => void) => {
      listeners.delete(fn);
    },
    dispatchEvent: () => true,
  } as unknown as MediaQueryList;

  vi.stubGlobal(
    "matchMedia",
    vi.fn((query: string) => {
      if (query === "(prefers-color-scheme: dark)") return mql;
      return {
        media: query,
        matches: false,
        onchange: null,
        addEventListener: () => {},
        removeEventListener: () => {},
        addListener: () => {},
        removeListener: () => {},
        dispatchEvent: () => true,
      } as unknown as MediaQueryList;
    }),
  );

  return {
    setDark(next: boolean) {
      darkMatches = next;
      for (const fn of [...listeners]) fn();
    },
  };
}

describe("Theme controller, Bilingual i18n, CSP & Emoji Hygiene", () => {
  beforeEach(() => {
    ensureTestLocalStorage();
    document.head.innerHTML =
      '<meta name="color-scheme" content="light dark" /><meta name="theme-color" content="#171614" />';
    document.body.innerHTML = '<div id="app" class="app-shell"></div>';
    document.documentElement.dataset.theme = "auto";
    document.documentElement.lang = "en";
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    window.localStorage?.clear?.();
  });

  it("manages 3-state theme persistence, meta/data-theme sync, OS change immunity, and cross-tab storage sync", () => {
    const mm = installFakeMatchMedia(false);
    const snap0 = initTheme();
    expect(snap0.preference).toBe("system");
    expect(snap0.resolved).toBe("light");
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBeNull();
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute("content")).toBe(
      "light dark",
    );
    expect(document.documentElement.dataset.theme).toBe("auto");
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_LIGHT,
    );

    const seen: string[] = [];
    const unsub = subscribeTheme((s) => seen.push(`${s.preference}:${s.resolved}:${s.systemTheme}`));

    // Pin Dark
    setThemePreference("dark");
    expect(getThemePreference()).toBe("dark");
    expect(getResolvedTheme()).toBe("dark");
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe("dark");
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute("content")).toBe("dark");
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_DARK,
    );

    // OS switches to dark and back to light: stored "dark" override MUST NEVER be removed!
    mm.setDark(true);
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe("dark");
    expect(getThemePreference()).toBe("dark");
    mm.setDark(false);
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe("dark");
    expect(getThemePreference()).toBe("dark");
    expect(getResolvedTheme()).toBe("dark");

    // Pin Light
    setThemePreference("light");
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe("light");
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute("content")).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_LIGHT,
    );

    // Return to System -> removes localStorage key and restores "light dark" / "auto"
    setThemePreference("system");
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBeNull();
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute("content")).toBe(
      "light dark",
    );
    expect(document.documentElement.dataset.theme).toBe("auto");

    // OS changes to dark while in System -> resolved flips to dark and theme-color updates
    mm.setDark(true);
    expect(getResolvedTheme()).toBe("dark");
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_DARK,
    );

    // Cross-tab storage sync
    localStorage.setItem(THEME_STORAGE_KEY, "light");
    window.dispatchEvent(
      new StorageEvent("storage", {
        key: THEME_STORAGE_KEY,
        newValue: "light",
      }),
    );
    expect(getThemePreference()).toBe("light");
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute("content")).toBe("light");
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(seen.at(-1)).toBe("light:light:dark");

    unsub();
  });

  it("handles i18n locale persistence, toggleLocale, <html lang> sync, and cross-tab storage sync", () => {
    expect(getLocale()).toBe("en");
    const observed: string[] = [];
    const unsub = subscribeLocale((loc) => observed.push(loc));

    setLocale("zh-CN");
    expect(getLocale()).toBe("zh-CN");
    expect(localStorage.getItem(LOCALE_STORAGE_KEY)).toBe("zh-CN");
    expect(document.documentElement.lang).toBe("zh-CN");

    toggleLocale();
    expect(getLocale()).toBe("en");
    expect(localStorage.getItem(LOCALE_STORAGE_KEY)).toBe("en");
    expect(document.documentElement.lang).toBe("en");

    // Cross-tab storage sync
    localStorage.setItem(LOCALE_STORAGE_KEY, "zh-CN");
    window.dispatchEvent(
      new StorageEvent("storage", {
        key: LOCALE_STORAGE_KEY,
        newValue: "zh-CN",
      }),
    );
    expect(getLocale()).toBe("zh-CN");
    expect(document.documentElement.lang).toBe("zh-CN");
    expect(observed).toEqual(["zh-CN", "en", "zh-CN"]);

    unsub();
  });

  it("Mobile PWA: exposes Theme & Language controls in both Onboarding and Paired states, preserves Vault RAM across locale switch, and enforces SEC-08 hide wipe", async () => {
    installFakeMatchMedia(false);
    const pwaRoot = document.createElement("div");
    pwaRoot.className = "pwa-shell";
    document.body.appendChild(pwaRoot);

    const pwa = new MobilePwaApp(pwaRoot);
    const internals = pwa as unknown as {
      creds: {
        device_id: string;
        device_token: string;
        sync_url: string;
        smks: Array<{ smk_kid: string; smk_b64: string }>;
      } | null;
      buffers: Array<{ id: string; name: string; position: string; state: string; updated_at_ms: number }>;
      blocks: Array<{
        id: string;
        buffer_id: string;
        position: string;
        lang: string;
        public_hint: string | null;
        state: string;
        is_locked: boolean;
        has_unlocked_concurrent_version: boolean;
        display_op_id: string | null;
        updated_at_ms: number;
        versions: Array<{
          op_id: string;
          hlc: string;
          device_id: string;
          actor: string;
          is_display: boolean;
          is_locked: boolean;
          key_id: string | null;
          content: string | null;
          mnb1_b64: string | null;
          mnw1_b64: string | null;
          body_state: string;
        }>;
      }>;
      activeBufferId: string | null;
      vaultSession: { isLocked(): boolean; lockAndZeroize(): void; free(): void } | null;
      unlockedPlaintext: Map<string, Map<string, string>>;
      render(): void;
    };

    // 1. Onboarding state has Theme + Language controls and translates cleanly
    internals.render();
    const themeAnchorBefore = pwaRoot.querySelector(".popover-anchor");
    const langSwitchBefore = pwaRoot.querySelector('[data-testid="pwa-lang-switch"]');
    expect(pwaRoot.querySelector('[data-testid="pwa-theme-trigger"]')).not.toBeNull();
    expect(langSwitchBefore).not.toBeNull();
    expect(pwaRoot.querySelector(".onboard-title")?.textContent).toBe("Pair Read-Only Mobile Device");

    let headerControlsDetached = false;
    const headerObserver = new MutationObserver((muts) => {
      for (const m of muts) {
        for (const removed of m.removedNodes) {
          if (removed === themeAnchorBefore || removed === langSwitchBefore || (removed instanceof Element && (removed.contains(themeAnchorBefore) || removed.contains(langSwitchBefore)))) {
            headerControlsDetached = true;
          }
        }
      }
    });
    headerObserver.observe(pwaRoot.querySelector(".pwa-header")!, { childList: true, subtree: true });

    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-lang-opt-zh-CN"]')!.click();
    expect(pwaRoot.querySelector(".onboard-title")?.textContent).toBe("配对只读移动设备");
    expect(pwaRoot.querySelector(".ro-pill")?.textContent).toBe("只读");
    // Flush microtasks so MutationObserver callback runs
    await Promise.resolve();
    expect(headerControlsDetached).toBe(false);
    expect(pwaRoot.querySelector(".popover-anchor")).toBe(themeAnchorBefore);
    headerObserver.disconnect();

    // 2. Paired state with unlocked Tier 2 Vault in RAM
    let locked = false;
    internals.creds = {
      device_id: "dev_iphone01",
      device_token: "tok",
      sync_url: "https://sync.example.com",
      smks: [],
    };
    internals.buffers = [{ id: "01BUF_M", name: "mobile", position: "a0", state: "active", updated_at_ms: 1000 }];
    internals.activeBufferId = "01BUF_M";
    internals.blocks = [
      {
        id: "01BLK_PWA_T2",
        buffer_id: "01BUF_M",
        position: "a0",
        lang: "text",
        public_hint: "Prod Key",
        state: "active",
        is_locked: true,
        has_unlocked_concurrent_version: false,
        display_op_id: "01OP_1",
        updated_at_ms: 1000,
        versions: [
          {
            op_id: "01OP_1",
            hlc: "000000000001000-00000-dev_mac",
            device_id: "dev_mac",
            actor: "human",
            is_display: true,
            is_locked: true,
            key_id: "01KEY_1",
            content: null,
            mnb1_b64: "AAA",
            mnw1_b64: "BBB",
            body_state: "locked",
          },
        ],
      },
    ];
    internals.vaultSession = {
      isLocked: () => locked,
      lockAndZeroize: () => {
        locked = true;
      },
      free: () => {},
    };
    internals.unlockedPlaintext.set("01BLK_PWA_T2", new Map([["01OP_1", "PWA_RAM_SECRET_VALUE"]]));
    internals.render();

    expect(pwaRoot.textContent).toContain("PWA_RAM_SECRET_VALUE");
    expect(pwaRoot.querySelector('[data-testid="pwa-vault-lock-btn"]')?.textContent).toBe("锁定");

    // Switch back to EN -> Vault RAM secret stays intact!
    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-lang-opt-en"]')!.click();
    expect(pwaRoot.textContent).toContain("PWA_RAM_SECRET_VALUE");
    expect(pwaRoot.querySelector('[data-testid="pwa-vault-lock-btn"]')?.textContent).toBe("Lock");
    expect(pwaRoot.querySelector(".ro-pill")?.textContent).toBe("READ-ONLY");

    // Theme switching works in PWA too
    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-theme-opt-dark"]')!.click();
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(localStorage.getItem(THEME_STORAGE_KEY)).toBe("dark");

    // Zero inline style & zero forbidden emojis in PWA DOM
    for (const el of pwaRoot.querySelectorAll("*")) {
      expect(el.getAttribute("style"), `Unexpected inline style on PWA <${el.tagName}>`).toBeNull();
    }
    const pwaText = pwaRoot.textContent ?? "";
    for (const emoji of FORBIDDEN_EMOJIS) {
      expect(pwaText, `Forbidden emoji ${emoji} found in PWA DOM`).not.toContain(emoji);
    }

    // SEC-08: visibilitychange: hidden still wipes immediately
    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(pwaRoot.textContent).not.toContain("PWA_RAM_SECRET_VALUE");
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });

    pwa.destroy();
    pwaRoot.remove();
  });

  it("enforces strict CSP-safe HTML & /theme-init.js bootstrap contract", async () => {
    const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
      readFileSync(p: string, enc: string): string;
    };
    const pwaHtml = fsMod.readFileSync("pwa.html", "utf8");
    const swJs = fsMod.readFileSync("public-pwa/sw.js", "utf8");
    const pwaInit = fsMod.readFileSync("public-pwa/theme-init.js", "utf8");

    for (const html of [pwaHtml]) {
      expect(html).toContain('<meta name="color-scheme" content="light dark" />');
      expect(html).toContain('<meta name="theme-color" content="#171614" />');
      expect(html).toContain('<script src="/theme-init.js"></script>');
      expect(html).toContain('data-theme="auto"');
      // ZERO inline <script> bodies
      const scriptTags = [...html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/gi)];
      expect(scriptTags.length).toBeGreaterThanOrEqual(2);
      for (const [, attrs, body] of scriptTags) {
        expect(attrs).toMatch(/\bsrc=/i);
        expect(body.trim()).toBe("");
      }
    }

    expect(swJs).toContain("mynote-pwa-shell-v5");
    expect(swJs).toContain('"/theme-init.js"');

    // Execute bootstrap script against stored theme & locale
    localStorage.setItem(THEME_STORAGE_KEY, "dark");
    localStorage.setItem(LOCALE_STORAGE_KEY, "zh-CN");
    new Function(pwaInit)();
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.documentElement.lang).toBe("zh-CN");
    expect(document.querySelector('meta[name="color-scheme"]')?.getAttribute("content")).toBe("dark");
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe("#171614");
  });

  it("refinement pass invariants: GFM CM6 highlight tags, Find decorations + Prev, Conflict badge, ⌘P quick switcher, localized History/Trash, and PWA cli-chip", async () => {
    const mm = installFakeMatchMedia(false);
    const snap0 = initTheme();
    expect(snap0.palette).toBe("editorial_warm");
    expect(getThemePalette()).toBe("editorial_warm");
    expect(document.documentElement.dataset.palette).toBe("warm");
    expect(localStorage.getItem(PALETTE_STORAGE_KEY)).toBeNull();
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_LIGHT,
    );

    setThemePalette("quartz_cool");
    expect(getThemePalette()).toBe("quartz_cool");
    expect(document.documentElement.dataset.palette).toBe("quartz");
    expect(localStorage.getItem(PALETTE_STORAGE_KEY)).toBe("quartz_cool");
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_QUARTZ_LIGHT,
    );

    mm.setDark(true);
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_QUARTZ_DARK,
    );

    // Cross-tab storage sync back to warm default
    localStorage.removeItem(PALETTE_STORAGE_KEY);
    window.dispatchEvent(
      new StorageEvent("storage", {
        key: PALETTE_STORAGE_KEY,
        newValue: null,
      }),
    );
    expect(getThemePalette()).toBe("editorial_warm");
    expect(document.documentElement.dataset.palette).toBe("warm");
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_DARK,
    );

    // Bootstrap script handles quartz_cool in dark & light modes
    const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
      readFileSync(p: string, enc: "utf8"): string;
    };
    const pwaInit = fsMod.readFileSync("public-pwa/theme-init.js", "utf8");
    localStorage.setItem(THEME_STORAGE_KEY, "dark");
    localStorage.setItem(PALETTE_STORAGE_KEY, "quartz_cool");
    new Function(pwaInit)();
    expect(document.documentElement.dataset.palette).toBe("quartz");
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_QUARTZ_DARK,
    );
    localStorage.setItem(THEME_STORAGE_KEY, "light");
    new Function(pwaInit)();
    expect(document.querySelector('meta[name="theme-color"]')?.getAttribute("content")).toBe(
      THEME_COLOR_QUARTZ_LIGHT,
    );

    // PWA Color Tone switching works and stays inline-style-free
    const pwaRoot = document.createElement("div");
    pwaRoot.className = "pwa-shell";
    document.body.appendChild(pwaRoot);
    const pwa = new MobilePwaApp(pwaRoot);
    (pwa as unknown as { render(): void }).render();
    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-theme-trigger"]')!.click();
    pwaRoot.querySelector<HTMLButtonElement>('[data-testid="pwa-palette-opt-quartz_cool"]')!.click();
    expect(document.documentElement.dataset.palette).toBe("quartz");
    for (const el of pwaRoot.querySelectorAll("*")) {
      expect(el.getAttribute("style"), `Unexpected inline style on PWA <${el.tagName}>`).toBeNull();
    }
    pwa.destroy();
    pwaRoot.remove();
  });
});
