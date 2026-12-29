import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { MobilePwaApp } from "../src/pwa/pwaApp";
import { formatShortBlockId } from "../src/pwa/blockActions";
import { setLocale } from "../src/i18n";

const ULID_STD = "01JDF8Z9X4K7M2N5P8Q1R3S6T9";
const ULID_LOCKED = "01JDF8Z9X4K7M2N5P8Q1R3S6TB";
const FORBIDDEN_EMOJIS = ["🔒", "🔓", "⚡", "⚠", "🖼"];

describe("Mobile PWA Copy Block Unique ID", () => {
  const origClipboard = navigator.clipboard;

  beforeEach(() => {
    setLocale("en");
    document.body.innerHTML = "";
  });

  afterEach(() => {
    Object.defineProperty(navigator, "clipboard", { value: origClipboard, configurable: true });
    vi.restoreAllMocks();
    setLocale("en");
  });

  it("formats long ULIDs concisely and keeps short IDs unchanged", () => {
    expect(formatShortBlockId(ULID_STD)).toBe("01JDF8Z9…S6T9");
    expect(formatShortBlockId("12345678901234")).toBe("12345678901234");
    expect(formatShortBlockId("blk-1")).toBe("blk-1");
  });

  it("renders copy-id on both standard and locked cards, writes full ULID, emits zero inline styles or emojis", async () => {
    const writeText = vi.fn(async (_text: string) => {});
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });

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
      render(): void;
    };

    internals.creds = {
      device_id: "dev_iphone01",
      device_token: "tok",
      sync_url: "https://sync.example.com",
      smks: [],
    };
    internals.buffers = [
      { id: "01BUF_M", name: "mobile", position: "a0", state: "active", updated_at_ms: 1000 },
    ];
    internals.activeBufferId = "01BUF_M";
    internals.blocks = [
      {
        id: ULID_STD,
        buffer_id: "01BUF_M",
        position: "a0",
        lang: "markdown",
        public_hint: null,
        state: "active",
        is_locked: false,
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
            is_locked: false,
            key_id: null,
            content: "# Hello\n\nBody text",
            mnb1_b64: null,
            mnw1_b64: null,
            body_state: "plaintext",
          },
        ],
      },
      {
        id: ULID_LOCKED,
        buffer_id: "01BUF_M",
        position: "a1",
        lang: "text",
        public_hint: "Prod Token",
        state: "active",
        is_locked: true,
        has_unlocked_concurrent_version: false,
        display_op_id: "01OP_2",
        updated_at_ms: 1001,
        versions: [
          {
            op_id: "01OP_2",
            hlc: "000000000001001-00000-dev_mac",
            device_id: "dev_mac",
            actor: "human",
            is_display: true,
            is_locked: true,
            key_id: "01KEY_2",
            content: null,
            mnb1_b64: "AAA",
            mnw1_b64: "BBB",
            body_state: "locked",
          },
        ],
      },
    ];
    internals.render();

    const stdBtn = pwaRoot.querySelector<HTMLButtonElement>(`[data-testid="copy-id-${ULID_STD}"]`);
    const lockedBtn = pwaRoot.querySelector<HTMLButtonElement>(`[data-testid="copy-id-${ULID_LOCKED}"]`);
    expect(stdBtn).not.toBeNull();
    expect(lockedBtn).not.toBeNull();
    expect(stdBtn?.textContent).toBe("ID");
    expect(lockedBtn?.textContent).toBe("ID");

    stdBtn!.click();
    await Promise.resolve();
    expect(writeText).toHaveBeenCalledWith(ULID_STD);
    expect(pwaRoot.querySelector(".toast")?.textContent).toContain("Copied block ID: 01JDF8Z9…S6T9");

    setLocale("zh-CN");
    const lockedBtnZh = pwaRoot.querySelector<HTMLButtonElement>(`[data-testid="copy-id-${ULID_LOCKED}"]`);
    expect(lockedBtnZh?.getAttribute("aria-label")).toBe("复制块 ID");
    lockedBtnZh!.click();
    await Promise.resolve();
    expect(writeText).toHaveBeenCalledWith(ULID_LOCKED);
    expect(pwaRoot.querySelector(".toast")?.textContent).toContain("已复制块 ID：01JDF8Z9…S6TB");

    for (const el of pwaRoot.querySelectorAll("*")) {
      expect(el.getAttribute("style"), `Unexpected inline style on <${el.tagName}>`).toBeNull();
    }
    const text = pwaRoot.textContent ?? "";
    for (const emoji of FORBIDDEN_EMOJIS) {
      expect(text).not.toContain(emoji);
    }

    pwa.destroy();
    pwaRoot.remove();
  });
});
