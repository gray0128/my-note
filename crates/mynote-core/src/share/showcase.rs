//! 64-token Editorial Paper Showcase HTML & WebCrypto zero-knowledge capsule builder.
//!
//! Aligns byte-for-byte with `web/src/tokens.css` & `crates/mynote-desktop/src/theme.rs`
//! across all 4 palettes (`EditorialWarm` | `QuartzCool`) x (`Light` | `Dark`).
//! Zero external font CDNs, zero forbidden UI emojis, zero `border-left` / `border-inline-start`
//! colored accent bars.

use super::markdown_html::{escape_attr, escape_html, render_share_body, TocEntry};
use super::{ShareProtectionMode, ShareThemePreset};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

pub const MYNOTE_GITHUB_URL: &str = "https://github.com/gray0128/my-note";
const GITHUB_ICON_TOPBAR_SVG: &str = "<svg aria-hidden=\"true\" width=\"14\" height=\"14\" viewBox=\"0 0 16 16\" fill=\"currentColor\"><path d=\"M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z\"/></svg>";
const GITHUB_ICON_FOOTER_SVG: &str = "<svg aria-hidden=\"true\" width=\"13\" height=\"13\" viewBox=\"0 0 16 16\" fill=\"currentColor\"><path d=\"M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z\"/></svg>";

const SHRED_NOTICE_TEXT: &str =
    "Snapshot shared from my-note. Shared copies exist outside the notebook's local cryptographic shred boundary until revoked or expired.";

