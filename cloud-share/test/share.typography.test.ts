import { describe, expect, it } from "vitest";
import { GONE_HTML, goneResponse, renderViewerShellResponse } from "../src/viewer";

const CJK_SANS_TOKENS = [
  '"PingFang SC"',
  '"Hiragino Sans GB"',
  '"Noto Sans SC"',
  '"Microsoft YaHei"',
  "system-ui",
] as const;

const MONO_TOKENS = ['"SF Mono"', '"JetBrains Mono"', '"Noto Sans Mono CJK SC"'] as const;

const RENDERING_PARITY_TOKENS = [
  "-webkit-font-smoothing: antialiased;",
  "-moz-osx-font-smoothing: grayscale;",
  "font-kerning: normal;",
  "text-autospace: normal;",
  "text-wrap: balance;",
  "text-wrap: pretty;",
] as const;

const FORBIDDEN_TOKENS = [
  "border-left",
  "border-inline-start",
  "fonts.googleapis.com",
  "fonts.gstatic.com",
  "cdn.jsdelivr.net",
  "unpkg.com",
] as const;

describe("cloud-share viewer shell and 410 Gone typography parity", () => {
  it("keeps offline CJK font stacks, macOS smoothing parity, and clean wrapping on the viewer shell", async () => {
    const resp = await renderViewerShellResponse(
      "01JTYPOTEST00000000000001",
      {
        share_id: "01JTYPOTEST00000000000001",
        mode: "password",
        has_password: true,
        kdf_salt_b64: "AAAAAAAAAAAAAAAAAAAAAA==",
        kdf_iterations: 600_000,
        iv_b64: "AAAAAAAAAAAAAAAA",
        aad_json: '{"v":1}',
        revision: 1,
        expires_at_ms: null,
        max_views: 5,
        views: 0,
        consume_endpoint: "/v1/shares/01JTYPOTEST00000000000001/consume",
      },
      {},
    );
    expect(resp.status).toBe(200);
    const html = await resp.text();

    for (const token of [...CJK_SANS_TOKENS, ...MONO_TOKENS, ...RENDERING_PARITY_TOKENS]) {
      expect(html).toContain(token);
    }

    expect(html).toContain("font-family: inherit; font-size: 13.5px; text-autospace: no-autospace;");
    expect(html).toMatch(/@media\s*\(max-width:\s*640px\)\s*\{[\s\S]*input\s*\{\s*font-size:\s*16px;\s*\}/);
    expect(html).toMatch(/\.brand-title\s*\{[^}]*line-height:\s*1\.4;/);

    for (const forbidden of FORBIDDEN_TOKENS) {
      expect(html).not.toContain(forbidden);
    }
  });

  it("keeps offline CJK font stacks, macOS smoothing parity, and clean wrapping on the 410 Gone page", async () => {
    const resp = goneResponse({});
    expect(resp.status).toBe(410);
    const html = await resp.text();
    expect(html).toBe(GONE_HTML);

    for (const token of [...CJK_SANS_TOKENS, ...MONO_TOKENS, ...RENDERING_PARITY_TOKENS]) {
      expect(html).toContain(token);
    }

    for (const forbidden of FORBIDDEN_TOKENS) {
      expect(html).not.toContain(forbidden);
    }
  });
});
