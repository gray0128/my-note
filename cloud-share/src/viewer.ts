// Plane 1: Editorial Paper viewer shell & WebCrypto client-side decryption (`GET /s/:id`).
// Zero external CDNs, zero border-left stripes, zero emojis, SHA-256 CSP over inline script.

import { SharePublicMeta, bytesToB64 } from "./types";

export const GONE_HTML = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="auto">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="referrer" content="no-referrer">
  <meta name="robots" content="noindex, nofollow, noarchive, nosnippet">
  <title>Link Unavailable · my-note</title>
  <style>
    :root { color-scheme: light; --bg: #F5F3EE; --card: #FFFFFF; --border: #DDD7CB; --text: #181715; --muted: #656056; --shadow: 0 0 0 1px rgba(0,0,0,0.065), 0 1px 2px -1px rgba(0,0,0,0.045), 0 2px 5px 0 rgba(0,0,0,0.025); }
    @media (prefers-color-scheme: dark) { :root[data-theme="auto"] { color-scheme: dark; --bg: #111110; --card: #1C1B19; --border: #2A2825; --text: #ECEAE4; --muted: #ACA79D; --shadow: 0 0 0 1px rgba(255,255,255,0.075), inset 0 1px 0 rgba(255,255,255,0.05); } }
    * { box-sizing: border-box; }
    body { margin: 0; min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 24px; background: var(--bg); color: var(--text); font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", sans-serif; }
    .card { width: 100%; max-width: 420px; padding: 28px; border-radius: 12px; background: var(--card); box-shadow: var(--shadow); }
    h1 { margin: 0 0 8px; font-size: 1.125rem; font-weight: 600; letter-spacing: -0.01em; }
    p { margin: 0; font-size: 13.5px; line-height: 1.6; color: var(--muted); }
  </style>
</head>
<body>
  <main class="card">
    <h1>Link unavailable</h1>
    <p>This shared note does not exist, has expired, reached its view limit, or was revoked by its author.</p>
  </main>
</body>
</html>`;

export interface DerivedWebCryptoKeys {
  dekBits: ArrayBuffer;
  fetchAuthB64: string;
}

function concatBytes(a: Uint8Array, b: Uint8Array): Uint8Array {
  const out = new Uint8Array(a.length + b.length);
  out.set(a, 0);
  out.set(b, a.length);
  return out;
}

function b64ToBytesLocal(s: string): Uint8Array {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function b64uToBytesLocal(s: string): Uint8Array {
  let b = s.replace(/-/g, "+").replace(/_/g, "/");
  while (b.length % 4) b += "=";
  return b64ToBytesLocal(b);
}

// Byte-exact parity with `crates/mynote-core/src/share/crypto.rs::derive_share_keys`.
export async function deriveShareKeysWebCrypto(
  masterKeyB64u: string,
  saltB64: string,
  hasPassword: boolean,
  password: string,
  iterations: number,
): Promise<DerivedWebCryptoKeys> {
  const enc = new TextEncoder();
  const masterKey = b64uToBytesLocal(masterKeyB64u);
  const salt = b64ToBytesLocal(saltB64);
  let dekBits: ArrayBuffer;
  let authBits: ArrayBuffer;
  if (hasPassword) {
    const ikm = concatBytes(masterKey, enc.encode(password));
    const pbkdf = await crypto.subtle.importKey("raw", ikm, "PBKDF2", false, ["deriveBits"]);
    const seed = await crypto.subtle.deriveBits(
      { name: "PBKDF2", hash: "SHA-256", salt, iterations },
      pbkdf,
      256,
    );
    const hk = await crypto.subtle.importKey("raw", seed, "HKDF", false, ["deriveBits"]);
    dekBits = await crypto.subtle.deriveBits(
      { name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: enc.encode("mynote-share-v1:dek") },
      hk,
      256,
    );
    authBits = await crypto.subtle.deriveBits(
      { name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: enc.encode("mynote-share-v1:fetch-auth") },
      hk,
      256,
    );
  } else {
    const hkBase = await crypto.subtle.importKey("raw", masterKey, "HKDF", false, ["deriveBits"]);
    dekBits = await crypto.subtle.deriveBits(
      { name: "HKDF", hash: "SHA-256", salt, info: enc.encode("mynote-share-v1:dek") },
      hkBase,
      256,
    );
    authBits = await crypto.subtle.deriveBits(
      { name: "HKDF", hash: "SHA-256", salt, info: enc.encode("mynote-share-v1:fetch-auth") },
      hkBase,
      256,
    );
  }
  return { dekBits, fetchAuthB64: bytesToB64(new Uint8Array(authBits)) };
}

export async function decryptSharePayloadWebCrypto(
  dekBits: ArrayBuffer,
  ivB64: string,
  aadJson: string,
  ctB64: string,
): Promise<{ title?: string; lang?: string; raw_md?: string; inner_html?: string }> {
  const enc = new TextEncoder();
  const dec = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false });
  const aesKey = await crypto.subtle.importKey("raw", dekBits, { name: "AES-GCM" }, false, ["decrypt"]);
  const plain = await crypto.subtle.decrypt(
    { name: "AES-GCM", iv: b64ToBytesLocal(ivB64), additionalData: enc.encode(aadJson), tagLength: 128 },
    aesKey,
    b64ToBytesLocal(ctB64),
  );
  return JSON.parse(dec.decode(plain));
}

function buildInlineViewerScript(shareId: string): string {
  return `(function(){
  "use strict";
  var meta = JSON.parse(document.getElementById("mn-meta").textContent || "{}");
  var unlockEl = document.getElementById("mn-unlock");
  var viewEl = document.getElementById("mn-view");
  var ctrlEl = document.getElementById("mn-controls");
  var pwdEl = document.getElementById("mn-pwd");
  var goBtn = document.getElementById("mn-go");
  var errEl = document.getElementById("mn-err");
  var noteEl = document.getElementById("mn-note");
  var subEl = document.getElementById("mn-sub");
  var titleEl = document.getElementById("mn-title");
  var revEl = document.getElementById("mn-rev");
  var frameEl = document.getElementById("mn-frame");
  function showErr(m){ errEl.textContent = m; errEl.hidden = false; }
  function b64uToBytes(s){ var b = s.replace(/-/g, "+").replace(/_/g, "/"); while (b.length % 4) b += "="; var bin = atob(b); var u = new Uint8Array(bin.length); for (var i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i); return u; }
  function b64ToBytes(s){ var bin = atob(s); var u = new Uint8Array(bin.length); for (var i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i); return u; }
  function bytesToB64(u){ var bin = ""; for (var i = 0; i < u.length; i++) bin += String.fromCharCode(u[i]); return btoa(bin); }
  function concat(a, b){ var u = new Uint8Array(a.length + b.length); u.set(a, 0); u.set(b, a.length); return u; }
  var isPublic = meta.mode === "public";
  var h = (location.hash || "").replace(/^#/, "");
  var m = h.match(/(?:^|&)k=([A-Za-z0-9_-]+)/);
  var masterKey = m ? b64uToBytes(m[1]) : null;
  if (!isPublic) {
    if (!window.crypto || !window.crypto.subtle) { showErr("WebCrypto unavailable. Open over HTTPS."); return; }
    if (!masterKey || masterKey.length !== 32) { showErr("Missing decryption key in URL fragment (#k=...)."); return; }
  }
  async function reveal(){
    errEl.hidden = true;
    goBtn.disabled = true;
    try {
      var enc = new TextEncoder();
      var dec = new TextDecoder("utf-8", { fatal: true });
      if (isPublic) {
        var pubResp = await fetch(${JSON.stringify(`/v1/shares/${shareId}/consume`)}, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({}) });
        var pubData = await pubResp.json();
        if (!pubResp.ok || !pubData.ok) { showErr(pubResp.status === 410 ? "This link has expired or was revoked." : "Unable to open shared note."); goBtn.disabled = false; return; }
        titleEl.textContent = "Shared Note";
        revEl.textContent = "v" + String(pubData.revision || meta.revision || 1);
        frameEl.setAttribute("srcdoc", pubData.public_html || "");
        viewEl.hidden = false;
        unlockEl.hidden = true;
        return;
      }
      var salt = b64ToBytes(meta.kdf_salt_b64);
      var dekBits, authBits;
      if (meta.has_password) {
        var pwd = pwdEl.value || "";
        if (!pwd.trim()) { showErr("Enter the share password."); goBtn.disabled = false; return; }
        var ikm = concat(masterKey, enc.encode(pwd));
        var pbkdf = await crypto.subtle.importKey("raw", ikm, "PBKDF2", false, ["deriveBits"]);
        var seed = await crypto.subtle.deriveBits({ name: "PBKDF2", hash: "SHA-256", salt: salt, iterations: meta.kdf_iterations }, pbkdf, 256);
        var hk = await crypto.subtle.importKey("raw", seed, "HKDF", false, ["deriveBits"]);
        dekBits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: enc.encode("mynote-share-v1:dek") }, hk, 256);
        authBits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: enc.encode("mynote-share-v1:fetch-auth") }, hk, 256);
      } else {
        var hkBase = await crypto.subtle.importKey("raw", masterKey, "HKDF", false, ["deriveBits"]);
        dekBits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: salt, info: enc.encode("mynote-share-v1:dek") }, hkBase, 256);
        authBits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: salt, info: enc.encode("mynote-share-v1:fetch-auth") }, hkBase, 256);
      }
      var authB64 = bytesToB64(new Uint8Array(authBits));
      var resp = await fetch(${JSON.stringify(`/v1/shares/${shareId}/consume`)}, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ fetch_auth_b64: authB64 }) });
      var data = await resp.json();
      if (!resp.ok || !data.ok) { showErr(resp.status === 410 ? "This link has expired or was revoked." : (resp.status === 429 ? "Too many failed attempts." : "Wrong password or invalid key.")); goBtn.disabled = false; return; }
      var aesKey = await crypto.subtle.importKey("raw", dekBits, { name: "AES-GCM" }, false, ["decrypt"]);
      var plainBuf = await crypto.subtle.decrypt({ name: "AES-GCM", iv: b64ToBytes(data.iv_b64), additionalData: enc.encode(data.aad_json), tagLength: 128 }, aesKey, b64ToBytes(data.ct_b64));
      var payload = JSON.parse(dec.decode(plainBuf));
      pwdEl.value = "";
      titleEl.textContent = payload.title || "Shared Note";
      revEl.textContent = "v" + String(data.revision || meta.revision || 1);
      frameEl.setAttribute("srcdoc", payload.inner_html || "");
      if (meta.max_views === 1 && history.replaceState) { history.replaceState(null, "", location.pathname); }
      viewEl.hidden = false;
      unlockEl.hidden = true;
    } catch (_e) {
      goBtn.disabled = false;
      showErr("Decryption failed. Verify the link key and password.");
    }
  }
  if (isPublic) {
    subEl.textContent = "Click Reveal to open this shared note.";
    noteEl.textContent = meta.max_views === 1 ? "Burn-after-reading: revealing permanently deletes this copy from Cloudflare." : "Link preview bots do not consume views until you click Reveal.";
    ctrlEl.hidden = false;
    goBtn.addEventListener("click", function(){ void reveal(); });
    return;
  }
  var needsClick = Boolean(meta.has_password) || meta.max_views !== null;
  if (needsClick) {
    ctrlEl.hidden = false;
    if (meta.has_password) {
      subEl.textContent = "Enter the share password to decrypt locally in your browser.";
      pwdEl.hidden = false;
      pwdEl.addEventListener("keydown", function(ev){ if (ev.key === "Enter") { ev.preventDefault(); void reveal(); } });
    }
    if (meta.max_views === 1) { noteEl.textContent = "Burn-after-reading: revealing permanently deletes this copy from Cloudflare."; }
    goBtn.addEventListener("click", function(){ void reveal(); });
  } else {
    void reveal();
  }
})();`;
}

export async function renderViewerShellResponse(
  shareId: string,
  meta: SharePublicMeta,
  baseHeaders: Record<string, string>,
): Promise<Response> {
  const scriptBody = buildInlineViewerScript(shareId);
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(scriptBody));
  const scriptHashB64 = bytesToB64(new Uint8Array(digest));
  const metaJson = JSON.stringify(meta).replace(/</g, "\\u003c");
  const csp = [
    "default-src 'none'",
    `script-src 'sha256-${scriptHashB64}'`,
    "style-src 'unsafe-inline'",
    "connect-src 'self'",
    "img-src data:",
    "frame-ancestors 'none'",
    "base-uri 'none'",
    "object-src 'none'",
    "form-action 'none'",
  ].join("; ");

  const html = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="auto">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="referrer" content="no-referrer">
  <meta name="robots" content="noindex, nofollow, noarchive, nosnippet">
  <meta property="og:title" content="Shared Note">
  <title>Shared Note · my-note</title>
  <style>
    :root { color-scheme: light; --bg: #F5F3EE; --bg-elev: #FAF8F4; --bg-card: #FFFFFF; --border: #DDD7CB; --text: #181715; --text-secondary: #4A463F; --text-muted: #656056; --accent: #2B527A; --accent-hover: #224364; --red: #B42828; --red-bg: rgba(180,40,40,0.09); --shadow: 0 0 0 1px rgba(0,0,0,0.065), 0 1px 2px -1px rgba(0,0,0,0.045), 0 2px 5px 0 rgba(0,0,0,0.025); }
    @media (prefers-color-scheme: dark) { :root[data-theme="auto"] { color-scheme: dark; --bg: #111110; --bg-elev: #171614; --bg-card: #1C1B19; --border: #2A2825; --text: #ECEAE4; --text-secondary: #C4C0B7; --text-muted: #ACA79D; --accent: #3B6694; --accent-hover: #4976A6; --red: #F48585; --red-bg: rgba(244,133,133,0.13); --shadow: 0 0 0 1px rgba(255,255,255,0.075), inset 0 1px 0 rgba(255,255,255,0.05); } }
    * { box-sizing: border-box; }
    html, body { margin: 0; padding: 0; min-height: 100vh; background: var(--bg); color: var(--text); font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", sans-serif; }
    [hidden] { display: none !important; }
    .wrap { min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 24px; }
    .card { width: 100%; max-width: 420px; background: var(--bg-card); border-radius: 12px; box-shadow: var(--shadow); padding: 28px; }
    h1 { margin: 0 0 8px; font-size: 1.125rem; font-weight: 600; letter-spacing: -0.01em; }
    p { margin: 0 0 16px; font-size: 13px; color: var(--text-secondary); line-height: 1.55; }
    .row { display: flex; gap: 8px; }
    input { flex: 1; min-width: 0; height: 34px; padding: 0 11px; border-radius: 7px; border: 1px solid var(--border); background: var(--bg-card); color: var(--text); font-size: 13.5px; }
    button { height: 34px; padding: 0 14px; border-radius: 7px; border: 1px solid var(--accent); background: var(--accent); color: #fff; font-size: 13px; font-weight: 500; cursor: pointer; }
    button:hover { background: var(--accent-hover); }
    button:disabled { opacity: 0.55; cursor: not-allowed; }
    .err { margin-top: 12px; padding: 9px 12px; border-radius: 8px; border: 1px solid var(--red); background: var(--red-bg); color: var(--red); font-size: 12.5px; }
    .notice { margin: 16px 0 0; padding: 9px 12px; border-radius: 8px; border: 1px solid var(--border); background: var(--bg-elev); color: var(--text-muted); font-size: 12px; line-height: 1.5; }
    .viewer { min-height: 100vh; display: flex; flex-direction: column; }
    .topbar { height: 48px; padding: 0 20px; display: flex; align-items: center; justify-content: space-between; gap: 12px; background: var(--bg-elev); border-bottom: 1px solid var(--border); font-size: 13px; }
    .meta { display: flex; align-items: center; gap: 8px; color: var(--text-muted); font-variant-numeric: tabular-nums; }
    .pill { padding: 2px 7px; border-radius: 999px; border: 1px solid var(--border); background: var(--bg-card); font-size: 11px; }
    iframe { flex: 1; width: 100%; min-height: calc(100vh - 48px); border: 0; background: var(--bg); }
  </style>
</head>
<body>
  <main id="mn-unlock" class="wrap">
    <section class="card">
      <h1 id="mn-h">Shared Note</h1>
      <p id="mn-sub">Decrypting locally in your browser using the URL fragment key (#k=...).</p>
      <div id="mn-controls" class="row" hidden>
        <input id="mn-pwd" type="password" autocomplete="off" placeholder="Enter share password" hidden>
        <button id="mn-go" type="button">Reveal</button>
      </div>
      <p id="mn-err" class="err" role="alert" hidden></p>
      <p id="mn-note" class="notice">Views are only counted when you reveal this note. Shared copies live outside local cryptographic shred control.</p>
    </section>
  </main>
  <section id="mn-view" class="viewer" hidden>
    <header class="topbar">
      <span id="mn-title">Shared Note</span>
      <span class="meta"><span id="mn-rev" class="pill">v1</span><span>Decrypted locally</span></span>
    </header>
    <iframe id="mn-frame" sandbox="allow-popups allow-popups-to-escape-sandbox" referrerpolicy="no-referrer" title="Shared note content"></iframe>
  </section>
  <script id="mn-meta" type="application/json">${metaJson}</script>
  <script>${scriptBody}</script>
</body>
</html>`;

  return new Response(html, {
    status: 200,
    headers: {
      "content-type": "text/html; charset=utf-8",
      "content-security-policy": csp,
      ...baseHeaders,
    },
  });
}

export function goneResponse(baseHeaders: Record<string, string>): Response {
  return new Response(GONE_HTML, {
    status: 410,
    headers: { "content-type": "text/html; charset=utf-8", ...baseHeaders },
  });
}