pub const SHOWCASE_CSS: &str = r#"
:root, :root[data-palette="warm"][data-theme="light"] {
  color-scheme: light;
  --bg: #F5F3EE; --bg-elev: #FAF8F4; --bg-card: #FFFFFF; --bg-inset: #EFECE5;
  --bg-hover: #EAE6DC; --border: #DDD7CB; --hairline: rgba(24,23,21,0.065);
  --border-control: #9A9386; --border-focus: #3C6791;
  --text: #181715; --text-secondary: #4A463F; --text-muted: #656056;
  --accent: #2E5A88; --accent-solid: #2B527A; --accent-solid-hover: #224364;
  --accent-soft: rgba(46,90,136,0.09);
  --green: #156A48; --green-bg: rgba(21,106,72,0.09);
  --amber: #8F5100; --amber-bg: rgba(180,105,8,0.09);
  --red: #B42828; --red-bg: rgba(180,40,40,0.09);
  --shadow-card: 0 0 0 1px rgba(0,0,0,0.065), 0 1px 2px -1px rgba(0,0,0,0.045), 0 2px 5px 0 rgba(0,0,0,0.025);
  --syn-kw: #9A2F58; --syn-str: #1A6B4A; --syn-num: #9E4B0A; --syn-cmt: #686259;
  --syn-fn: #2E5A88; --syn-type: #0E6B74; --syn-prop: #56439B; --syn-code: #8C3B2B;
  --syn-code-bg: rgba(24,23,21,0.055);
}
:root[data-palette="warm"][data-theme="dark"] {
  color-scheme: dark;
  --bg: #111110; --bg-elev: #171614; --bg-card: #1C1B19; --bg-inset: #131210;
  --bg-hover: #252320; --border: #2A2825; --hairline: rgba(255,255,255,0.075);
  --border-control: #6F6A61; --border-focus: #7AA4CF;
  --text: #ECEAE4; --text-secondary: #C4C0B7; --text-muted: #ACA79D;
  --accent: #8CB4E0; --accent-solid: #3B6694; --accent-solid-hover: #4976A6;
  --accent-soft: rgba(140,180,224,0.14);
  --green: #52D39E; --green-bg: rgba(82,211,158,0.13);
  --amber: #EAB350; --amber-bg: rgba(234,176,74,0.13);
  --red: #F48585; --red-bg: rgba(244,133,133,0.13);
  --shadow-card: 0 0 0 1px rgba(255,255,255,0.075), inset 0 1px 0 rgba(255,255,255,0.05);
  --syn-kw: #F28BA8; --syn-str: #6CD4A4; --syn-num: #F0B065; --syn-cmt: #9A948A;
  --syn-fn: #8CB4E0; --syn-type: #68C9D0; --syn-prop: #C1A7F7; --syn-code: #E89E84;
  --syn-code-bg: rgba(255,255,255,0.075);
}
:root[data-palette="quartz"][data-theme="light"] {
  color-scheme: light;
  --bg: #F4F6F9; --bg-elev: #FAFBFD; --bg-card: #FFFFFF; --bg-inset: #EBEEF3;
  --bg-hover: #E3E7EE; --border: #D5DCE6; --hairline: rgba(15,23,42,0.065);
  --border-control: #8A96A8; --border-focus: #2563EB;
  --text: #12151C; --text-secondary: #434956; --text-muted: #646B7A;
  --accent: #2563EB; --accent-solid: #2563EB; --accent-solid-hover: #1D4ED8;
  --accent-soft: rgba(37,99,235,0.09);
  --green: #136F4A; --green-bg: rgba(19,111,74,0.09);
  --amber: #9A4D00; --amber-bg: rgba(154,77,0,0.09);
  --red: #BE2626; --red-bg: rgba(190,38,38,0.09);
  --shadow-card: 0 0 0 1px rgba(15,23,42,0.065), 0 1px 2px -1px rgba(15,23,42,0.045), 0 2px 5px 0 rgba(15,23,42,0.025);
  --syn-kw: #7C3AED; --syn-str: #0F766E; --syn-num: #B45309; --syn-cmt: #64748B;
  --syn-fn: #1D4ED8; --syn-type: #0369A1; --syn-prop: #4338CA; --syn-code: #9F1239;
  --syn-code-bg: rgba(15,23,42,0.055);
}
:root[data-palette="quartz"][data-theme="dark"] {
  color-scheme: dark;
  --bg: #0F1115; --bg-elev: #15181E; --bg-card: #1B1F27; --bg-inset: #11141A;
  --bg-hover: #232834; --border: #29303D; --hairline: rgba(255,255,255,0.08);
  --border-control: #647087; --border-focus: #60A5FA;
  --text: #ECEFF5; --text-secondary: #C0C6D4; --text-muted: #9AA2B2;
  --accent: #60A5FA; --accent-solid: #2563EB; --accent-solid-hover: #3B82F6;
  --accent-soft: rgba(96,165,250,0.14);
  --green: #34D399; --green-bg: rgba(52,211,153,0.13);
  --amber: #FBBF24; --amber-bg: rgba(251,191,36,0.13);
  --red: #F87171; --red-bg: rgba(248,113,113,0.13);
  --shadow-card: 0 0 0 1px rgba(255,255,255,0.08), inset 0 1px 0 rgba(255,255,255,0.05);
  --syn-kw: #C4B5FD; --syn-str: #5EEAD4; --syn-num: #FCD34D; --syn-cmt: #94A3B8;
  --syn-fn: #60A5FA; --syn-type: #7DD3FC; --syn-prop: #A5B4FC; --syn-code: #FDA4AF;
  --syn-code-bg: rgba(255,255,255,0.08);
}
@media (prefers-color-scheme: dark) {
  :root[data-theme="auto"][data-palette="warm"] {
    color-scheme: dark;
    --bg: #111110; --bg-elev: #171614; --bg-card: #1C1B19; --bg-inset: #131210;
    --bg-hover: #252320; --border: #2A2825; --hairline: rgba(255,255,255,0.075);
    --border-control: #6F6A61; --border-focus: #7AA4CF;
    --text: #ECEAE4; --text-secondary: #C4C0B7; --text-muted: #ACA79D;
    --accent: #8CB4E0; --accent-solid: #3B6694; --accent-solid-hover: #4976A6;
    --accent-soft: rgba(140,180,224,0.14);
    --green: #52D39E; --green-bg: rgba(82,211,158,0.13);
    --amber: #EAB350; --amber-bg: rgba(234,176,74,0.13);
    --red: #F48585; --red-bg: rgba(244,133,133,0.13);
    --shadow-card: 0 0 0 1px rgba(255,255,255,0.075), inset 0 1px 0 rgba(255,255,255,0.05);
    --syn-kw: #F28BA8; --syn-str: #6CD4A4; --syn-num: #F0B065; --syn-cmt: #9A948A;
    --syn-fn: #8CB4E0; --syn-type: #68C9D0; --syn-prop: #C1A7F7; --syn-code: #E89E84;
    --syn-code-bg: rgba(255,255,255,0.075);
  }
  :root[data-theme="auto"][data-palette="quartz"] {
    color-scheme: dark;
    --bg: #0F1115; --bg-elev: #15181E; --bg-card: #1B1F27; --bg-inset: #11141A;
    --bg-hover: #232834; --border: #29303D; --hairline: rgba(255,255,255,0.08);
    --border-control: #647087; --border-focus: #60A5FA;
    --text: #ECEFF5; --text-secondary: #C0C6D4; --text-muted: #9AA2B2;
    --accent: #60A5FA; --accent-solid: #2563EB; --accent-solid-hover: #3B82F6;
    --accent-soft: rgba(96,165,250,0.14);
    --green: #34D399; --green-bg: rgba(52,211,153,0.13);
    --amber: #FBBF24; --amber-bg: rgba(251,191,36,0.13);
    --red: #F87171; --red-bg: rgba(248,113,113,0.13);
    --shadow-card: 0 0 0 1px rgba(255,255,255,0.08), inset 0 1px 0 rgba(255,255,255,0.05);
    --syn-kw: #C4B5FD; --syn-str: #5EEAD4; --syn-num: #FCD34D; --syn-cmt: #94A3B8;
    --syn-fn: #60A5FA; --syn-type: #7DD3FC; --syn-prop: #A5B4FC; --syn-code: #FDA4AF;
    --syn-code-bg: rgba(255,255,255,0.08);
  }
}
:root {
  --sans: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", "PingFang SC", "Hiragino Sans GB", "Noto Sans SC", "Microsoft YaHei", system-ui, sans-serif;
  --mono: "SF Mono", "JetBrains Mono", "Cascadia Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, "PingFang SC", "Noto Sans Mono CJK SC", monospace;
  --radius-sm: 6px; --radius-md: 8px; --radius-lg: 10px; --radius-xl: 12px;
}
*, *::before, *::after { box-sizing: border-box; }
html { scroll-behavior: smooth; }
@media (prefers-reduced-motion: reduce) { html { scroll-behavior: auto; } }
html, body {
  margin: 0; padding: 0; background: var(--bg); color: var(--text);
  font-family: var(--sans); font-size: 16px; line-height: 1.7;
  -webkit-font-smoothing: antialiased; -moz-osx-font-smoothing: grayscale;
  font-kerning: normal; line-break: strict; text-autospace: normal;
}
code, pre, kbd, samp, .mn-ic, .mn-code-pre, .mn-input, input, textarea { text-autospace: no-autospace; }
[hidden] { display: none !important; }
.mn-tnum { font-variant-numeric: tabular-nums; }
.mn-topbar {
  position: sticky; top: 0; z-index: 20; height: 48px; padding: 0 20px;
  display: flex; align-items: center; justify-content: space-between; gap: 12px;
  background: var(--bg-elev); border-bottom: 1px solid var(--border);
}
.mn-brand { display: flex; align-items: center; gap: 8px; min-width: 0; font-size: 13px; color: var(--text-secondary); }
.mn-brand-mark { display: inline-flex; align-items: center; justify-content: center; width: 22px; height: 22px; border-radius: 6px; background: var(--bg-inset); border: 1px solid var(--hairline); color: var(--text); font-weight: 600; font-size: 11px; flex-shrink: 0; }
.mn-brand-title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--text); font-weight: 500; }
.mn-badge {
  display: inline-flex; align-items: center; gap: 5px; padding: 2px 8px;
  border-radius: 999px; font-size: 12px; font-weight: 500; line-height: 1.4;
  border: 1px solid var(--hairline); background: var(--bg-inset); color: var(--text-secondary); flex-shrink: 0;
}
.mn-badge-accent { background: var(--accent-soft); color: var(--accent); border-color: transparent; }
.mn-badge-amber { background: var(--amber-bg); color: var(--amber); border-color: transparent; }
.mn-badge-green { background: var(--green-bg); color: var(--green); border-color: transparent; }
.mn-actions { display: flex; align-items: center; gap: 6px; flex-shrink: 0; }
.mn-btn {
  display: inline-flex; align-items: center; gap: 5px; height: 28px; padding: 0 10px;
  border-radius: 7px; border: 1px solid var(--border); background: var(--bg-card);
  color: var(--text-secondary); font-family: var(--sans); font-size: 12px; font-weight: 500;
  cursor: pointer; transition: background 120ms ease, color 120ms ease;
}
.mn-btn:hover { background: var(--bg-hover); color: var(--text); }
.mn-btn-primary { background: var(--accent-solid); border-color: var(--accent-solid); color: #FFFFFF; }
.mn-btn-primary:hover { background: var(--accent-solid-hover); color: #FFFFFF; }
.mn-btn:disabled { opacity: 0.55; cursor: not-allowed; }
.mn-gh-link { text-decoration: none; }
.mn-gh-link:focus-visible, .mn-footer-link:focus-visible { outline: 2px solid var(--border-focus); outline-offset: 2px; }
.mn-layout {
  max-width: 1080px; margin: 0 auto; padding: 32px 24px 56px;
  display: grid; grid-template-columns: minmax(0, 780px); justify-content: center; gap: 28px;
}
.mn-layout.has-toc { grid-template-columns: minmax(0, 780px) 200px; }
@media (max-width: 1020px) {
  .mn-layout.has-toc { grid-template-columns: minmax(0, 780px); }
  .mn-toc-rail { display: none; }
}
.mn-paper {
  background: var(--bg-card); border-radius: var(--radius-xl);
  box-shadow: var(--shadow-card); padding: 40px 44px 44px; min-width: 0;
}
@media (max-width: 640px) {
  .mn-topbar { padding: 0 12px; gap: 8px; }
  .mn-topbar .mn-badge { display: none; }
  .mn-btn { padding: 0 8px; }
  .mn-gh-link { min-width: 28px; padding: 0; justify-content: center; }
  .mn-gh-label { display: none; }
  .mn-paper { padding: 24px 20px 28px; border-radius: var(--radius-lg); }
}
.mn-meta-row {
  display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px;
  margin-bottom: 22px; padding-bottom: 14px; border-bottom: 1px solid var(--hairline);
  font-size: 12px; color: var(--text-muted);
}
.mn-meta-row > .mn-tnum, .mn-code-meta .mn-tnum { white-space: nowrap; }
.mn-article { overflow-wrap: break-word; hanging-punctuation: first allow-end last; }
.mn-article > :first-child { margin-top: 0; }
.mn-article > :is(p, ul, ol, blockquote) { max-width: min(100%, 40ic); }
.mn-article > :is(h1, h2, h3, h4, h5, h6) { max-width: min(100%, 40rem); }
.mn-article :is(h1, h2, h3, h4, h5, h6)[id] { scroll-margin-top: 24px; }
.mn-topbar ~ .mn-layout .mn-article :is(h1, h2, h3, h4, h5, h6)[id] { scroll-margin-top: 72px; }
.mn-article h1 { font-size: 1.75rem; line-height: 1.25; letter-spacing: -0.02em; font-weight: 650; margin: 0 0 0.65em; text-wrap: balance; color: var(--text); }
.mn-article h2 { font-size: 1.3rem; line-height: 1.3; letter-spacing: -0.015em; font-weight: 620; margin: 1.85em 0 0.45em; text-wrap: balance; color: var(--text); }
.mn-article h3 { font-size: 1.08rem; line-height: 1.35; letter-spacing: -0.005em; font-weight: 600; margin: 1.45em 0 0.35em; text-wrap: balance; color: var(--text); }
.mn-article h4, .mn-article h5, .mn-article h6 { font-size: 1rem; line-height: 1.4; font-weight: 600; margin: 1.25em 0 0.25em; text-wrap: balance; color: var(--text); }
.mn-article p { margin: 0 0 1em; color: var(--text); }
.mn-article p, .mn-article li, .mn-quote p, .mn-unlock-meta, .mn-notice { text-wrap: pretty; }
.mn-article a { color: var(--accent); text-decoration: underline; text-underline-offset: 2px; overflow-wrap: anywhere; }
.mn-article ul, .mn-article ol { margin: 0 0 1em; padding-left: 1.4em; }
.mn-article ol { font-variant-numeric: tabular-nums; }
.mn-article ul.mn-task-list { list-style: none; padding-left: 0.2em; }
.mn-article li { margin: 0.28em 0; }
.mn-article li > ul, .mn-article li > ol { margin: 0.35em 0 0.2em; }
.mn-article li.mn-task { display: flex; flex-wrap: wrap; align-items: baseline; gap: 0 8px; }
.mn-article li.mn-task > ul, .mn-article li.mn-task > ol { flex-basis: 100%; }
.mn-hr { border: 0; border-top: 1px solid var(--border); margin: 1.8em 0; }
.mn-quote {
  margin: 1.15em 0; padding: 12px 16px; border: 1px solid var(--border);
  border-radius: var(--radius-md); background: var(--bg-elev); color: var(--text-secondary);
}
.mn-quote p { margin: 0; color: var(--text-secondary); font-size: 0.95em; }
.mn-ic {
  font-family: var(--mono); font-size: 0.875em; padding: 0.14em 0.38em;
  border-radius: 5px; background: var(--syn-code-bg); color: var(--syn-code);
}
.mn-ext-img {
  display: inline-flex; align-items: center; padding: 1px 8px; border-radius: 6px;
  border: 1px solid var(--border); background: var(--bg-elev); color: var(--text-secondary);
  font-size: 12px; text-decoration: none;
}
.mn-fm-card {
  margin: 0 0 22px; border: 1px solid var(--border); border-radius: var(--radius-md);
  background: var(--bg-elev); overflow: hidden;
}
.mn-fm-head {
  display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding: 8px 12px; cursor: pointer;
  list-style: none; font-size: 12px; color: var(--text-secondary); user-select: none;
}
.mn-fm-head::-webkit-details-marker { display: none; }
.mn-fm-title { font-family: var(--mono); font-weight: 600; color: var(--text); min-width: 0; overflow-wrap: anywhere; }
.mn-fm-pills { display: flex; flex-wrap: wrap; gap: 5px; flex: 1; min-width: 0; }
.mn-fm-pill { display: inline-flex; align-items: center; gap: 4px; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; padding: 1px 7px; border-radius: 999px; background: var(--bg-inset); font-size: 11px; color: var(--text-secondary); }
.mn-fm-pk { color: var(--text-muted); }
.mn-fm-bool-on { background: var(--green-bg); color: var(--green); }
.mn-fm-count { color: var(--text-muted); font-size: 11px; flex-shrink: 0; }
@media (max-width: 640px) { .mn-fm-head { justify-content: space-between; } .mn-fm-pills { display: none; } }
.mn-fm-grid { margin: 0; padding: 10px 12px; border-top: 1px solid var(--hairline); display: grid; grid-template-columns: repeat(auto-fit, minmax(180px, 1fr)); gap: 8px 16px; }
.mn-fm-row dt { font-family: var(--mono); font-size: 11px; color: var(--text-muted); margin-bottom: 2px; }
.mn-fm-row dd { margin: 0; font-size: 13px; color: var(--text); }
.mn-bool { display: inline-flex; align-items: center; gap: 5px; font-family: var(--mono); font-size: 12px; }
.mn-dot { width: 6px; height: 6px; border-radius: 999px; background: var(--text-muted); }
.mn-bool-on .mn-dot { background: var(--green); }
.mn-tags { display: inline-flex; flex-wrap: wrap; gap: 4px; }
.mn-tag { padding: 1px 6px; border-radius: 5px; background: var(--bg-inset); font-size: 12px; color: var(--text-secondary); }
.mn-code-card {
  margin: 1.2em 0; border: 1px solid var(--border); border-radius: var(--radius-md);
  background: var(--bg-inset); overflow: hidden;
}
.mn-code-head {
  display: flex; align-items: center; justify-content: space-between;
  padding: 6px 12px; background: var(--bg-elev); border-bottom: 1px solid var(--hairline);
  font-family: var(--mono); font-size: 12px; color: var(--text-muted);
}
.mn-code-meta { display: inline-flex; align-items: center; gap: 10px; }
.mn-copy-code {
  padding: 2px 8px; border-radius: 5px; border: 1px solid var(--border);
  background: var(--bg-card); color: var(--text-secondary); font-family: var(--sans);
  font-size: 11px; cursor: pointer;
}
.mn-copy-code:hover { background: var(--bg-hover); color: var(--text); }
.mn-code-pre { margin: 0; padding: 12px 0; overflow-x: auto; font-family: var(--mono); font-size: 13px; line-height: 1.58; tab-size: 2; }
.mn-code-line { display: flex; padding: 0 14px; }
.mn-ln { min-width: 2.6em; padding-right: 14px; text-align: right; color: var(--text-muted); opacity: 0.6; user-select: none; flex-shrink: 0; }
.mn-lc { white-space: pre; color: var(--text); }
.tok-kw { color: var(--syn-kw); } .tok-str { color: var(--syn-str); } .tok-num { color: var(--syn-num); }
.tok-cmt { color: var(--syn-cmt); font-style: italic; } .tok-fn { color: var(--syn-fn); }
.tok-type { color: var(--syn-type); } .tok-prop { color: var(--syn-prop); }
.mn-table-wrap { margin: 1.2em 0; overflow-x: auto; border: 1px solid var(--border); border-radius: var(--radius-md); }
table { width: 100%; border-collapse: collapse; font-size: 13.5px; line-height: 1.48; font-variant-numeric: tabular-nums; }
th, td { padding: 8px 12px; text-align: left; border-bottom: 1px solid var(--hairline); }
tr:last-child td { border-bottom: 0; }
th { background: var(--bg-elev); font-weight: 600; color: var(--text-secondary); }
.mn-toc-rail { position: sticky; top: 24px; max-height: calc(100vh - 48px); overflow-y: auto; align-self: start; padding-top: 8px; }
.mn-topbar ~ .mn-layout .mn-toc-rail { top: 76px; max-height: calc(100vh - 96px); }
.mn-toc-title { font-size: 11px; font-weight: 600; text-transform: uppercase; letter-spacing: 0.08em; color: var(--text-muted); margin-bottom: 8px; }
.mn-toc-list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 5px; }
.mn-toc-list a { font-size: 13px; color: var(--text-secondary); text-decoration: none; line-height: 1.38; display: block; overflow-wrap: anywhere; }
.mn-toc-list a:hover { color: var(--text); }
.mn-toc-l2 { padding-left: 10px; } .mn-toc-l3 { padding-left: 20px; }
.mn-footer {
  max-width: 780px; margin: 28px auto 0; padding: 14px 4px 0; border-top: 1px solid var(--hairline);
  display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px; font-size: 12px; color: var(--text-muted);
}
.mn-footer-link {
  display: inline-flex; align-items: center; gap: 5px; min-height: 24px;
  color: var(--text-secondary); font-weight: 500; text-decoration: none; border-radius: 5px; flex-shrink: 0;
}
.mn-footer-link:hover { color: var(--text); text-decoration: underline; text-underline-offset: 2px; }
.mn-unlock-footer {
  margin-top: 16px; padding-top: 12px; border-top: 1px solid var(--hairline);
  display: flex; justify-content: flex-end; font-size: 12px;
}
.mn-unlock-wrap { min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 24px; }
.mn-unlock-card {
  width: 100%; max-width: 420px; background: var(--bg-card); border-radius: var(--radius-xl);
  box-shadow: var(--shadow-card); padding: 28px;
}
.mn-unlock-card h1 { font-size: 1.15rem; margin: 0 0 8px; font-weight: 600; text-wrap: balance; }
.mn-unlock-meta { margin: 0 0 18px; font-size: 13px; color: var(--text-secondary); line-height: 1.55; }
.mn-unlock-times { display: flex; flex-direction: column; gap: 4px; margin: 0 0 16px; padding: 9px 12px; border-radius: var(--radius-md); border: 1px solid var(--border); background: var(--bg-elev); font-size: 12px; color: var(--text-muted); font-variant-numeric: tabular-nums; }
.mn-field-row { display: flex; gap: 8px; }
.mn-input {
  flex: 1; min-width: 0; height: 34px; padding: 0 11px; border-radius: 7px;
  border: 1px solid var(--border-control); background: var(--bg-card); color: var(--text);
  font-family: var(--sans); font-size: 13.5px;
}
@media (max-width: 640px) { .mn-input { font-size: 16px; } }
.mn-input:focus { outline: 2px solid var(--border-focus); outline-offset: 1px; }
.mn-alert {
  margin-top: 12px; padding: 9px 12px; border-radius: var(--radius-md);
  border: 1px solid var(--red); background: var(--red-bg); color: var(--red); font-size: 13px;
}
.mn-notice {
  margin-top: 16px; padding: 9px 12px; border-radius: var(--radius-md);
  border: 1px solid var(--border); background: var(--bg-elev); color: var(--text-muted); font-size: 12px; line-height: 1.5;
}
.mn-viewer-shell { height: 100vh; height: 100dvh; display: flex; flex-direction: column; overflow: hidden; }
#mn-frame { flex: 1; min-height: 0; width: 100%; border: 0; display: block; background: var(--bg); }
@media print {
  .mn-topbar, .mn-toc-rail, .mn-copy-code { display: none !important; }
  .mn-layout, .mn-layout.has-toc { grid-template-columns: 1fr; padding: 0; }
  .mn-paper { box-shadow: none; padding: 0; }
}
"#;

const PUBLIC_VIEWER_JS: &str = r#"(function(){
  "use strict";
  var root = document.documentElement;
  var btnTheme = document.getElementById("mn-toggle-theme");
  var btnPal = document.getElementById("mn-toggle-palette");
  var btnCopyMd = document.getElementById("mn-copy-md");
  var btnDownload = document.getElementById("mn-download-md");
  var rawEl = document.getElementById("mn-raw-md");
  function pad2(n){ return n < 10 ? "0" + n : String(n); }
  function resolveIanaTz(){
    try {
      if (typeof Intl !== "undefined" && Intl.DateTimeFormat) {
        return Intl.DateTimeFormat().resolvedOptions().timeZone || "";
      }
    } catch (_e) {}
    return "";
  }
  function fmtLocalTs(ms){
    var num = Number(ms);
    if (!isFinite(num) || num <= 0) return null;
    var d = new Date(num);
    if (isNaN(d.getTime())) return null;
    var iana = resolveIanaTz();
    var offRaw = d.getTimezoneOffset();
    if (!isFinite(offRaw)) {
      return d.getUTCFullYear() + "-" + pad2(d.getUTCMonth() + 1) + "-" + pad2(d.getUTCDate()) + " " + pad2(d.getUTCHours()) + ":" + pad2(d.getUTCMinutes()) + " UTC";
    }
    var east = -offRaw;
    var sign = east >= 0 ? "+" : "-";
    var abs = Math.abs(east);
    var offStr = "UTC" + sign + pad2(Math.floor(abs / 60)) + ":" + pad2(abs % 60);
    var local = d.getFullYear() + "-" + pad2(d.getMonth() + 1) + "-" + pad2(d.getDate()) + " " + pad2(d.getHours()) + ":" + pad2(d.getMinutes());
    var isUtc = /^(?:UTC|Etc\/UTC|Etc\/GMT|Etc\/Universal|GMT)$/i.test(iana);
    if (iana && !isUtc) return local + " (" + iana + ", " + offStr + ")";
    if (east === 0) return local + " (UTC)";
    return local + " (" + offStr + ")";
  }
  function hydrateTimestamps(){
    document.querySelectorAll("[data-mn-ts]").forEach(function(el){
      var f = fmtLocalTs(el.getAttribute("data-mn-ts"));
      if (!f) return;
      var p = el.getAttribute("data-mn-ts-prefix") || "";
      el.textContent = (p ? p + " " : "") + f;
    });
    document.querySelectorAll(".mn-meta-row .mn-tnum:not([data-mn-ts])").forEach(function(el){
      var m = (el.textContent || "").trim().match(/^(Shared|Published|Updated|Expires)\s+(\d{4})-(\d{2})-(\d{2})\s+(\d{2}):(\d{2})\s+UTC$/);
      if (!m) return;
      var ms = Date.UTC(+m[2], +m[3] - 1, +m[4], +m[5], +m[6]);
      var f = fmtLocalTs(ms);
      if (f) el.textContent = m[1] + " " + f;
    });
  }
  hydrateTimestamps();
  function readRawMd(){
    if (!rawEl) return "";
    var txt = rawEl.textContent || "";
    if (rawEl.getAttribute("type") === "application/json") {
      try { var v = JSON.parse(txt); return typeof v === "string" ? v : txt; } catch (_e) { return txt; }
    }
    return txt;
  }
  function copyText(text, btn, idleLabel){
    if (!navigator.clipboard || !navigator.clipboard.writeText) {
      btn.textContent = "Copy unavailable";
      setTimeout(function(){ btn.textContent = idleLabel; }, 1600);
      return;
    }
    navigator.clipboard.writeText(text).then(function(){
      btn.textContent = "Copied";
      setTimeout(function(){ btn.textContent = idleLabel; }, 1600);
    }).catch(function(){
      btn.textContent = "Copy failed";
      setTimeout(function(){ btn.textContent = idleLabel; }, 1600);
    });
  }
  if (btnTheme) btnTheme.addEventListener("click", function(){
    var cur = root.getAttribute("data-theme") || "auto";
    var next = cur === "dark" ? "light" : (cur === "light" ? "dark" : (window.matchMedia("(prefers-color-scheme: dark)").matches ? "light" : "dark"));
    root.setAttribute("data-theme", next);
  });
  if (btnPal) btnPal.addEventListener("click", function(){
    var next = (root.getAttribute("data-palette") || "warm") === "warm" ? "quartz" : "warm";
    root.setAttribute("data-palette", next);
    btnPal.textContent = next === "warm" ? "Warm" : "Quartz";
  });
  if (btnCopyMd && rawEl) btnCopyMd.addEventListener("click", function(){
    copyText(readRawMd(), btnCopyMd, "Copy Markdown");
  });
  if (btnDownload && rawEl) btnDownload.addEventListener("click", function(){
    var blob = new Blob([readRawMd()], { type: "text/markdown;charset=utf-8" });
    var a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = "shared-note.md";
    a.click();
    setTimeout(function(){ URL.revokeObjectURL(a.href); }, 1000);
  });
  document.querySelectorAll(".mn-copy-code").forEach(function(btn){
    btn.addEventListener("click", function(){
      copyText(btn.getAttribute("data-copy-code") || "", btn, "Copy");
    });
  });
})();"#;

