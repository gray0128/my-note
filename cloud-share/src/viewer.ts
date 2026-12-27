// Plane 1: Editorial Paper viewer shell & WebCrypto client-side decryption (`GET /s/:id`).
// Zero external CDNs, zero border-left stripes, zero emojis, SHA-256 CSP over inline script.

import { SharePublicMeta, bytesToB64 } from "./types";

// SHA-256 hashes of `crates/mynote-core/src/share/showcase.rs::PUBLIC_VIEWER_JS`
// (current + legacy v0.7.23 so already-published public R2 blobs keep working).
export const TRUSTED_PUBLIC_SCRIPT_HASHES: readonly string[] = [
  "73VekI8UBbZeQXsWgnXVVgmqEC//MEOPDF+e0hZPRLk=",
  "QeDGlSKXSLGqXRH9NDRiUOquW7WHoyHBCOiDFJT0xJ0=",
];

export function buildPublicHtmlCsp(): string {
  const scriptSrc = TRUSTED_PUBLIC_SCRIPT_HASHES.map((h) => `'sha256-${h}'`).join(" ");
  return [
    "default-src 'none'",
    `script-src ${scriptSrc}`,
    "style-src 'unsafe-inline'",
    "img-src data:",
    "frame-ancestors 'none'",
    "base-uri 'none'",
    "object-src 'none'",
    "form-action 'none'",
  ].join("; ");
}

const LEGACY_IFRAME_STYLE_FIX =
  "html{scroll-behavior:smooth}@media(prefers-reduced-motion:reduce){html{scroll-behavior:auto}}.mn-article{overflow-wrap:anywhere}.mn-article :is(h1,h2,h3,h4,h5,h6)[id]{scroll-margin-top:24px}.mn-toc-rail{top:24px;max-height:calc(100vh - 48px);overflow-y:auto}.mn-toc-list a{overflow-wrap:anywhere}.mn-article li>ul,.mn-article li>ol{margin:.35em 0 .2em}.mn-article li.mn-task{flex-wrap:wrap;gap:0 8px}.mn-article li.mn-task>ul,.mn-article li.mn-task>ol{flex-basis:100%}";

// Pure transform keeping iframe srcdoc anchors, theme, embedded topbar, and legacy TOC CSS correct.
export function prepareIframeSrcdoc(
  rawHtml: string,
  palette: "warm" | "quartz",
  effectiveTheme: "light" | "dark",
  isPublicEmbedded = false,
): string {
  let html = rawHtml;
  if (isPublicEmbedded) {
    html = html
      .replace(/<header\s+class="mn-topbar"[^>]*>[\s\S]*?<\/header>/i, "")
      .replace(/<script\b[^>]*>[\s\S]*?<\/script>/gi, "");
  }
  html = html.replace(
    /<a\b([^>]*?)\bhref="#([^"]*)"([^>]*)>/gi,
    (_m, pre: string, frag: string, post: string) => {
      const attrs = `${pre} ${post}`
        .replace(/\s*\b(?:target|rel)=(?:"[^"]*"|'[^']*'|[^\s>]+)/gi, "")
        .trim();
      return `<a${attrs ? ` ${attrs}` : ""} href="about:srcdoc#${frag}">`;
    },
  );
  html = html.replace(/<html\b[^>]*>/i, (tag) => {
    let t = tag;
    t = /data-palette=/i.test(t)
      ? t.replace(/data-palette="(?:warm|quartz)"/i, `data-palette="${palette}"`)
      : t.replace(/>$/, ` data-palette="${palette}">`);
    t = /data-theme=/i.test(t)
      ? t.replace(/data-theme="(?:auto|light|dark)"/i, `data-theme="${effectiveTheme}"`)
      : t.replace(/>$/, ` data-theme="${effectiveTheme}">`);
    return t;
  });
  if (!/scroll-margin-top/i.test(html) && /<\/head>/i.test(html)) {
    html = html.replace(/<\/head>/i, `<style>${LEGACY_IFRAME_STYLE_FIX}</style></head>`);
  }
  return html;
}

