import { afterEach, describe, expect, it } from "vitest";
import { formatClipBytes } from "../src/clipUtils";
import { setLocale, t } from "../src/i18n";

async function readText(relPath: string): Promise<string> {
  const fsMod = (await import(/* @vite-ignore */ "node:" + "fs")) as {
    readFileSync(p: string, enc: string): string;
  };
  return fsMod.readFileSync(relPath, "utf8");
}

function extractCssBlock(css: string, selectorStart: string): string {
  const idx = css.indexOf(selectorStart);
  if (idx < 0) return "";
  const open = css.indexOf("{", idx);
  if (open < 0) return "";
  const close = css.indexOf("}", open);
  return close < 0 ? "" : css.slice(open + 1, close);
}

function extractCssBlockLast(css: string, selectorStart: string): string {
  const idx = css.lastIndexOf(selectorStart);
  if (idx < 0) return "";
  const open = css.indexOf("{", idx);
  if (open < 0) return "";
  const close = css.indexOf("}", open);
  return close < 0 ? "" : css.slice(open + 1, close);
}

describe("Web & Mobile PWA typography contracts", () => {
  afterEach(() => {
    setLocale("en");
  });

  it("enforces PWA CSS typography, token validity, equal-border blockquote, measure, and tabular numbers", async () => {
    const pwaCss = await readText("src/pwa/pwa.css");
    const tokensCss = await readText("src/tokens.css");

    // Zero undefined var(--text-sec) references in PWA CSS
    expect(pwaCss).not.toMatch(/var\(--text-sec\)/);
    expect(pwaCss).toContain("color: var(--text-secondary);");

    // Equal-sided blockquote border without thick left accent bar
    const quoteBlock = extractCssBlock(pwaCss, ".md-preview blockquote {");
    expect(quoteBlock).not.toBe("");
    expect(quoteBlock).toContain("border: 1px solid var(--border);");
    expect(quoteBlock).toContain("border-radius: var(--radius-md);");
    expect(quoteBlock).toContain("padding: 10px 14px;");
    expect(quoteBlock).not.toContain("border-inline-start");
    expect(quoteBlock).not.toContain("border-left");
    expect(pwaCss).toContain(".md-preview blockquote > :first-child");
    expect(pwaCss).toContain(".md-preview blockquote > :last-child");

    // Measure, CJK autospace, hanging punctuation, and code opt-out
    expect(pwaCss).toContain("text-autospace: normal;");
    expect(pwaCss).toContain("text-autospace: no-autospace;");
    expect(pwaCss).toContain("max-width: min(100%, 40ic);");
    expect(extractCssBlock(pwaCss, ".md-preview > :is(h1, h2, h3, h4, h5, h6) {")).toContain(
      "max-width: min(100%, 40rem);",
    );
    expect(pwaCss).toContain("font-kerning: normal;");
    expect(pwaCss).toContain("line-break: strict;");
    expect(pwaCss).toContain("hanging-punctuation: first allow-end last;");

    // Heading scale, margin collapse fix, and micro-text floor
    expect(extractCssBlock(pwaCss, ".md-preview p {")).toContain("margin: 0 0 0.75em;");
    expect(extractCssBlock(pwaCss, ".md-preview h1 {")).toContain("font-size: 1.4em;");
    expect(extractCssBlock(pwaCss, ".md-preview h2 {")).toContain("font-size: 1.2em;");
    expect(extractCssBlock(pwaCss, ".md-preview h3 {")).toContain("font-size: 1.07em;");
    expect(extractCssBlockLast(pwaCss, ".md-preview h4,")).toContain("font-size: 1em;");
    expect(extractCssBlockLast(pwaCss, ".md-preview h4,")).toContain("line-height: 1.4;");
    expect(extractCssBlock(pwaCss, ".ro-pill {")).toContain("font-size: 11px;");
    expect(extractCssBlock(pwaCss, ".ro-pill {")).toContain("letter-spacing: 0.07em;");
    expect(extractCssBlock(pwaCss, ".md-fm-pill-mono {")).toContain("font-size: 11px;");
    expect(extractCssBlock(pwaCss, ".md-fm-pill-true {")).toContain("font-size: 11px;");
    expect(extractCssBlock(pwaCss, ".md-fm-pill-false {")).toContain("font-size: 11px;");

    // Code tab-size & tabular numerals
    expect(extractCssBlock(pwaCss, ".ro-pre {")).toContain("tab-size: 2;");
    const tableBlock = extractCssBlock(pwaCss, ".md-preview table {");
    expect(tableBlock).toContain("font-variant-numeric: tabular-nums;");
    expect(tableBlock).toContain("line-height: 1.48;");
    expect(extractCssBlockLast(pwaCss, ".md-preview ol {")).toContain("font-variant-numeric: tabular-nums;");
    expect(extractCssBlock(pwaCss, ".pwa-clip-list-bar {")).toContain("font-variant-numeric: tabular-nums;");

    // Shared tokens.css kerning/autospace & submenu descender clearance
    expect(tokensCss).toContain("font-kerning: normal;");
    expect(tokensCss).toContain("text-autospace: normal;");
    expect(tokensCss).toContain("text-autospace: no-autospace;");
    expect(tokensCss).not.toContain("text-rendering: optimizeLegibility");
    expect(extractCssBlock(tokensCss, ".block-plugins-submenu .menu-group-label {")).toContain(
      "line-height: 1.45;",
    );
    expect(extractCssBlock(tokensCss, ".menu-item > .menu-item-label {")).toContain("line-height: 1.45;");
  });

  it("binds numbers and size units with non-breaking spaces in formatClipBytes and i18n copy", () => {
    expect(formatClipBytes(0)).toBe("0\u00A0B");
    expect(formatClipBytes(512)).toBe("512\u00A0B");
    expect(formatClipBytes(1536)).toBe("1.5\u00A0KiB");
    expect(formatClipBytes(2.5 * 1024 * 1024)).toBe("2.50\u00A0MiB");
    expect(formatClipBytes(5 * 1024 * 1024 * 1024)).toBe("5.00\u00A0GiB");

    const unitKeys = [
      "md.piclistTooLarge",
      "clip.pickImageTitle",
      "clip.errTooLarge",
      "clip.errEphemeralTooLarge",
      "clip.quotaFull",
    ] as const;

    for (const locale of ["en", "zh-CN"] as const) {
      setLocale(locale);
      for (const key of unitKeys) {
        const msg = t(key);
        expect(msg, `${locale}:${key} must use NBSP before size unit`).toMatch(/\d\u00A0(?:KiB|MiB|GiB)/);
        expect(msg, `${locale}:${key} must not have breakable space before size unit`).not.toMatch(
          /\d (?:KiB|MiB|GiB)/,
        );
      }
    }
  });
});