const CAPSULE_UNLOCK_JS: &str = r##"(function(){
  "use strict";
  var root = document.documentElement;
  var unlockStage = document.getElementById("mn-unlock-stage");
  var viewerStage = document.getElementById("mn-viewer-stage");
  var unlockTimesEl = document.getElementById("mn-unlock-times");
  var viewerTimeEl = document.getElementById("mn-viewer-time");
  var passRow = document.getElementById("mn-pass-row");
  var passInput = document.getElementById("mn-pass-input");
  var unlockBtn = document.getElementById("mn-unlock-btn");
  var statusEl = document.getElementById("mn-status");
  var frame = document.getElementById("mn-frame");
  var payloadEl = document.getElementById("mn-payload");
  var titleEl = document.getElementById("mn-viewer-title");
  var btnTheme = document.getElementById("mn-toggle-theme");
  var btnPal = document.getElementById("mn-toggle-palette");
  var btnCopyMd = document.getElementById("mn-copy-md");
  var btnDownload = document.getElementById("mn-download-md");
  var decryptedPayload = null;
  var decryptedHtmlTemplate = "";
  var darkMedia = window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;

  function pad2(n){ return n < 10 ? "0" + n : String(n); }
  function resolveIanaTz(){
    try {
      if (typeof Intl !== "undefined" && Intl.DateTimeFormat) {
        return Intl.DateTimeFormat().resolvedOptions().timeZone || "";
      }
    } catch (_e) {}
    return "";
  }
  function fmtLocalTs(ms){
    var num = Number(ms);
    if (!isFinite(num) || num <= 0) return null;
    var d = new Date(num);
    if (isNaN(d.getTime())) return null;
    var iana = resolveIanaTz();
    var offRaw = d.getTimezoneOffset();
    if (!isFinite(offRaw)) {
      return d.getUTCFullYear() + "-" + pad2(d.getUTCMonth() + 1) + "-" + pad2(d.getUTCDate()) + " " + pad2(d.getUTCHours()) + ":" + pad2(d.getUTCMinutes()) + " UTC";
    }
    var east = -offRaw;
    var sign = east >= 0 ? "+" : "-";
    var abs = Math.abs(east);
    var offStr = "UTC" + sign + pad2(Math.floor(abs / 60)) + ":" + pad2(abs % 60);
    var local = d.getFullYear() + "-" + pad2(d.getMonth() + 1) + "-" + pad2(d.getDate()) + " " + pad2(d.getHours()) + ":" + pad2(d.getMinutes());
    var isUtc = /^(?:UTC|Etc\/UTC|Etc\/GMT|Etc\/Universal|GMT)$/i.test(iana);
    if (iana && !isUtc) return local + " (" + iana + ", " + offStr + ")";
    if (east === 0) return local + " (UTC)";
    return local + " (" + offStr + ")";
  }
  function escHtml(s){
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
  }
  function localizeHtmlTimestamps(html){
    var out = String(html || "").replace(
      /<time\b([^>]*?)\bdata-mn-ts="(-?\d+)"([^>]*)>[\s\S]*?<\/time>/gi,
      function(full, pre, tsStr, post){
        var f = fmtLocalTs(Number(tsStr));
        if (!f) return full;
        var pm = (pre + " " + post).match(/\bdata-mn-ts-prefix="([^"]*)"/i);
        var pref = pm ? pm[1] : "";
        return "<time" + pre + 'data-mn-ts="' + tsStr + '"' + post + ">" + escHtml((pref ? pref + " " : "") + f) + "</time>";
      }
    );
    return out.replace(
      /(<span\b[^>]*class="[^"]*\bmn-tnum\b[^"]*"[^>]*>)(Shared|Published|Updated|Expires)\s+(\d{4})-(\d{2})-(\d{2})\s+(\d{2}):(\d{2})\s+UTC(<\/span>)/gi,
      function(full, openTag, prefix, y, mo, da, hh, mm, closeTag){
        var f = fmtLocalTs(Date.UTC(+y, +mo - 1, +da, +hh, +mm));
        return f ? (openTag + escHtml(prefix + " " + f) + closeTag) : full;
      }
    );
  }
  function showErr(m){ statusEl.textContent = m; statusEl.hidden = false; }
  function clearErr(){ statusEl.textContent = ""; statusEl.hidden = true; }
  function effectiveTheme(th){
    if (th === "light" || th === "dark") return th;
    return (darkMedia && darkMedia.matches) ? "dark" : "light";
  }
  function b64uToBytes(s){
    var b64 = s.replace(/-/g, "+").replace(/_/g, "/");
    while (b64.length % 4) b64 += "=";
    var bin = window.atob(b64);
    var out = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }
  function b64ToBytes(s){
    var bin = window.atob(s);
    var out = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }
  function concat(a, b){
    var out = new Uint8Array(a.length + b.length);
    out.set(a, 0); out.set(b, a.length); return out;
  }
  function parseFragmentKey(){
    var h = (window.location.hash || "").replace(/^#/, "");
    if (!h) return null;
    var m = h.match(/(?:^|&)k=([A-Za-z0-9_-]+)/);
    if (!m) return null;
    try { return b64uToBytes(m[1]); } catch (_e) { return null; }
  }
  function rewriteFragmentLinks(html){
    return html.replace(/<a\b([^>]*?)\bhref="#([^"]*)"([^>]*)>/gi, function(_m, pre, frag, post){
      var attrs = (pre + " " + post).replace(/\s+\b(?:target|rel)=(?:"[^"]*"|'[^']*'|[^\s>]+)/gi, "").trim();
      return "<a" + (attrs ? " " + attrs : "") + ' href="about:srcdoc#' + frag + '">';
    });
  }
  function applyThemeToFrame(){
    if (!decryptedHtmlTemplate) return;
    var pal = root.getAttribute("data-palette") || "warm";
    var eff = effectiveTheme(root.getAttribute("data-theme") || "auto");
    var patched = localizeHtmlTimestamps(rewriteFragmentLinks(decryptedHtmlTemplate)).replace(/<html\b[^>]*>/i, function(tag){
      var t = tag;
      t = /data-palette=/i.test(t) ? t.replace(/data-palette="(?:warm|quartz)"/i, 'data-palette="' + pal + '"') : t.replace(/>$/, ' data-palette="' + pal + '">');
      t = /data-theme=/i.test(t) ? t.replace(/data-theme="(?:auto|light|dark)"/i, 'data-theme="' + eff + '"') : t.replace(/>$/, ' data-theme="' + eff + '">');
      return t;
    });
    frame.setAttribute("srcdoc", patched);
  }
  if (darkMedia && darkMedia.addEventListener) {
    darkMedia.addEventListener("change", function(){
      if ((root.getAttribute("data-theme") || "auto") === "auto") applyThemeToFrame();
    });
  }
  var env;
  try { env = JSON.parse(payloadEl.textContent || "{}"); } catch (_e) { showErr("Corrupted share envelope."); return; }
  var aadMeta = {};
  try { aadMeta = JSON.parse(env.aad_json || "{}"); } catch (_e) { aadMeta = {}; }
  var createdFmt = fmtLocalTs(aadMeta.created_at_ms);
  var expiresMs = env.expires_at_ms || aadMeta.expires_at_ms;
  var expiresFmt = fmtLocalTs(expiresMs);
  if (unlockTimesEl) {
    var rows = [];
    if (createdFmt) rows.push("Shared " + createdFmt);
    if (expiresFmt) rows.push("Expires " + expiresFmt);
    if (rows.length > 0) {
      unlockTimesEl.innerHTML = rows.map(function(r){ return "<div>" + escHtml(r) + "</div>"; }).join("");
      unlockTimesEl.hidden = false;
    }
  }
  if (viewerTimeEl && createdFmt) {
    viewerTimeEl.textContent = "Shared " + createdFmt;
    viewerTimeEl.hidden = false;
  }
  if (!window.crypto || !window.crypto.subtle) {
    showErr("WebCrypto API is unavailable. Open this page over HTTPS in a modern browser.");
    if (unlockBtn) unlockBtn.disabled = true;
    return;
  }
  var masterKey = parseFragmentKey();
  if (!masterKey || masterKey.length !== 32) {
    showErr("Missing decryption key in URL fragment (#k=...). Make sure the full link was copied.");
    if (unlockBtn) unlockBtn.disabled = true;
    if (passInput) passInput.disabled = true;
    return;
  }
  if (expiresMs && Date.now() >= expiresMs) {
    showErr(expiresFmt ? ("This shared link expired at " + expiresFmt + ".") : "This shared link has expired.");
    if (unlockBtn) unlockBtn.disabled = true;
    if (passInput) passInput.disabled = true;
    return;
  }
  async function tryDecrypt(password){
    clearErr();
    if (unlockBtn) unlockBtn.disabled = true;
    try {
      var enc = new TextEncoder();
      var dec = new TextDecoder("utf-8", { fatal: true });
      var salt = b64ToBytes(env.salt_b64);
      var rootSeed;
      if (env.has_password) {
        if (!password || !password.trim()) { showErr("Enter the share password."); if (unlockBtn) unlockBtn.disabled = false; return; }
        var ikm = concat(masterKey, enc.encode(password));
        var pbkdfKey = await crypto.subtle.importKey("raw", ikm, "PBKDF2", false, ["deriveBits"]);
        rootSeed = await crypto.subtle.deriveBits({ name: "PBKDF2", hash: "SHA-256", salt: salt, iterations: env.kdf_iterations }, pbkdfKey, 256);
      } else {
        var hkBase = await crypto.subtle.importKey("raw", masterKey, "HKDF", false, ["deriveBits"]);
        rootSeed = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: salt, info: enc.encode("mynote-share-v1:dek") }, hkBase, 256);
      }
      var dekBits = rootSeed;
      if (env.has_password) {
        var hkSeed = await crypto.subtle.importKey("raw", rootSeed, "HKDF", false, ["deriveBits"]);
        dekBits = await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: new Uint8Array(0), info: enc.encode("mynote-share-v1:dek") }, hkSeed, 256);
      }
      var aesKey = await crypto.subtle.importKey("raw", dekBits, { name: "AES-GCM" }, false, ["decrypt"]);
      var plainBuf = await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: b64ToBytes(env.iv_b64), additionalData: enc.encode(env.aad_json), tagLength: 128 },
        aesKey,
        b64ToBytes(env.ct_b64)
      );
      decryptedPayload = JSON.parse(dec.decode(plainBuf));
      decryptedHtmlTemplate = decryptedPayload.inner_html || "";
      if (passInput) passInput.value = "";
      var noteTitle = decryptedPayload.title || "Shared Note";
      if (titleEl) titleEl.textContent = noteTitle;
      document.title = noteTitle + " \u00b7 my-note";
      frame.setAttribute("sandbox", "allow-popups allow-popups-to-escape-sandbox");
      frame.setAttribute("referrerpolicy", "no-referrer");
      applyThemeToFrame();
      viewerStage.hidden = false;
      unlockStage.hidden = true;
    } catch (_err) {
      if (unlockBtn) unlockBtn.disabled = false;
      if (passInput) { passInput.disabled = false; passInput.focus(); }
      showErr(env.has_password ? "Wrong password or invalid key." : "Decryption failed. The link key may be invalid.");
    }
  }
  if (btnTheme) btnTheme.addEventListener("click", function(){
    var eff = effectiveTheme(root.getAttribute("data-theme") || "auto");
    root.setAttribute("data-theme", eff === "dark" ? "light" : "dark");
    applyThemeToFrame();
  });
  if (btnPal) btnPal.addEventListener("click", function(){
    var next = (root.getAttribute("data-palette") || "warm") === "warm" ? "quartz" : "warm";
    root.setAttribute("data-palette", next);
    btnPal.textContent = next === "warm" ? "Warm" : "Quartz";
    applyThemeToFrame();
  });
  if (btnCopyMd) btnCopyMd.addEventListener("click", function(){
    if (!decryptedPayload || !navigator.clipboard || !navigator.clipboard.writeText) return;
    navigator.clipboard.writeText(decryptedPayload.raw_md || "").then(function(){
      btnCopyMd.textContent = "Copied";
      setTimeout(function(){ btnCopyMd.textContent = "Copy Markdown"; }, 1600);
    }).catch(function(){
      btnCopyMd.textContent = "Copy failed";
      setTimeout(function(){ btnCopyMd.textContent = "Copy Markdown"; }, 1600);
    });
  });
  if (btnDownload) btnDownload.addEventListener("click", function(){
    if (!decryptedPayload) return;
    var blob = new Blob([decryptedPayload.raw_md || ""], { type: "text/markdown;charset=utf-8" });
    var a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = "shared-note.md";
    a.click();
    setTimeout(function(){ URL.revokeObjectURL(a.href); }, 1000);
  });
  if (env.has_password) {
    if (passRow) passRow.hidden = false;
    if (unlockBtn) unlockBtn.addEventListener("click", function(){ void tryDecrypt(passInput.value || ""); });
    if (passInput) passInput.addEventListener("keydown", function(ev){ if (ev.key === "Enter") { ev.preventDefault(); void tryDecrypt(passInput.value || ""); } });
  } else {
    void tryDecrypt(null);
  }
})();"##;