export const GONE_HTML = `<!DOCTYPE html>
<html lang="en" data-palette="warm" data-theme="auto">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="color-scheme" content="light dark">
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
  const legacyStyleJson = JSON.stringify(LEGACY_IFRAME_STYLE_FIX);
  const consumeUrlJson = JSON.stringify(`/v1/shares/${shareId}/consume`);
  return `(function(){
  "use strict";
  var root = document.documentElement;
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
  var modeBadgeEl = document.getElementById("mn-mode-badge");
  var btnPal = document.getElementById("mn-toggle-palette");
  var btnTheme = document.getElementById("mn-toggle-theme");
  var btnDownload = document.getElementById("mn-download-md");
  var btnCopyMd = document.getElementById("mn-copy-md");
  var frameEl = document.getElementById("mn-frame");
  var darkMedia = window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;
  var rawHtmlTemplate = "";
  var embeddedPublic = false;
  var currentRawMd = "";
  var currentTitle = "Shared Note";
  var legacyStyleFix = ${legacyStyleJson};
  function showErr(m){ errEl.textContent = m; errEl.hidden = false; }
  function effectiveTheme(th){
    if (th === "light" || th === "dark") return th;
    return (darkMedia && darkMedia.matches) ? "dark" : "light";
  }
  function b64uToBytes(s){ var b = s.replace(/-/g, "+").replace(/_/g, "/"); while (b.length % 4) b += "="; var bin = atob(b); var u = new Uint8Array(bin.length); for (var i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i); return u; }
  function b64ToBytes(s){ var bin = atob(s); var u = new Uint8Array(bin.length); for (var i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i); return u; }
  function bytesToB64(u){ var bin = ""; for (var i = 0; i < u.length; i++) bin += String.fromCharCode(u[i]); return btoa(bin); }
  function concat(a, b){ var u = new Uint8Array(a.length + b.length); u.set(a, 0); u.set(b, a.length); return u; }
  function sanitizeFilename(title){
    var clean = String(title || "shared-note").replace(/[\\\\/:*?"<>|\\r\\n]+/g, "-").replace(/\\s+/g, "-").replace(/^-+|-+$/g, "").slice(0, 64);
    return (clean || "shared-note") + ".md";
  }
  function prepareSrcdoc(rawHtml, pal, effTheme, isPubEmb){
    var html = rawHtml || "";
    if (isPubEmb) {
      html = html.replace(/<header\\s+class="mn-topbar"[^>]*>[\\s\\S]*?<\\/header>/i, "").replace(/<script\\b[^>]*>[\\s\\S]*?<\\/script>/gi, "");
    }
    html = html.replace(/<a\\b([^>]*?)\\bhref="#([^"]*)"([^>]*)>/gi, function(_m, pre, frag, post){
      var attrs = (pre + " " + post).replace(/\\s*\\b(?:target|rel)=(?:"[^"]*"|'[^']*'|[^\\s>]+)/gi, "").trim();
      return "<a" + (attrs ? " " + attrs : "") + ' href="about:srcdoc#' + frag + '">';
    });
    html = html.replace(/<html\\b[^>]*>/i, function(tag){
      var t = tag;
      t = /data-palette=/i.test(t) ? t.replace(/data-palette="(?:warm|quartz)"/i, 'data-palette="' + pal + '"') : t.replace(/>$/, ' data-palette="' + pal + '">');
      t = /data-theme=/i.test(t) ? t.replace(/data-theme="(?:auto|light|dark)"/i, 'data-theme="' + effTheme + '"') : t.replace(/>$/, ' data-theme="' + effTheme + '">');
      return t;
    });
    if (!/scroll-margin-top/i.test(html) && /<\\/head>/i.test(html)) {
      html = html.replace(/<\\/head>/i, "<style>" + legacyStyleFix + "</style></head>");
    }
    return html;
  }
  function syncFrameTheme(){
    if (!rawHtmlTemplate) return;
    var pal = root.getAttribute("data-palette") === "quartz" ? "quartz" : "warm";
    var eff = effectiveTheme(root.getAttribute("data-theme") || "auto");
    frameEl.setAttribute("srcdoc", prepareSrcdoc(rawHtmlTemplate, pal, eff, embeddedPublic));
  }
  function extractInitialTheme(html){
    var mTag = String(html || "").match(/<html\\b[^>]*>/i);
    if (!mTag) return { pal: "warm", th: "auto" };
    var mp = mTag[0].match(/data-palette="(warm|quartz)"/i);
    var mt = mTag[0].match(/data-theme="(auto|light|dark)"/i);
    return { pal: mp ? mp[1].toLowerCase() : "warm", th: mt ? mt[1].toLowerCase() : "auto" };
  }
  function applyViewerState(opts){
    currentTitle = opts.title || "Shared Note";
    currentRawMd = typeof opts.rawMd === "string" ? opts.rawMd : "";
    rawHtmlTemplate = opts.html || "";
    embeddedPublic = Boolean(opts.isPublicEmbedded);
    var initTheme = extractInitialTheme(rawHtmlTemplate);
    var initialPal = initTheme.pal;
    var initialTh = initTheme.th;
    if (darkMedia && darkMedia.matches && initialTh === "light") {
      initialTh = "auto";
    }
    root.setAttribute("data-palette", initialPal);
    root.setAttribute("data-theme", initialTh);
    if (btnPal) btnPal.textContent = initialPal === "quartz" ? "Quartz" : "Warm";
    titleEl.textContent = currentTitle;
    document.title = currentTitle + " \\u00b7 my-note";
    revEl.textContent = "v" + String(opts.revision || meta.revision || 1);
    if (modeBadgeEl) modeBadgeEl.textContent = embeddedPublic ? "Public snapshot" : "Decrypted locally";
    var hasRaw = currentRawMd.length > 0;
    if (btnCopyMd) btnCopyMd.hidden = !hasRaw;
    if (btnDownload) btnDownload.hidden = !hasRaw;
    syncFrameTheme();
    viewEl.hidden = false;
    unlockEl.hidden = true;
  }
  if (darkMedia && darkMedia.addEventListener) {
    darkMedia.addEventListener("change", function(){
      if ((root.getAttribute("data-theme") || "auto") === "auto") syncFrameTheme();
    });
  }
  if (btnPal) btnPal.addEventListener("click", function(){
    var next = (root.getAttribute("data-palette") || "warm") === "warm" ? "quartz" : "warm";
    root.setAttribute("data-palette", next);
    btnPal.textContent = next === "quartz" ? "Quartz" : "Warm";
    syncFrameTheme();
  });
  if (btnTheme) btnTheme.addEventListener("click", function(){
    var eff = effectiveTheme(root.getAttribute("data-theme") || "auto");
    root.setAttribute("data-theme", eff === "dark" ? "light" : "dark");
    syncFrameTheme();
  });
  if (btnCopyMd) btnCopyMd.addEventListener("click", function(){
    if (!currentRawMd || !navigator.clipboard || !navigator.clipboard.writeText) {
      btnCopyMd.textContent = "Unavailable";
      setTimeout(function(){ btnCopyMd.textContent = "Copy Markdown"; }, 1600);
      return;
    }
    navigator.clipboard.writeText(currentRawMd).then(function(){
      btnCopyMd.textContent = "Copied";
      setTimeout(function(){ btnCopyMd.textContent = "Copy Markdown"; }, 1600);
    }).catch(function(){
      btnCopyMd.textContent = "Copy failed";
      setTimeout(function(){ btnCopyMd.textContent = "Copy Markdown"; }, 1600);
    });
  });
  if (btnDownload) btnDownload.addEventListener("click", function(){
    if (!currentRawMd) return;
    var blob = new Blob([currentRawMd], { type: "text/markdown;charset=utf-8" });
    var a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = sanitizeFilename(currentTitle);
    a.click();
    setTimeout(function(){ URL.revokeObjectURL(a.href); }, 1000);
  });
  var isPublic = meta.mode === "public";
  var h = (location.hash || "").replace(/^#/, "");
  var m = h.match(/(?:^|&)k=([A-Za-z0-9_-]+)/);
  var masterKey = null;
  if (m) {
    try { masterKey = b64uToBytes(m[1]); } catch (_e) { masterKey = null; }
  }
  if (!isPublic) {
    if (!window.crypto || !window.crypto.subtle) { showErr("WebCrypto unavailable. Open over HTTPS."); return; }
    if (!masterKey || masterKey.length !== 32) { showErr("Missing or invalid decryption key in URL fragment (#k=...)."); return; }
  }
  async function readJsonSafe(resp){
    var text = await resp.text();
    try { return { ok: true, data: JSON.parse(text) }; } catch (_e) { return { ok: false, data: null }; }
  }
  function parsePublicMeta(pubHtml){
    var out = { title: "Shared Note", rawMd: "" };
    try {
      var doc = new DOMParser().parseFromString(pubHtml || "", "text/html");
      var t = (doc.title || "").replace(/\\s*\\u00b7\\s*my-note\\s*$/, "").trim();
      if (t) out.title = t;
      var rawEl = doc.getElementById("mn-raw-md");
      if (rawEl) {
        var txt = rawEl.textContent || "";
        if (rawEl.getAttribute("type") === "application/json") {
          try { var parsed = JSON.parse(txt); out.rawMd = typeof parsed === "string" ? parsed : txt; } catch (_e) { out.rawMd = txt; }
        } else {
          out.rawMd = txt;
        }
      }
    } catch (_e) {}
    return out;
  }
  async function reveal(){
    errEl.hidden = true;
    goBtn.disabled = true;
    goBtn.textContent = isPublic ? "Opening..." : "Decrypting...";
    try {
      var enc = new TextEncoder();
      var dec = new TextDecoder("utf-8", { fatal: true });
      if (isPublic) {
        var pubResp = await fetch(${consumeUrlJson}, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({}) });
        var pubParsed = await readJsonSafe(pubResp);
        if (!pubParsed.ok) { showErr("Unable to reach share service (HTTP " + String(pubResp.status) + ")."); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
        var pubData = pubParsed.data;
        if (!pubResp.ok || !pubData.ok) { showErr(pubResp.status === 410 ? "This link has expired or was revoked." : "Unable to open shared note."); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
        var pm = parsePublicMeta(pubData.public_html || "");
        applyViewerState({ title: pm.title, rawMd: pm.rawMd, html: pubData.public_html || "", revision: pubData.revision, isPublicEmbedded: true });
        return;
      }
      var salt = b64ToBytes(meta.kdf_salt_b64);
      var dekBits, authBits;
      if (meta.has_password) {
        var pwd = pwdEl.value || "";
        if (!pwd.trim()) { showErr("Enter the share password."); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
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
      var resp = await fetch(${consumeUrlJson}, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ fetch_auth_b64: authB64 }) });
      var parsed = await readJsonSafe(resp);
      if (!parsed.ok) { showErr("Unable to reach share service (HTTP " + String(resp.status) + ")."); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
      var data = parsed.data;
      if (!resp.ok || !data.ok) { showErr(resp.status === 410 ? "This link has expired or was revoked." : (resp.status === 429 ? "Too many failed attempts." : "Wrong password or invalid key.")); goBtn.disabled = false; goBtn.textContent = "Reveal"; return; }
      var aesKey = await crypto.subtle.importKey("raw", dekBits, { name: "AES-GCM" }, false, ["decrypt"]);
      var plainBuf = await crypto.subtle.decrypt({ name: "AES-GCM", iv: b64ToBytes(data.iv_b64), additionalData: enc.encode(data.aad_json), tagLength: 128 }, aesKey, b64ToBytes(data.ct_b64));
      var payload = JSON.parse(dec.decode(plainBuf));
      pwdEl.value = "";
      applyViewerState({ title: payload.title || "Shared Note", rawMd: payload.raw_md || "", html: payload.inner_html || "", revision: data.revision, isPublicEmbedded: false });
      if (meta.max_views === 1 && history.replaceState) { history.replaceState(null, "", location.pathname); }
    } catch (_e) {
      goBtn.disabled = false;
      goBtn.textContent = "Reveal";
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
    } else {
      subEl.textContent = "Click Reveal to decrypt this shared note locally in your browser.";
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
  <meta name="color-scheme" content="light dark">
  <meta name="referrer" content="no-referrer">
  <meta name="robots" content="noindex, nofollow, noarchive, nosnippet">
  <meta property="og:title" content="Shared Note">
  <title>Shared Note · my-note</title>
  <style>
    :root, :root[data-palette="warm"][data-theme="light"] { color-scheme: light; --bg: #F5F3EE; --bg-elev: #FAF8F4; --bg-card: #FFFFFF; --bg-inset: #EFECE5; --bg-hover: #EAE6DC; --border: #DDD7CB; --hairline: rgba(24,23,21,0.065); --text: #181715; --text-secondary: #4A463F; --text-muted: #656056; --accent: #2B527A; --accent-hover: #224364; --red: #B42828; --red-bg: rgba(180,40,40,0.09); --shadow: 0 0 0 1px rgba(0,0,0,0.065), 0 1px 2px -1px rgba(0,0,0,0.045), 0 2px 5px 0 rgba(0,0,0,0.025); }
    :root[data-palette="warm"][data-theme="dark"] { color-scheme: dark; --bg: #111110; --bg-elev: #171614; --bg-card: #1C1B19; --bg-inset: #131210; --bg-hover: #252320; --border: #2A2825; --hairline: rgba(255,255,255,0.075); --text: #ECEAE4; --text-secondary: #C4C0B7; --text-muted: #ACA79D; --accent: #3B6694; --accent-hover: #4976A6; --red: #F48585; --red-bg: rgba(244,133,133,0.13); --shadow: 0 0 0 1px rgba(255,255,255,0.075), inset 0 1px 0 rgba(255,255,255,0.05); }
    :root[data-palette="quartz"][data-theme="light"] { color-scheme: light; --bg: #F4F6F9; --bg-elev: #FAFBFD; --bg-card: #FFFFFF; --bg-inset: #EBEEF3; --bg-hover: #E3E7EE; --border: #D5DCE6; --hairline: rgba(15,23,42,0.065); --text: #12151C; --text-secondary: #434956; --text-muted: #646B7A; --accent: #2563EB; --accent-hover: #1D4ED8; --red: #BE2626; --red-bg: rgba(190,38,38,0.09); --shadow: 0 0 0 1px rgba(15,23,42,0.065), 0 1px 2px -1px rgba(15,23,42,0.045), 0 2px 5px 0 rgba(15,23,42,0.025); }
    :root[data-palette="quartz"][data-theme="dark"] { color-scheme: dark; --bg: #0F1115; --bg-elev: #15181E; --bg-card: #1B1F27; --bg-inset: #11141A; --bg-hover: #232834; --border: #29303D; --hairline: rgba(255,255,255,0.08); --text: #ECEFF5; --text-secondary: #C0C6D4; --text-muted: #9AA2B2; --accent: #2563EB; --accent-hover: #3B82F6; --red: #F87171; --red-bg: rgba(248,113,113,0.13); --shadow: 0 0 0 1px rgba(255,255,255,0.08), inset 0 1px 0 rgba(255,255,255,0.05); }
    @media (prefers-color-scheme: dark) {
      :root[data-palette="warm"][data-theme="auto"] { color-scheme: dark; --bg: #111110; --bg-elev: #171614; --bg-card: #1C1B19; --bg-inset: #131210; --bg-hover: #252320; --border: #2A2825; --hairline: rgba(255,255,255,0.075); --text: #ECEAE4; --text-secondary: #C4C0B7; --text-muted: #ACA79D; --accent: #3B6694; --accent-hover: #4976A6; --red: #F48585; --red-bg: rgba(244,133,133,0.13); --shadow: 0 0 0 1px rgba(255,255,255,0.075), inset 0 1px 0 rgba(255,255,255,0.05); }
      :root[data-palette="quartz"][data-theme="auto"] { color-scheme: dark; --bg: #0F1115; --bg-elev: #15181E; --bg-card: #1B1F27; --bg-inset: #11141A; --bg-hover: #232834; --border: #29303D; --hairline: rgba(255,255,255,0.08); --text: #ECEFF5; --text-secondary: #C0C6D4; --text-muted: #9AA2B2; --accent: #2563EB; --accent-hover: #3B82F6; --red: #F87171; --red-bg: rgba(248,113,113,0.13); --shadow: 0 0 0 1px rgba(255,255,255,0.08), inset 0 1px 0 rgba(255,255,255,0.05); }
    }
    * { box-sizing: border-box; }
    html, body { margin: 0; padding: 0; min-height: 100vh; background: var(--bg); color: var(--text); font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", sans-serif; }
    [hidden] { display: none !important; }
    .wrap { min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 24px; }
    .card { width: 100%; max-width: 420px; background: var(--bg-card); border-radius: 12px; box-shadow: var(--shadow); padding: 28px; }
    h1 { margin: 0 0 8px; font-size: 1.125rem; font-weight: 600; letter-spacing: -0.01em; }
    p { margin: 0 0 16px; font-size: 13px; color: var(--text-secondary); line-height: 1.55; }
    .row { display: flex; gap: 8px; }
    input { flex: 1; min-width: 0; height: 34px; padding: 0 11px; border-radius: 7px; border: 1px solid var(--border); background: var(--bg-card); color: var(--text); font-size: 13.5px; }
    .unlock-btn { height: 34px; padding: 0 14px; border-radius: 7px; border: 1px solid var(--accent); background: var(--accent); color: #fff; font-size: 13px; font-weight: 500; cursor: pointer; }
    .unlock-btn:hover { background: var(--accent-hover); }
    .unlock-btn:disabled { opacity: 0.55; cursor: not-allowed; }
    .err { margin-top: 12px; padding: 9px 12px; border-radius: 8px; border: 1px solid var(--red); background: var(--red-bg); color: var(--red); font-size: 12.5px; }
    .notice { margin: 16px 0 0; padding: 9px 12px; border-radius: 8px; border: 1px solid var(--border); background: var(--bg-elev); color: var(--text-muted); font-size: 12px; line-height: 1.5; }
    .viewer { height: 100vh; height: 100dvh; display: flex; flex-direction: column; overflow: hidden; }
    .topbar { flex-shrink: 0; height: 48px; padding: 0 20px; display: flex; align-items: center; justify-content: space-between; gap: 12px; background: var(--bg-elev); border-bottom: 1px solid var(--border); font-size: 13px; }
    .brand { display: flex; align-items: center; gap: 8px; min-width: 0; flex: 1; }
    .brand-mark { display: inline-flex; align-items: center; justify-content: center; width: 22px; height: 22px; border-radius: 6px; background: var(--bg-inset); border: 1px solid var(--hairline); color: var(--text); font-weight: 600; font-size: 11px; flex-shrink: 0; }
    .brand-title { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); font-weight: 500; }
    .pill { padding: 2px 7px; border-radius: 999px; border: 1px solid var(--border); background: var(--bg-card); color: var(--text-muted); font-size: 11px; font-variant-numeric: tabular-nums; flex-shrink: 0; white-space: nowrap; }
    .actions { display: flex; align-items: center; gap: 6px; flex-shrink: 0; }
    .btn { display: inline-flex; align-items: center; height: 28px; padding: 0 10px; border-radius: 7px; border: 1px solid var(--border); background: var(--bg-card); color: var(--text-secondary); font-family: inherit; font-size: 12px; font-weight: 500; cursor: pointer; white-space: nowrap; }
    .btn:hover { background: var(--bg-hover); color: var(--text); }
    .btn-primary { background: var(--accent); border-color: var(--accent); color: #fff; }
    .btn-primary:hover { background: var(--accent-hover); color: #fff; }
    iframe { flex: 1; min-height: 0; width: 100%; border: 0; display: block; background: var(--bg); }
    @media (max-width: 640px) {
      .topbar { padding: 0 12px; gap: 8px; }
      .brand-mark, #mn-mode-badge, #mn-toggle-palette { display: none; }
      .btn { padding: 0 8px; font-size: 11.5px; }
    }
  </style>
</head>
<body>
  <main id="mn-unlock" class="wrap">
    <section class="card">
      <h1 id="mn-h">Shared Note</h1>
      <p id="mn-sub">Decrypting locally in your browser using the URL fragment key (#k=...).</p>
      <div id="mn-controls" class="row" hidden>
        <input id="mn-pwd" type="password" autocomplete="off" placeholder="Enter share password" hidden>
        <button id="mn-go" class="unlock-btn" type="button">Reveal</button>
      </div>
      <p id="mn-err" class="err" role="alert" hidden></p>
      <p id="mn-note" class="notice">Views are only counted when you reveal this note. Shared copies live outside local cryptographic shred control.</p>
    </section>
  </main>
  <section id="mn-view" class="viewer" hidden>
    <header class="topbar">
      <div class="brand">
        <span class="brand-mark">mn</span>
        <span id="mn-title" class="brand-title">Shared Note</span>
        <span id="mn-rev" class="pill">v1</span>
        <span id="mn-mode-badge" class="pill">Decrypted locally</span>
      </div>
      <div class="actions">
        <button type="button" id="mn-toggle-palette" class="btn">Warm</button>
        <button type="button" id="mn-toggle-theme" class="btn">Theme</button>
        <button type="button" id="mn-download-md" class="btn" hidden>.md</button>
        <button type="button" id="mn-copy-md" class="btn btn-primary" hidden>Copy Markdown</button>
      </div>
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
