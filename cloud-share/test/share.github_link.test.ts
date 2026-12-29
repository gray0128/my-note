import { SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { bytesToB64, sha256Hex } from "../src/types";
import {
  GONE_HTML,
  MYNOTE_GITHUB_URL,
  goneResponse,
  prepareIframeSrcdoc,
  renderViewerShellResponse,
  upgradePublicHtmlForViewer,
} from "../src/viewer";

const PUBLISH_AUTH = {
  authorization: "Bearer test-share-publish-secret-token",
  "content-type": "application/json",
};

const FORBIDDEN_TOKENS = [
  "border-left",
  "border-inline-start",
  "fonts.googleapis.com",
  "fonts.gstatic.com",
  "cdn.jsdelivr.net",
  "unpkg.com",
] as const;

describe("cloud-share GitHub repository link across share surfaces", () => {
  it("renders accessible GitHub link on 410 Gone responses", async () => {
    const resp = goneResponse({});
    expect(resp.status).toBe(410);
    const html = await resp.text();
    expect(html).toBe(GONE_HTML);
    expect(html).toContain(`href="${MYNOTE_GITHUB_URL}"`);
    expect(html).toContain('target="_blank" rel="noopener noreferrer"');
    expect(html).toContain('<svg aria-hidden="true"');
    expect(html).toContain("my-note on GitHub");
    for (const forbidden of FORBIDDEN_TOKENS) {
      expect(html).not.toContain(forbidden);
    }

    const liveGone = await SELF.fetch("https://share.example.test/s/000000000000");
    expect(liveGone.status).toBe(410);
    expect(await liveGone.text()).toContain(`href="${MYNOTE_GITHUB_URL}"`);
  });

  it("renders GitHub links in both unlock card and topbar of the viewer shell with valid SHA-256 CSP", async () => {
    const modes = [
      {
        id: "01JGHSECRET000000000000001",
        body: {
          share_id: "01JGHSECRET000000000000001",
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
        id: "01JGHPWD000000000000000001",
        body: {
          share_id: "01JGHPWD000000000000000001",
          mode: "password",
          has_password: true,
          kdf_salt_b64: bytesToB64(crypto.getRandomValues(new Uint8Array(16))),
          kdf_iterations: 600_000,
          iv_b64: bytesToB64(crypto.getRandomValues(new Uint8Array(12))),
          aad_json: JSON.stringify({ v: 1 }),
          ct_b64: bytesToB64(new TextEncoder().encode("cipher")),
          fetch_auth_sha256_hex: await sha256Hex(crypto.getRandomValues(new Uint8Array(32))),
        },
      },
      {
        id: "01JGHBURN00000000000000001",
        body: {
          share_id: "01JGHBURN00000000000000001",
          mode: "public",
          public_html: "<!DOCTYPE html><html><body><p>burn</p></body></html>",
          max_views: 1,
        },
      },
    ];

    for (const entry of modes) {
      const created = await SELF.fetch("https://share.example.test/v1/shares", {
        method: "POST",
        headers: PUBLISH_AUTH,
        body: JSON.stringify(entry.body),
      });
      expect(created.status).toBe(201);

      const resp = await SELF.fetch(`https://share.example.test/s/${entry.id}`);
      expect(resp.status).toBe(200);
      const csp = resp.headers.get("content-security-policy") ?? "";
      const html = await resp.text();

      const scriptMatch = html.match(/<script>([\s\S]*?)<\/script>/);
      expect(scriptMatch).not.toBeNull();
      const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(scriptMatch![1]));
      expect(csp).toContain(`script-src 'sha256-${bytesToB64(new Uint8Array(digest))}'`);

      expect(html.match(new RegExp(`href="${MYNOTE_GITHUB_URL}"`, "g"))?.length).toBeGreaterThanOrEqual(2);
      expect(html).toContain('target="_blank" rel="noopener noreferrer"');
      expect(html).toContain('aria-label="my-note on GitHub"');
      expect(html).toContain('<svg aria-hidden="true"');
      expect(html).toContain("function patchFooterGithubLink(");
      expect(html).toContain("html = patchFooterGithubLink(html);");
      for (const forbidden of FORBIDDEN_TOKENS) {
        expect(html).not.toContain(forbidden);
      }

      await SELF.fetch(`https://share.example.test/v1/shares/${entry.id}`, {
        method: "DELETE",
        headers: PUBLISH_AUTH,
      });
    }

    const directResp = await renderViewerShellResponse(
      "01JGHDIRECT000000000000001",
      {
        share_id: "01JGHDIRECT000000000000001",
        mode: "secret_link",
        has_password: false,
        kdf_salt_b64: "AAAAAAAAAAAAAAAAAAAAAA==",
        kdf_iterations: 0,
        iv_b64: "AAAAAAAAAAAAAAAA",
        aad_json: '{"v":1}',
        revision: 1,
        expires_at_ms: null,
        max_views: null,
        views: 0,
        consume_endpoint: "/v1/shares/01JGHDIRECT000000000000001/consume",
      },
      {},
    );
    const directHtml = await directResp.text();
    expect(directHtml).toContain(`href="${MYNOTE_GITHUB_URL}"`);
    expect(directHtml).toContain(".gh-label { display: none; }");
  });

  it("idempotently upgrades legacy public HTML and iframe srcdoc snapshots", () => {
    const legacyPublicHtml = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="auto">
<head><meta charset="utf-8"><title>Legacy</title></head>
<body>
  <header class="mn-topbar">
    <div class="mn-brand"><span class="mn-brand-title">Legacy</span></div>
    <div class="mn-actions"><button type="button" id="mn-toggle-theme" class="mn-btn">Theme</button></div>
  </header>
  <main class="mn-layout"><article class="mn-paper">
    <div class="mn-article"><p>Hello</p></div>
    <footer class="mn-footer"><span>Notice</span><span>my-note</span></footer>
  </article></main>
</body></html>`;

    const upgraded = upgradePublicHtmlForViewer(legacyPublicHtml);
    expect(upgraded.match(new RegExp(`href="${MYNOTE_GITHUB_URL}"`, "g"))?.length).toBe(2);
    expect(upgraded).toContain('class="mn-btn mn-gh-link"');
    expect(upgraded).toContain('class="mn-footer-link"');
    expect(upgraded).toContain(".mn-gh-link{");
    expect(upgraded).toContain(".mn-footer-link{");
    expect(upgraded).toContain('target="_blank" rel="noopener noreferrer"');
    expect(upgraded).toContain('<svg aria-hidden="true"');

    // Second pass is strictly idempotent.
    expect(upgradePublicHtmlForViewer(upgraded)).toBe(upgraded);
    // Minimal HTML without header/footer remains untouched.
    expect(upgradePublicHtmlForViewer("<p>minimal</p>")).toBe("<p>minimal</p>");

    // Already-upgraded HTML with styled GitHub links does not get duplicate links or styles.
    const alreadyUpgraded = `<!DOCTYPE html>
<html lang="en"><head><style>.mn-gh-link { text-decoration: none; } .mn-footer-link { color: inherit; }</style></head>
<body>
  <header class="mn-topbar"><div class="mn-actions"><a class="mn-btn mn-gh-link" href="${MYNOTE_GITHUB_URL}" target="_blank" rel="noopener noreferrer">GitHub</a></div></header>
  <footer class="mn-footer"><span>Notice</span><a class="mn-footer-link" href="${MYNOTE_GITHUB_URL}" target="_blank" rel="noopener noreferrer">my-note</a></footer>
</body></html>`;
    expect(upgradePublicHtmlForViewer(alreadyUpgraded)).toBe(alreadyUpgraded);

    // Iframe srcdoc upgrades legacy footer link idempotently.
    const legacyInner = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="light">
<head><meta charset="utf-8"><title>Inner</title></head>
<body><main class="mn-layout"><article class="mn-paper"><footer class="mn-footer"><span>Notice</span><span>my-note</span></footer></article></main></body></html>`;
    const patchedSrcdoc = prepareIframeSrcdoc(legacyInner, "warm", "light", false);
    expect(patchedSrcdoc).toContain(`href="${MYNOTE_GITHUB_URL}"`);
    expect(patchedSrcdoc).toContain('class="mn-footer-link"');
    expect(patchedSrcdoc).toContain(".mn-footer-link{");
    expect(prepareIframeSrcdoc(patchedSrcdoc, "warm", "light", false)).toBe(patchedSrcdoc);
  });
});