pub fn script_sha256_csp_hash(script_body: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(script_body.as_bytes());
    B64.encode(hasher.finalize())
}

fn render_toc_rail(toc: &[TocEntry], in_srcdoc_iframe: bool) -> String {
    if toc.len() < 3 {
        return String::new();
    }
    let prefix = if in_srcdoc_iframe { "about:srcdoc#" } else { "#" };
    let mut items = String::new();
    for entry in toc {
        let cls = match entry.level {
            1 => "mn-toc-l1",
            2 => "mn-toc-l2",
            _ => "mn-toc-l3",
        };
        let _ = write!(
            items,
            "<li class=\"{cls}\"><a href=\"{prefix}{}\">{}</a></li>",
            escape_attr(&entry.id),
            escape_html(&entry.text)
        );
    }
    format!("<aside class=\"mn-toc-rail\" aria-label=\"Contents\"><div class=\"mn-toc-title\">Contents</div><ul class=\"mn-toc-list\">{items}</ul></aside>")
}

fn rewrite_inner_fragment_links(html: &str) -> String {
    // Only `<a href="#...">` emitted by render_inline needs rewriting for about:srcdoc iframes.
    html.replace("<a href=\"#", "<a href=\"about:srcdoc#")
}

pub(crate) fn detect_document_html_lang(content: &str) -> &'static str {
    let mut cjk = 0u64;
    let mut ascii_alnum = 0u64;
    for ch in content.chars() {
        if ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3400}'..='\u{4DBF}').contains(&ch) {
            cjk += 1;
        } else if ch.is_ascii_alphanumeric() {
            ascii_alnum += 1;
        }
    }
    let total = cjk + ascii_alnum;
    if cjk >= 4 && total > 0 && cjk.saturating_mul(100) >= total.saturating_mul(15) {
        "zh-CN"
    } else {
        "en"
    }
}

