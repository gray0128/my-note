import { describe, it, expect, beforeEach, afterEach } from "vitest";
import {
  renderSafeMarkdown,
  mountMarkdownPreview,
  toggleMarkdownTaskCheckbox,
} from "../src/render/markdown";

const ROUTINE_MD = [
  "---",
  "schema: ahub-routine/v1",
  "name: remind-notify-shaogang-backend-p1-1",
  "enabled: true",
  'cron: "0 9 21 12 *"',
  "timezone: Asia/Shanghai",
  "policy: read_only",
  "delivery_mode: thread",
  "target_channel_id: 15798299992152498187",
  "silent_if_noop: false",
  "respect_quiet_hours: false",
  "missed_policy: catch_up_once",
  "---",
  "提醒用户今天早上通知同事：",
  "",
  "- [ ] 同步清单状态",
].join("\n");

describe("YAML frontmatter metadata preview", () => {
  let host: HTMLDivElement;

  beforeEach(() => {
    host = document.createElement("div");
    document.body.appendChild(host);
  });

  afterEach(() => {
    host.remove();
  });

  it("renders YAML frontmatter as semantic description list instead of Setext heading", () => {
    const res = renderSafeMarkdown(ROUTINE_MD);
    expect(res.html).toContain('class="md-frontmatter"');
    expect(res.html).toContain("<dl");
    expect(res.html).not.toContain("<h2");
    expect(res.html).not.toContain("<hr");
    expect(res.html).toContain("15798299992152498187");
    expect(res.html).toContain("0 9 21 12 *");
    expect(res.html).toContain("md-fm-bool-true");
    expect(res.html).toContain("md-fm-bool-false");
  });

  it("escapes XSS payloads in frontmatter keys, values, and URLs", () => {
    const evil = [
      "---",
      'title: "<script>alert(1)</script><img src=x onerror=alert(2)>"',
      "bad_link: javascript:alert(3)",
      "good_link: https://example.com/docs#sec",
      "---",
      "Body",
    ].join("\n");

    const res = renderSafeMarkdown(evil);
    expect(res.html).not.toMatch(/<script\b/i);
    expect(res.html).not.toMatch(/<img\b/i);
    expect(res.html).not.toContain('href="javascript:');
    expect(res.html).toContain('href="https://example.com/docs#sec"');
    expect(res.html).toContain('rel="noopener noreferrer"');

    const mounted = mountMarkdownPreview(host, evil, { readOnly: true });
    expect(host.querySelectorAll("script, img").length).toBe(0);
    for (const el of Array.from(host.querySelectorAll("*"))) {
      for (const attr of Array.from(el.attributes)) {
        expect(attr.name.toLowerCase().startsWith("on")).toBe(false);
        expect(attr.name.toLowerCase()).not.toBe("style");
      }
    }
    mounted.destroy();
  });

  it("leaves ordinary horizontal rules and non-YAML prose untouched", () => {
    const hrDoc = "---\nJust a regular paragraph\n---\n";
    const res = renderSafeMarkdown(hrDoc);
    expect(res.html).not.toContain("md-frontmatter");
    expect(res.html).toContain("<hr");
  });

  it("defaults >4 fields with body to collapsed and toggles cleanly without polluting clean copy", () => {
    const mounted = mountMarkdownPreview(host, ROUTINE_MD, { readOnly: true });
    const fm = host.querySelector(".md-frontmatter")!;
    const btn = host.querySelector(".md-fm-toggle") as HTMLButtonElement;
    expect(fm.classList.contains("md-frontmatter-collapsed")).toBe(true);
    expect(btn.getAttribute("aria-expanded")).toBe("false");
    expect(btn.textContent).toContain("remind-notify-shaogang-backend-p1-1");
    expect(btn.textContent).toContain("enabled: true");

    btn.click();
    expect(fm.classList.contains("md-frontmatter-collapsed")).toBe(false);
    expect(btn.getAttribute("aria-expanded")).toBe("true");

    const payload = mounted.getCleanCopyPayload();
    expect(payload.html).not.toContain("md-fm-toggle");
    expect(payload.html).not.toContain("<button");
    expect(payload.text).toContain("schema: ahub-routine/v1");
    expect(payload.text).toContain("target_channel_id: 15798299992152498187");
    expect(payload.text).toContain("提醒用户今天早上通知同事");

    mounted.destroy();
  });

  it("defaults short frontmatter (<=4 fields) and frontmatter-only blocks to expanded", () => {
    const shortMd = "---\ntitle: Note\ndate: 2026-12-24\n---\nBody";
    const m1 = mountMarkdownPreview(host, shortMd, { readOnly: true });
    expect(host.querySelector(".md-frontmatter")!.classList.contains("md-frontmatter-collapsed")).toBe(false);
    expect(host.querySelector(".md-fm-toggle")!.getAttribute("aria-expanded")).toBe("true");
    m1.destroy();

    const fmOnly = "---\na: 1\nb: 2\nc: 3\nd: 4\ne: 5\n---\n";
    const m2 = mountMarkdownPreview(host, fmOnly, { readOnly: true });
    expect(host.querySelector(".md-frontmatter")!.classList.contains("md-frontmatter-collapsed")).toBe(false);
    expect(host.querySelector(".md-fm-toggle")!.getAttribute("aria-expanded")).toBe("true");
    m2.destroy();
  });

  it("skips leading frontmatter when toggling task checkboxes", () => {
    const withFakeTaskInFm = [
      "---",
      "notes: |-",
      "  - [ ] fake task inside yaml",
      "---",
      "- [ ] real task",
    ].join("\n");
    const toggled = toggleMarkdownTaskCheckbox(withFakeTaskInFm, 0);
    expect(toggled).toContain("  - [ ] fake task inside yaml");
    expect(toggled).toContain("- [x] real task");
  });
});
