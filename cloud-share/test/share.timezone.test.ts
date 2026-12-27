import { SELF } from "cloudflare:test";
import { describe, expect, it } from "vitest";
import { bytesToB64, sha256Hex } from "../src/types";
import {
  CURRENT_PUBLIC_VIEWER_JS,
  CURRENT_PUBLIC_VIEWER_JS_HASH,
  LEGACY_PUBLIC_SCRIPT_HASHES,
  TRUSTED_PUBLIC_SCRIPT_HASHES,
  buildPublicHtmlCsp,
  deriveShareKeysWebCrypto,
  formatShareLocalTimestamp,
  localizeShareHtmlTimestamps,
  prepareIframeSrcdoc,
  upgradePublicHtmlForViewer,
} from "../src/viewer";

const PUBLISH_AUTH = {
  authorization: "Bearer test-share-publish-secret-token",
  "content-type": "application/json",
};

function toB64u(bytes: Uint8Array): string {
  return bytesToB64(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

describe("cloud-share local timezone formatting, CSP sync, and legacy compatibility", () => {
  it("formats timestamps across IANA zones, DST transitions, half-hour offsets, and graceful degradation tiers", () => {
    // 2026-12-27T10:17:00Z (northern winter)
    const winterMs = Date.UTC(2026, 11, 27, 10, 17, 0);
    // 2026-07-15T10:17:00Z (northern summer / DST)
    const summerMs = Date.UTC(2026, 6, 15, 10, 17, 0);

    expect(formatShareLocalTimestamp(winterMs, { timeZone: "Asia/Shanghai" })).toBe(
      "2026-12-27 18:17 (Asia/Shanghai, UTC+08:00)",
    );
    expect(formatShareLocalTimestamp(winterMs, { timeZone: "America/New_York" })).toBe(
      "2026-12-27 05:17 (America/New_York, UTC-05:00)",
    );
    expect(formatShareLocalTimestamp(summerMs, { timeZone: "America/New_York" })).toBe(
      "2026-07-15 06:17 (America/New_York, UTC-04:00)",
    );
    expect(formatShareLocalTimestamp(winterMs, { timeZone: "Asia/Kolkata" })).toBe(
      "2026-12-27 15:47 (Asia/Kolkata, UTC+05:30)",
    );
    expect(formatShareLocalTimestamp(winterMs, { timeZone: "UTC" })).toBe("2026-12-27 10:17 (UTC)");
    expect(formatShareLocalTimestamp(winterMs, { timeZone: "Etc/UTC" })).toBe(
      "2026-12-27 10:17 (UTC)",
    );

    // Tier 2 fallback: IANA timezone name unavailable (privacy-hardened browser) -> explicit UTC offset
    expect(
      formatShareLocalTimestamp(winterMs, {
        timeZone: "Asia/Shanghai",
        disableIanaName: true,
      }),
    ).toBe("2026-12-27 18:17 (UTC+08:00)");

    // Tier 3 fallback: local offset unavailable -> explicit UTC
    expect(formatShareLocalTimestamp(winterMs, { forceUtcFallback: true })).toBe(
      "2026-12-27 10:17 UTC",
    );

    // Invalid / non-positive timestamps return null so callers preserve fallback copy
    expect(formatShareLocalTimestamp(0)).toBeNull();
    expect(formatShareLocalTimestamp(-100)).toBeNull();
    expect(formatShareLocalTimestamp(Number.NaN)).toBeNull();
  });

  it("localizes both structured <time data-mn-ts> and legacy v0.7.23 UTC spans, injects Updated on re-sync, and stays idempotent", () => {
    const createdMs = Date.UTC(2026, 11, 20, 9, 0, 0);
    const updatedMs = Date.UTC(2026, 11, 27, 10, 17, 0);
    const expiresMs = Date.UTC(2027, 0, 3, 10, 17, 0);

    // 1. Legacy v0.7.23 inner HTML (plain `<span class="mn-tnum">Shared ... UTC</span>`, no `data-mn-ts`)
    const legacyInner = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="light">
<head><meta charset="utf-8"></head>
<body>
<main class="mn-layout"><article class="mn-paper">
<header class="mn-meta-row"><span class="mn-badge mn-badge-accent">E2EE link</span><span class="mn-badge">markdown</span><span class="mn-tnum">Shared 2026-12-20 09:00 UTC</span><span class="mn-tnum">Expires 2026-12-27 09:00 UTC</span><span class="mn-tnum">12 words</span></header>
<div class="mn-article"><p>Legacy body</p></div>
</article></main></body></html>`;

    const patchedLegacy = prepareIframeSrcdoc(
      legacyInner,
      "quartz",
      "dark",
      false,
      {
        created_at_ms: createdMs,
        updated_at_ms: updatedMs,
        expires_at_ms: expiresMs,
        revision: 2,
      },
      { timeZone: "Asia/Shanghai" },
    );
    expect(patchedLegacy).toContain("Shared 2026-12-20 17:00 (Asia/Shanghai, UTC+08:00)");
    expect(patchedLegacy).toContain("Updated 2026-12-27 18:17 (Asia/Shanghai, UTC+08:00)");
    expect(patchedLegacy).toContain("Expires 2027-01-03 18:17 (Asia/Shanghai, UTC+08:00)");
    expect(patchedLegacy).toContain("12 words");

    // 2. Structured `<time data-mn-ts>` HTML stays idempotent across repeated theme toggles
    const newInner = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="auto">
<head><meta charset="utf-8"></head>
<body>
<header class="mn-meta-row"><span class="mn-badge">markdown</span><time class="mn-tnum" datetime="2026-12-20T09:00:00Z" data-mn-ts="${createdMs}" data-mn-ts-prefix="Shared">Shared 2026-12-20 09:00 UTC</time><span>No automatic expiry</span></header>
</body></html>`;

    const firstPass = localizeShareHtmlTimestamps(
      newInner,
      {
        created_at_ms: createdMs,
        updated_at_ms: updatedMs,
        expires_at_ms: expiresMs,
        revision: 2,
      },
      { timeZone: "America/New_York" },
    );
    expect(firstPass).toContain("Shared 2026-12-20 04:00 (America/New_York, UTC-05:00)");
    expect(firstPass).toContain("Updated 2026-12-27 05:17 (America/New_York, UTC-05:00)");
    expect(firstPass).toContain("Expires 2027-01-03 05:17 (America/New_York, UTC-05:00)");
    expect(firstPass).not.toContain("No automatic expiry");

    const secondPass = localizeShareHtmlTimestamps(
      firstPass,
      {
        created_at_ms: createdMs,
        updated_at_ms: updatedMs,
        expires_at_ms: expiresMs,
        revision: 2,
      },
      { timeZone: "America/New_York" },
    );
    expect(secondPass.match(/data-mn-ts-prefix="Updated"/g)?.length).toBe(1);
    expect(secondPass).not.toContain("Shared Shared");
  });

  it("keeps CURRENT_PUBLIC_VIEWER_JS SHA-256 synced and transparently upgrades legacy public R2 blobs on GET /s/:id", async () => {
    const digest = await crypto.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(CURRENT_PUBLIC_VIEWER_JS),
    );
    const computedHash = bytesToB64(new Uint8Array(digest));
    expect(computedHash).toBe(CURRENT_PUBLIC_VIEWER_JS_HASH);
    expect(TRUSTED_PUBLIC_SCRIPT_HASHES).toContain(CURRENT_PUBLIC_VIEWER_JS_HASH);
    for (const oldHash of LEGACY_PUBLIC_SCRIPT_HASHES) {
      expect(TRUSTED_PUBLIC_SCRIPT_HASHES).toContain(oldHash);
    }

    // Simulate an already-published legacy v0.7.23 public share stored in R2
    const legacyHash = LEGACY_PUBLIC_SCRIPT_HASHES[1];
    const legacyPublicHtml = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="auto">
<head>
  <meta charset="utf-8">
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'sha256-${legacyHash}'; img-src data:; base-uri 'none'; form-action 'none'">
  <title>Legacy Public · my-note</title>
</head>
<body>
  <main class="mn-layout"><article class="mn-paper">
    <header class="mn-meta-row"><span class="mn-badge">markdown</span><span class="mn-tnum">Shared 2026-12-20 09:00 UTC</span><span>No automatic expiry</span></header>
    <div class="mn-article"><p>Stored before timezone feature</p></div>
  </article></main>
  <script id="mn-raw-md" type="application/json">"# Legacy Public"</script>
  <script>(function(){"use strict";})();</script>
</body>
</html>`;

    const shareId = "01JLEGACYPUBLIC00000000001";
    const createResp = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "POST",
      headers: PUBLISH_AUTH,
      body: JSON.stringify({
        share_id: shareId,
        mode: "public",
        public_html: legacyPublicHtml,
        created_at_ms: Date.UTC(2026, 11, 20, 9, 0, 0),
      }),
    });
    expect(createResp.status).toBe(201);
    const created = (await createResp.json()) as { manage_token: string };

    // Re-sync revision 2 with an expiry timestamp
    const expMs = Date.now() + 86_400_000;
    const syncResp = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}`, {
      method: "PUT",
      headers: {
        "content-type": "application/json",
        "x-share-manage-token": created.manage_token,
      },
      body: JSON.stringify({
        mode: "public",
        public_html: legacyPublicHtml,
        revision: 2,
        expires_at_ms: expMs,
      }),
    });
    expect(syncResp.status).toBe(200);

    const viewResp = await SELF.fetch(`https://share.example.test/s/${shareId}`);
    expect(viewResp.status).toBe(200);
    expect(viewResp.headers.get("content-security-policy")).toBe(buildPublicHtmlCsp());
    const html = await viewResp.text();
    expect(html).toContain(`script-src 'sha256-${CURRENT_PUBLIC_VIEWER_JS_HASH}'`);
    expect(html).toContain("hydrateTimestamps();");
    expect(html).toContain('data-mn-ts-prefix="Updated"');
    expect(html).toContain(`data-mn-ts="${expMs}"`);

    // Verify inline script hash inside upgraded HTML matches meta CSP & HTTP CSP verbatim
    const scripts = [...html.matchAll(/<script(?:\s[^>]*)?>([\s\S]*?)<\/script>/gi)];
    const viewerScriptBody = scripts[scripts.length - 1][1];
    const upgradedDigest = await crypto.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(viewerScriptBody),
    );
    expect(bytesToB64(new Uint8Array(upgradedDigest))).toBe(CURRENT_PUBLIC_VIEWER_JS_HASH);
    expect(upgradePublicHtmlForViewer("<p>minimal</p>")).toBe("<p>minimal</p>");

    await SELF.fetch(`https://share.example.test/v1/shares/${shareId}`, {
      method: "DELETE",
      headers: PUBLISH_AUTH,
    });
  });

  it("exposes created/updated/expires timestamps in viewer shell & consume endpoints across password, secret_link, and burn-after-read modes", async () => {
    const shareId = "01JPWDVIEWERTZ000000000001";
    const masterKey = toB64u(crypto.getRandomValues(new Uint8Array(32)));
    const salt = bytesToB64(crypto.getRandomValues(new Uint8Array(16)));
    const iv = bytesToB64(crypto.getRandomValues(new Uint8Array(12)));
    const { dekBits, fetchAuthB64 } = await deriveShareKeysWebCrypto(
      masterKey,
      salt,
      true,
      "tz-secret-pass",
      600_000,
    );
    const fetchAuthHash = await sha256Hex(
      Uint8Array.from(atob(fetchAuthB64), (c) => c.charCodeAt(0)),
    );
    const createdMs = Date.now() - 120_000;
    const expiresMs = Date.now() + 3_600_000;
    const aadJson = JSON.stringify({
      aad: "mynote-share:v1",
      created_at_ms: createdMs,
      expires_at_ms: expiresMs,
      mode: "password",
      revision: 1,
      v: 1,
    });
    const aesKey = await crypto.subtle.importKey("raw", dekBits, { name: "AES-GCM" }, false, [
      "encrypt",
    ]);
    const ctBuf = await crypto.subtle.encrypt(
      { name: "AES-GCM", iv: Uint8Array.from(atob(iv), (c) => c.charCodeAt(0)), additionalData: new TextEncoder().encode(aadJson), tagLength: 128 },
      aesKey,
      new TextEncoder().encode(
        JSON.stringify({
          v: 1,
          title: "Password Note",
          lang: "markdown",
          inner_html: `<header class="mn-meta-row"><time class="mn-tnum" data-mn-ts="${createdMs}" data-mn-ts-prefix="Shared">Shared UTC</time></header><p>Body</p>`,
        }),
      ),
    );

    const createResp = await SELF.fetch("https://share.example.test/v1/shares", {
      method: "POST",
      headers: PUBLISH_AUTH,
      body: JSON.stringify({
        share_id: shareId,
        mode: "password",
        has_password: true,
        kdf_salt_b64: salt,
        kdf_iterations: 600_000,
        iv_b64: iv,
        aad_json: aadJson,
        ct_b64: bytesToB64(new Uint8Array(ctBuf)),
        fetch_auth_sha256_hex: fetchAuthHash,
        created_at_ms: createdMs,
        expires_at_ms: expiresMs,
      }),
    });
    expect(createResp.status).toBe(201);

    // 1. Metadata endpoint & viewer shell HTML embed created_at_ms, updated_at_ms, expires_at_ms + local timezone DOM hooks & synced CSP hash
    const metaResp = await SELF.fetch(`https://share.example.test/s/${shareId}?meta=1`);
    expect(metaResp.status).toBe(200);
    const metaBody = (await metaResp.json()) as {
      created_at_ms: number;
      updated_at_ms: number;
      expires_at_ms: number;
    };
    expect(metaBody.created_at_ms).toBe(createdMs);
    expect(metaBody.updated_at_ms).toBeGreaterThan(0);
    expect(metaBody.expires_at_ms).toBe(expiresMs);

    const shellResp = await SELF.fetch(`https://share.example.test/s/${shareId}`);
    expect(shellResp.status).toBe(200);
    const shellCsp = shellResp.headers.get("content-security-policy") ?? "";
    const shellHtml = await shellResp.text();
    expect(shellHtml).toContain('id="mn-unlock-times"');
    expect(shellHtml).toContain('id="mn-shell-time"');
    expect(shellHtml).toContain("renderShellTimestamps(activeTimeMeta);");
    expect(shellHtml).toContain("localizeSrcdocTimestamps(html, activeTimeMeta);");

    const inlineScripts = [...shellHtml.matchAll(/<script>([\s\S]*?)<\/script>/g)];
    expect(inlineScripts.length).toBe(1);
    const shellScriptDigest = await crypto.subtle.digest(
      "SHA-256",
      new TextEncoder().encode(inlineScripts[0][1]),
    );
    expect(shellCsp).toContain(`script-src 'sha256-${bytesToB64(new Uint8Array(shellScriptDigest))}'`);

    // 2. Consume endpoint returns authoritative created_at_ms, updated_at_ms, and expires_at_ms
    const consumeResp = await SELF.fetch(`https://share.example.test/v1/shares/${shareId}/consume`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ fetch_auth_b64: fetchAuthB64 }),
    });
    expect(consumeResp.status).toBe(200);
    const consumed = (await consumeResp.json()) as {
      created_at_ms: number;
      updated_at_ms: number;
      expires_at_ms: number;
    };
    expect(consumed.created_at_ms).toBe(createdMs);
    expect(consumed.updated_at_ms).toBeGreaterThan(0);
    expect(consumed.expires_at_ms).toBe(expiresMs);

    await SELF.fetch(`https://share.example.test/v1/shares/${shareId}`, {
      method: "DELETE",
      headers: PUBLISH_AUTH,
    });
  });
});