/// Build the pure zero-script inner HTML document (used inside `<iframe sandbox>` for encrypted capsules).
pub fn build_inner_showcase_html(
    content: &str,
    lang: &str,
    theme: ShareThemePreset,
    protection: ShareProtectionMode,
    created_at_ms: i64,
    expires_at_ms: Option<i64>,
) -> (String, String) {
    let rendered = render_share_body(content, lang, false);
    let html_lang = detect_document_html_lang(content);
    let (palette, mode) = theme.html_attrs_auto();
    let has_toc = rendered.toc.len() >= 3;
    let layout_cls = if has_toc { "mn-layout has-toc" } else { "mn-layout" };
    let toc_html = render_toc_rail(&rendered.toc, true);
    let body_html = rewrite_inner_fragment_links(&rendered.html);
    let mode_badge = match protection {
        ShareProtectionMode::Public => "<span class=\"mn-badge\">Public snapshot</span>",
        ShareProtectionMode::SecretLink => "<span class=\"mn-badge mn-badge-accent\">E2EE link</span>",
        ShareProtectionMode::Password => "<span class=\"mn-badge mn-badge-amber\">Password encrypted</span>",
    };
    let expiry_text = match expires_at_ms {
        Some(ts) => render_timestamp_tag("Expires", ts),
        None => "<span>No automatic expiry</span>".to_string(),
    };
    let created_text = render_timestamp_tag("Shared", created_at_ms);
    let lang_badge = if lang.trim().is_empty() {
        "markdown".to_string()
    } else {
        escape_html(&lang.trim().to_ascii_lowercase())
    };
    let words = rendered.word_count;

    let html = format!(
        "<!DOCTYPE html>\n\
<html lang=\"{html_lang}\" data-palette=\"{palette}\" data-theme=\"{mode}\">\n\
<head>\n\
  <meta charset=\"utf-8\">\n\
  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
  <meta name=\"color-scheme\" content=\"light dark\">\n\
  <meta name=\"referrer\" content=\"no-referrer\">\n\
  <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data: blob:; base-uri 'none'; form-action 'none'\">\n\
  <title>{}</title>\n\
  <style>{SHOWCASE_CSS}</style>\n\
</head>\n\
<body>\n\
  <main class=\"{layout_cls}\">\n\
    <article class=\"mn-paper\">\n\
      <header class=\"mn-meta-row\">{mode_badge}<span class=\"mn-badge\">{lang_badge}</span>{created_text}{expiry_text}<span class=\"mn-tnum\">{words} words</span></header>\n\
      <div class=\"mn-article\">{body_html}</div>\n\
      <footer class=\"mn-footer\"><span>{SHRED_NOTICE_TEXT}</span><a class=\"mn-footer-link\" href=\"{MYNOTE_GITHUB_URL}\" target=\"_blank\" rel=\"noopener noreferrer\" aria-label=\"my-note on GitHub\">{GITHUB_ICON_FOOTER_SVG}<span>my-note</span></a></footer>\n\
    </article>\n\
    {toc_html}\n\
  </main>\n\
</body>\n\
</html>\n",
        escape_html(&rendered.title)
    );
    (html, rendered.title)
}

