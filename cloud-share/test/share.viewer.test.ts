import { SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { bytesToB64, sha256Hex } from "../src/types";
import {
  buildPublicHtmlCsp,
  prepareIframeSrcdoc,
  TRUSTED_PUBLIC_SCRIPT_HASHES,
} from "../src/viewer";

const PUBLISH_AUTH = {
  authorization: "Bearer test-share-publish-secret-token",
  "content-type": "application/json",
};

describe("cloud-share viewer shell, srcdoc anchor rewriting, and public CSP", () => {
  it("rewrites fragment links to about:srcdoc#, syncs theme, injects legacy CSS, and strips embedded public topbar", () => {
    const legacyInner = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="light">
<head><meta charset="utf-8"><title>Legacy</title></head>
<body>
<header class="mn-topbar"><div class="mn-brand">dup</div></header>
<a href="#section-1">Jump</a>
<a class="toc" href="#一句话-2" target="_blank" rel="noopener noreferrer">CN</a>
<a href="about:srcdoc#already-3">Already</a>
<a href="https://example.com#ext" target="_blank" rel="noopener noreferrer">Ext</a>
<script>alert(1)</script>
</body></html>`;

    const patched = prepareIframeSrcdoc(legacyInner, "quartz", "dark", true);
    expect(patched).not.toContain('class="mn-topbar"');
    expect(patched).not.toContain("<script>");
    expect(patched).toContain('data-palette="quartz"');
    expect(patched).toContain('data-theme="dark"');
    expect(patched).toContain('href="about:srcdoc#section-1"');
    expect(patched).toContain('<a class="toc" href="about:srcdoc#一句话-2">CN</a>');
    expect(patched).toContain('href="about:srcdoc#already-3"');
    expect(patched).toContain(
      '<a href="https://example.com#ext" target="_blank" rel="noopener noreferrer">Ext</a>',
    );
    expect(patched).toContain("scroll-margin-top:24px");

    // Idempotent on second pass (does not duplicate style block or double-prefix about:srcdoc#).
    const twice = prepareIframeSrcdoc(patched, "quartz", "dark", true);
    expect(twice.match(/scroll-margin-top/g)?.length).toBe(1);
    expect(twice).not.toContain("about:srcdoc#about:srcdoc#");
  });

  it("serves public shares (max_views=null) with pinned script-src hashes matching PUBLIC_VIEWER_JS", async () => {
    const shareId = "01JVIEWERPUB00000000000001";
    const createResp = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "POST",
      headers: PUBLISH_AUTH,
      body: JSON.stringify({
        share_id: shareId,
        mode: "public",
        public_html: "<!DOCTYPE html><html><body><p>public ok</p></body></html>",
      }),
    });
    expect(createResp.status).toBe(201);

    const viewResp = await SELF.fetch(`https://share.example.test/s/${shareId}`);
    expect(viewResp.status).toBe(200);
    const csp = viewResp.headers.get("content-security-policy") ?? "";
    expect(csp).toBe(buildPublicHtmlCsp());
    for (const h of TRUSTED_PUBLIC_SCRIPT_HASHES) {
      expect(csp).toContain(`'sha256-${h}'`);
    }
    expect(csp).toContain("frame-ancestors 'none'");
    expect(csp).toContain("base-uri 'none'");
    expect(viewResp.headers.get("x-frame-options")).toBe("DENY");

    await SELF.fetch(`https://share.example.test/v1/shares/${shareId}`, {
      method: "DELETE",
      headers: PUBLISH_AUTH,
    });
  });

  it("emits viewer shell whose inline script SHA-256 matches HTTP CSP verbatim with full controls", async () => {
    const cases = [
      {
        id: "01JVIEWERSEC00000000000001",
        body: {
          share_id: "01JVIEWERSEC00000000000001",
          mode: "secret_link",
          has_password: false,
          kdf_salt_b64: bytesToB64(crypto.getRandomValues(new Uint8Array(16))),
          kdf_iterations: 0,
          iv_b64: bytesToB64(crypto.getRandomValues(new Uint8Array(12))),
          aad_json: JSON.stringify({ v: 1 }),
          ct_b64: bytesToB64(new TextEncoder().encode("cipher")),
          fetch_auth_sha256_hex: await sha256Hex(crypto.getRandomValues(new Uint8Array(32))),
        },
      },
      {
        id: "01JVIEWERBURN0000000000001",
        body: {
          share_id: "01JVIEWERBURN0000000000001",
          mode: "public",
          public_html: "<!DOCTYPE html><html><body><p>burn</p></body></html>",
          max_views: 1,
        },
      },
    ];

    for (const c of cases) {
      const created = await SELF.fetch("https://share.example.test/v1/shares", {
        method: "POST",
        headers: PUBLISH_AUTH,
        body: JSON.stringify(c.body),
      });
      expect(created.status).toBe(201);

      const resp = await SELF.fetch(`https://share.example.test/s/${c.id}`);
      expect(resp.status).toBe(200);
      const csp = resp.headers.get("content-security-policy") ?? "";
      const html = await resp.text();

      const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
      expect(scriptMatch).not.toBeNull();
      const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(scriptMatch![1]));
      const actualHash = bytesToB64(new Uint8Array(digest));
      expect(csp).toContain(`script-src 'sha256-${actualHash}'`);
      expect(html).toContain('meta name="color-scheme" content="light dark"');
      expect(html).toContain('id="mn-toggle-palette"');
      expect(html).toContain('id="mn-toggle-theme"');
      expect(html).toContain('id="mn-download-md"');
      expect(html).toContain('id="mn-copy-md"');
      expect(html).toContain("about:srcdoc#");
      expect(html).not.toContain("border-left");
      expect(html).not.toContain("border-inline-start");

      await SELF.fetch(`https://share.example.test/v1/shares/${c.id}`, {
        method: "DELETE",
        headers: PUBLISH_AUTH,
      });
    }
  });
});
