import { describe, it, expect, beforeEach, vi } from "vitest";
import { MobilePwaApp } from "../src/pwa/pwaApp";
import type { BlockDto, BufferDto } from "../src/types";

describe("M3 Mobile Read-Only PWA", () => {
  it("M3 Mobile Read-Only PWA: Markdown & Mermaid default to Preview, toggle to Source, disabled checkboxes, external img blocked, and SEC-08 wipe on hide", async () => {
    const pwaRoot = document.createElement("div");
    pwaRoot.className = "pwa-shell";
    document.body.appendChild(pwaRoot);

    const pwa = new MobilePwaApp(pwaRoot);
    const internals = pwa as unknown as {
      creds: { device_id: string; device_token: string; sync_url: string; smks: Array<{ smk_kid: string; smk_b64: string }> };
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
      activeBufferId: string;
      vaultSession: { isLocked(): boolean; lockAndZeroize(): void; free(): void } | null;
      unlockedPlaintext: Map<string, Map<string, string>>;
      render(): void;
    };

    const mdId = "01PWA_MD_1";
    const mmdId = "01PWA_MMD_1";
    const lockedMdId = "01PWA_T2_MD_1";
    internals.creds = {
      device_id: "dev_iphone000001",
      device_token: "tok",
      sync_url: "https://sync.example.com",
      smks: [],
    };
    internals.buffers = [{ id: "01BUF1", name: "mobile", position: "a0", state: "active", updated_at_ms: 1000 }];
    internals.activeBufferId = "01BUF1";
    internals.blocks = [
      {
        id: mdId,
        buffer_id: "01BUF1",
        position: "a0",
        lang: "markdown",
        public_hint: null,
        state: "active",
        is_locked: false,
        has_unlocked_concurrent_version: false,
        display_op_id: "01OP_MD",
        updated_at_ms: 1000,
        versions: [
          {
            op_id: "01OP_MD",
            hlc: "000000000001000-00000-dev_mac",
            device_id: "dev_mac",
            actor: "human",
            is_display: true,
            is_locked: false,
            key_id: "01K1",
            content: "# Mobile Read\n\n- [ ] readonly task\n- [x] done task\n\n![track](https://evil.example/track.gif)\n",
            mnb1_b64: null,
            mnw1_b64: null,
            body_state: "ok",
          },
        ],
      },
      {
        id: mmdId,
        buffer_id: "01BUF1",
        position: "b0",
        lang: "mermaid",
        public_hint: null,
        state: "active",
        is_locked: false,
        has_unlocked_concurrent_version: false,
        display_op_id: "01OP_MMD",
        updated_at_ms: 1000,
        versions: [
          {
            op_id: "01OP_MMD",
            hlc: "000000000002000-00000-dev_mac",
            device_id: "dev_mac",
            actor: "human",
            is_display: true,
            is_locked: false,
            key_id: "01K2",
            content: "flowchart LR\n  Phone[iPhone] --> Safe[SVG]",
            mnb1_b64: null,
            mnw1_b64: null,
            body_state: "ok",
          },
        ],
      },
      {
        id: lockedMdId,
        buffer_id: "01BUF1",
        position: "c0",
        lang: "markdown",
        public_hint: "Vault MD",
        state: "active",
        is_locked: true,
        has_unlocked_concurrent_version: false,
        display_op_id: "01OP_T2",
        updated_at_ms: 1000,
        versions: [
          {
            op_id: "01OP_T2",
            hlc: "000000000003000-00000-dev_mac",
            device_id: "dev_mac",
            actor: "human",
            is_display: true,
            is_locked: true,
            key_id: "01K3",
            content: null,
            mnb1_b64: "AAA",
            mnw1_b64: "BBB",
            body_state: "locked",
          },
        ],
      },
    ];
    let fakeLocked = false;
    internals.vaultSession = {
      isLocked: () => fakeLocked,
      lockAndZeroize: () => {
        fakeLocked = true;
      },
      free: () => {},
    };
    internals.unlockedPlaintext.set(lockedMdId, new Map([["01OP_T2", "# Vault Secret\n\nPWA_TIER2_SECRET_BODY"]]));
    internals.render();
    await new Promise((r) => setTimeout(r, 80));

    // Markdown & Mermaid default to Preview mode
    const mdCard = pwaRoot.querySelector<HTMLElement>(`[data-block-id="${mdId}"]`)!;
    expect(mdCard.dataset.viewMode).toBe("preview");
    expect(mdCard.querySelector(".md-preview h1")?.textContent).toBe("Mobile Read");
    expect(mdCard.querySelectorAll("img").length).toBe(0);
    expect(mdCard.querySelectorAll("textarea, [contenteditable]").length).toBe(0);
    expect(mdCard.querySelector(`[data-testid="pwa-copy-rich-${mdId}"]`)).not.toBeNull();
    const pwaBoxes = Array.from(mdCard.querySelectorAll<HTMLInputElement>('input[type="checkbox"]'));
    expect(pwaBoxes.length).toBe(2);
    expect(pwaBoxes.every((cb) => cb.disabled)).toBe(true);

    const mmdCard = pwaRoot.querySelector<HTMLElement>(`[data-block-id="${mmdId}"]`)!;
    expect(mmdCard.dataset.viewMode).toBe("preview");
    const pwaSvg = mmdCard.querySelector(".diagram-viewport svg");
    expect(pwaSvg).not.toBeNull();
    expect(pwaSvg?.getAttribute("style")).toBeNull();
    expect(mmdCard.querySelector(".diagram-viewport")?.textContent).toContain("iPhone");

    // Toggle Markdown block from Preview -> Source -> Preview
    const toggleBtn = mdCard.querySelector<HTMLButtonElement>(`[data-testid="pwa-toggle-mode-${mdId}"]`)!;
    expect(toggleBtn.textContent).toBe("Source");
    toggleBtn.click();
    const mdCardSource = pwaRoot.querySelector<HTMLElement>(`[data-block-id="${mdId}"]`)!;
    expect(mdCardSource.dataset.viewMode).toBe("source");
    expect(mdCardSource.querySelector(".ro-pre")?.textContent).toContain("# Mobile Read");
    expect(mdCardSource.querySelector<HTMLButtonElement>(`[data-testid="pwa-toggle-mode-${mdId}"]`)?.textContent).toBe("Preview");

    // SEC-08: Unlocked Tier 2 Markdown preview is wiped immediately on visibilitychange: hidden
    expect(pwaRoot.textContent).toContain("PWA_TIER2_SECRET_BODY");
    Object.defineProperty(document, "visibilityState", { value: "hidden", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(pwaRoot.textContent).not.toContain("PWA_TIER2_SECRET_BODY");
    expect(pwaRoot.querySelector(`[data-block-id="${lockedMdId}"] .ro-locked-body`)).not.toBeNull();
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });

    pwa.destroy();
    pwaRoot.remove();
  });

});