/// Build a self-contained public showcase HTML page with SHA-256-pinned interactive toolbar JS.
pub fn build_public_showcase_html(
    content: &str,
    lang: &str,
    theme: ShareThemePreset,
    created_at_ms: i64,
    expires_at_ms: Option<i64>,
) -> (String, String) {
    let rendered = render_share_body(content, lang, true);
    let html_lang = detect_document_html_lang(content);
    let (palette, mode) = theme.html_attrs_auto();
    let pal_label = if palette == "warm" { "Warm" } else { "Quartz" };
    let has_toc = rendered.toc.len() >= 3;
    let layout_cls = if has_toc { "mn-layout has-toc" } else { "mn-layout" };
    let toc_html = render_toc_rail(&rendered.toc, false);
    let expiry_text = match expires_at_ms {
        Some(ts) => render_timestamp_tag("Expires", ts),
        None => "<span>No automatic expiry</span>".to_string(),
    };
    let created_text = render_timestamp_tag("Shared", created_at_ms);
    let lang_badge = if lang.trim().is_empty() {
        "markdown".to_string()
    } else {
        escape_html(&lang.trim().to_ascii_lowercase())
    };
    let words = rendered.word_count;
    let raw_json_safe = serde_json::to_string(content)
        .unwrap_or_else(|_| "\"\"".to_string())
        .replace('<', "\\u003c");
    let script_hash = script_sha256_csp_hash(PUBLIC_VIEWER_JS);
    let csp = format!(
        "default-src 'none'; style-src 'unsafe-inline'; script-src 'sha256-{script_hash}'; img-src data:; base-uri 'none'; form-action 'none'"
    );

    let html = format!(
        "<!DOCTYPE html>\n\
<html lang=\"{html_lang}\" data-palette=\"{palette}\" data-theme=\"{mode}\">\n\
<head>\n\
  <meta charset=\"utf-8\">\n\
  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
  <meta name=\"color-scheme\" content=\"light dark\">\n\
  <meta name=\"referrer\" content=\"no-referrer\">\n\
  <meta name=\"robots\" content=\"noindex, nofollow, noarchive, nosnippet\">\n\
  <meta property=\"og:title\" content=\"Shared Note\">\n\
  <meta http-equiv=\"Content-Security-Policy\" content=\"{csp}\">\n\
  <title>{} · my-note</title>\n\
  <style>{SHOWCASE_CSS}</style>\n\
</head>\n\
<body>\n\
  <header class=\"mn-topbar\">\n\
    <div class=\"mn-brand\"><span class=\"mn-brand-mark\">mn</span><span class=\"mn-brand-title\">{}</span><span class=\"mn-badge\">Public snapshot</span></div>\n\
    <div class=\"mn-actions\">\n\
      <a class=\"mn-btn mn-gh-link\" href=\"{MYNOTE_GITHUB_URL}\" target=\"_blank\" rel=\"noopener noreferrer\" aria-label=\"my-note on GitHub\">{GITHUB_ICON_TOPBAR_SVG}<span class=\"mn-gh-label\">GitHub</span></a>\n\
      <button type=\"button\" id=\"mn-toggle-palette\" class=\"mn-btn\">{pal_label}</button>\n\
      <button type=\"button\" id=\"mn-toggle-theme\" class=\"mn-btn\">Theme</button>\n\
      <button type=\"button\" id=\"mn-download-md\" class=\"mn-btn\">.md</button>\n\
      <button type=\"button\" id=\"mn-copy-md\" class=\"mn-btn mn-btn-primary\">Copy Markdown</button>\n\
    </div>\n\
  </header>\n\
  <main class=\"{layout_cls}\">\n\
    <article class=\"mn-paper\">\n\
      <header class=\"mn-meta-row\"><span class=\"mn-badge\">{lang_badge}</span>{created_text}{expiry_text}<span class=\"mn-tnum\">{words} words</span></header>\n\
      <div class=\"mn-article\">{}</div>\n\
      <footer class=\"mn-footer\"><span>{SHRED_NOTICE_TEXT}</span><a class=\"mn-footer-link\" href=\"{MYNOTE_GITHUB_URL}\" target=\"_blank\" rel=\"noopener noreferrer\" aria-label=\"my-note on GitHub\">{GITHUB_ICON_FOOTER_SVG}<span>my-note</span></a></footer>\n\
    </article>\n\
    {toc_html}\n\
  </main>\n\
  <script id=\"mn-raw-md\" type=\"application/json\">{raw_json_safe}</script>\n\
  <script>{PUBLIC_VIEWER_JS}</script>\n\
</body>\n\
</html>\n",
        escape_html(&rendered.title),
        escape_html(&rendered.title),
        rendered.html
    );
    (html, rendered.title)
}

/// Build the outer zero-metadata-leak WebCrypto HTML shell embedding `envelope_json`.
pub fn build_encrypted_capsule_shell_html(
    envelope_json: &str,
    has_password: bool,
    theme: ShareThemePreset,
) -> String {
    let (palette, mode) = theme.html_attrs_auto();
    let pal_label = if palette == "warm" { "Warm" } else { "Quartz" };
    let script_hash = script_sha256_csp_hash(CAPSULE_UNLOCK_JS);
    let csp = format!(
        "default-src 'none'; connect-src 'none'; style-src 'unsafe-inline'; script-src 'sha256-{script_hash}'; img-src data: blob:; base-uri 'none'; form-action 'none'"
    );
    let heading = if has_password {
        "Password-Protected Encrypted Share"
    } else {
        "Opening Encrypted Share"
    };
    let subtitle = if has_password {
        "This snapshot is encrypted end-to-end with your link key and password (PBKDF2-HMAC-SHA256 + AES-256-GCM). Decryption happens strictly in your browser."
    } else {
        "Decrypting snapshot locally in your browser using the URL fragment key (#k=...)."
    };
    let safe_env = envelope_json.replace('<', "\\u003c");
    format!(
        "<!DOCTYPE html>\n\
<html lang=\"en\" data-palette=\"{palette}\" data-theme=\"{mode}\">\n\
<head>\n\
  <meta charset=\"utf-8\">\n\
  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
  <meta name=\"color-scheme\" content=\"light dark\">\n\
  <meta name=\"referrer\" content=\"no-referrer\">\n\
  <meta name=\"robots\" content=\"noindex, nofollow, noarchive, nosnippet\">\n\
  <meta property=\"og:title\" content=\"Encrypted Shared Note\">\n\
  <meta http-equiv=\"Content-Security-Policy\" content=\"{csp}\">\n\
  <title>Encrypted Shared Note · my-note</title>\n\
  <style>{SHOWCASE_CSS}</style>\n\
</head>\n\
<body>\n\
  <main id=\"mn-unlock-stage\" class=\"mn-unlock-wrap\">\n\
    <section class=\"mn-unlock-card\" aria-labelledby=\"mn-unlock-title\">\n\
      <h1 id=\"mn-unlock-title\">{heading}</h1>\n\
      <p class=\"mn-unlock-meta\">{subtitle}</p>\n\
      <div id=\"mn-unlock-times\" class=\"mn-unlock-times\" hidden></div>\n\
      <div id=\"mn-pass-row\" class=\"mn-field-row\" hidden>\n\
        <input id=\"mn-pass-input\" class=\"mn-input\" type=\"password\" autocomplete=\"off\" placeholder=\"Enter share password\" aria-label=\"Share password\">\n\
        <button id=\"mn-unlock-btn\" type=\"button\" class=\"mn-btn mn-btn-primary\">Unlock</button>\n\
      </div>\n\
      <p id=\"mn-status\" class=\"mn-alert\" role=\"alert\" hidden></p>\n\
      <p class=\"mn-notice\">{SHRED_NOTICE_TEXT}</p>\n\
      <footer class=\"mn-unlock-footer\"><a class=\"mn-footer-link\" href=\"{MYNOTE_GITHUB_URL}\" target=\"_blank\" rel=\"noopener noreferrer\">{GITHUB_ICON_FOOTER_SVG}<span>my-note on GitHub</span></a></footer>\n\
    </section>\n\
  </main>\n\
  <section id=\"mn-viewer-stage\" class=\"mn-viewer-shell\" hidden>\n\
    <header class=\"mn-topbar\">\n\
      <div class=\"mn-brand\"><span class=\"mn-brand-mark\">mn</span><span id=\"mn-viewer-title\" class=\"mn-brand-title\">Shared Note</span><span class=\"mn-badge mn-badge-green\">Decrypted locally</span><span id=\"mn-viewer-time\" class=\"mn-badge mn-tnum\" hidden></span></div>\n\
      <div class=\"mn-actions\">\n\
        <a class=\"mn-btn mn-gh-link\" href=\"{MYNOTE_GITHUB_URL}\" target=\"_blank\" rel=\"noopener noreferrer\" aria-label=\"my-note on GitHub\">{GITHUB_ICON_TOPBAR_SVG}<span class=\"mn-gh-label\">GitHub</span></a>\n\
        <button type=\"button\" id=\"mn-toggle-palette\" class=\"mn-btn\">{pal_label}</button>\n\
        <button type=\"button\" id=\"mn-toggle-theme\" class=\"mn-btn\">Theme</button>\n\
        <button type=\"button\" id=\"mn-download-md\" class=\"mn-btn\">.md</button>\n\
        <button type=\"button\" id=\"mn-copy-md\" class=\"mn-btn mn-btn-primary\">Copy Markdown</button>\n\
      </div>\n\
    </header>\n\
    <iframe id=\"mn-frame\" sandbox=\"allow-popups allow-popups-to-escape-sandbox\" referrerpolicy=\"no-referrer\" title=\"Shared note content\"></iframe>\n\
  </section>\n\
  <script id=\"mn-payload\" type=\"application/json\">{safe_env}</script>\n\
  <script>{CAPSULE_UNLOCK_JS}</script>\n\
</body>\n\
</html>\n"
    )
}

fn render_timestamp_tag(prefix: &str, epoch_ms: i64) -> String {
    let utc_short = format_utc_short(epoch_ms);
    let utc_iso = format_utc_iso(epoch_ms);
    format!(
        "<time class=\"mn-tnum\" datetime=\"{utc_iso}\" title=\"{prefix} {utc_short}\" data-mn-ts=\"{epoch_ms}\" data-mn-ts-prefix=\"{prefix}\">{prefix} {utc_short}</time>"
    )
}

fn civil_utc_parts(epoch_ms: i64) -> (i64, u64, u64, u64, u64, u64) {
    let secs = (epoch_ms.max(0) / 1000) as u64;
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;
    // Howard Hinnant civil-from-days algorithm (pure integer, zero chrono dependency).
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d, hour, min, sec)
}

fn format_utc_iso(epoch_ms: i64) -> String {
    let (year, m, d, hour, min, sec) = civil_utc_parts(epoch_ms);
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn format_utc_short(epoch_ms: i64) -> String {
    let (year, m, d, hour, min, _) = civil_utc_parts(epoch_ms);
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02} UTC")
}

/// Expose the exact JS sources so tests can validate CSP hash parity.
pub fn public_viewer_js() -> &'static str {
    PUBLIC_VIEWER_JS
}

pub fn capsule_unlock_js() -> &'static str {
    CAPSULE_UNLOCK_JS
}
