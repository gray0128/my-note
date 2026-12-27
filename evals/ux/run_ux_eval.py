#!/usr/bin/env python3
"""
Deterministic Plane-A UX Philosophy & Design-System Evaluator (`evals/ux/`).

Audits real repository source files against the frozen UX contract in `evals/ux/ux_principles.json`:
- UX-01: Byte-exact 64-token parity across GPUI Desktop (`theme.rs`) and Web/PWA (`web/src/tokens.css`).
- UX-02: Mathematical WCAG 2.1 AA/AAA contrast ratios across all 4 `(EditorialWarm|QuartzCool) x (Light|Dark)` palettes.
- UX-03: GPUI native optical elevation physics (100% opaque shadowed surfaces, halved-sigma blur ceilings,
         native `.inset()` specular rims, airy light scrim, ascending dark-mode luminance ladder).
- UX-04: Closed semantic control system & zero-slop static guard (zero legacy `Button::new`, zero rogue
         local `*Palette` structs, zero raw Tailwind `.shadow_*()`, zero direct `Kbd::label`,
         zero forbidden UI emojis across GPUI & Web, zero external font CDNs).
- UX-05: Interactive affordance & geometry invariants (`cursor_pointer`, `cursor_not_allowed`,
         titlebar `window.prevent_default()`, constant segmented border, concentric radius & hit-height bounds).
- UX-06: Calm-focus, IME safety, external/SVG image blocking, Web/PWA anti-FOUC `theme-init.js` parity,
         Focus Reader Tier 2 article-header redaction, and encrypted share shell `lang="en"` zero-leak.
- UX-07: Three-surface editorial typography (rem-independent integer desktop type scale, asymmetric heading
         proximity, equal-sided 1px blockquote framing, proximity-grouped panels, offline CJK/mono autospace
         and 40ic measure, zero `optimizeLegibility`, and responsive mobile share header/frontmatter rules).

Includes `--selftest` planted-mutant verification (`MUX-01`..`MUX-12`) per `eval-harness` Law 3.
Zero external dependencies (Python 3.10+ standard library).
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import sys
import tempfile
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SPEC_PATH = HERE / "ux_principles.json"

IGNORED_DIRS = frozenset({
    ".git",
    "__pycache__",
    "target",
    "node_modules",
    "dist",
    "dist-pwa",
    "pkg",
    "pkg-pwa",
    ".wrangler",
    ".vite",
    "coverage",
})


def load_spec(spec_path: Path = SPEC_PATH) -> dict[str, Any]:
    return json.loads(spec_path.read_text(encoding="utf-8"))


def iter_files(base: Path) -> list[Path]:
    if not base.is_dir():
        return []
    out: list[Path] = []
    for dirpath, dirnames, filenames in os.walk(base):
        dirnames[:] = sorted(d for d in dirnames if d not in IGNORED_DIRS)
        root_p = Path(dirpath)
        for fname in sorted(filenames):
            fp = root_p / fname
            if fp.is_file():
                out.append(fp)
    return out


def strip_rust_tests_and_comments(src: str) -> str:
    m = re.search(r"(?m)^#\[cfg\(test\)\]", src)
    prod = src[: m.start()] if m else src
    return re.sub(r"(?m)^\s*//.*$", "", prod)


def srgb_to_linear(channel_255: float) -> float:
    c = channel_255 / 255.0
    return c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4


def hex_to_rgb(hex_str: str) -> tuple[int, int, int]:
    h = hex_str.lstrip("#")
    return int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16)


def relative_luminance(hex_str: str) -> float:
    r, g, b = hex_to_rgb(hex_str)
    return 0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b)


def contrast_ratio(fg_hex: str, bg_hex: str) -> float:
    l1 = relative_luminance(fg_hex)
    l2 = relative_luminance(bg_hex)
    hi, lo = (l1, l2) if l1 >= l2 else (l2, l1)
    return (hi + 0.05) / (lo + 0.05)


def blend_rgba_over_hex(rgba: tuple[int, int, int, float], bg_hex: str) -> str:
    r, g, b, a = rgba
    br, bg, bb = hex_to_rgb(bg_hex)
    rr = round(r * a + br * (1.0 - a))
    gg = round(g * a + bg * (1.0 - a))
    bb2 = round(b * a + bb * (1.0 - a))
    return f"#{rr:02X}{gg:02X}{bb2:02X}"


def parse_desktop_palettes(theme_rs: str) -> dict[tuple[str, bool], dict[str, Any]]:
    m_fn = re.search(r"pub fn for_style\b([\s\S]*?)pub fn from_cx\b", theme_rs)
    if not m_fn:
        return {}
    block = m_fn.group(1)
    arms = re.findall(
        r"\(ThemePalette::(EditorialWarm|QuartzCool),\s*(true|false)\)\s*=>\s*\{([\s\S]*?)\n            \}",
        block,
    )
    palettes: dict[tuple[str, bool], dict[str, Any]] = {}
    for pal_name, is_dark_str, body in arms:
        vals: dict[str, Any] = {}
        for m in re.finditer(r"let\s+(\w+)\s*=\s*hex_hsla\(0x([0-9A-Fa-f]{6})\)", body):
            vals[m.group(1)] = "#" + m.group(2).upper()
        for m in re.finditer(
            r"let\s+(\w+)\s*=\s*rgba_hsla\((\d+),\s*(\d+),\s*(\d+),\s*([0-9.]+)\)", body
        ):
            vals[m.group(1)] = (int(m.group(2)), int(m.group(3)), int(m.group(4)), float(m.group(5)))
        for m in re.finditer(r"(\w+):\s*hex_hsla\(0x([0-9A-Fa-f]{6})\)", body):
            vals[m.group(1)] = "#" + m.group(2).upper()
        for m in re.finditer(
            r"(\w+):\s*rgba_hsla\((\d+),\s*(\d+),\s*(\d+),\s*([0-9.]+)\)", body
        ):
            vals[m.group(1)] = (int(m.group(2)), int(m.group(3)), int(m.group(4)), float(m.group(5)))
        palettes[(pal_name, is_dark_str == "true")] = vals
    return palettes


def parse_web_palettes(tokens_css: str) -> dict[tuple[str, bool], dict[str, str]]:
    if ':root[data-palette="quartz"]' not in tokens_css:
        return {}
    warm_chunk, rest = tokens_css.split(':root[data-palette="quartz"]', 1)
    quartz_chunk = rest.split("}", 1)[0]
    out: dict[tuple[str, bool], dict[str, str]] = {
        ("EditorialWarm", False): {},
        ("EditorialWarm", True): {},
        ("QuartzCool", False): {},
        ("QuartzCool", True): {},
    }
    for pal_name, chunk in (("EditorialWarm", warm_chunk), ("QuartzCool", quartz_chunk)):
        for m in re.finditer(r"--([a-z-]+)-(light|dark):\s*(#[0-9A-Fa-f]{6})\s*;", chunk):
            out[(pal_name, m.group(2) == "dark")][m.group(1)] = m.group(3).upper()
    return out


def parse_f32_consts(src: str) -> dict[str, float]:
    consts: dict[str, float] = {}
    for m in re.finditer(r"pub const\s+([A-Z0-9_]+)\s*:\s*f32\s*=\s*([0-9.]+)\s*;", src):
        consts[m.group(1)] = float(m.group(2))
    return consts


def parse_fn_bodies(src: str, prefix: str) -> dict[str, str]:
    bodies: dict[str, str] = {}
    for m in re.finditer(rf"pub fn\s+({prefix}[a-z0-9_]*)\b[^{{]*\{{", src):
        name = m.group(1)
        start = m.end()
        depth = 1
        i = start
        n = len(src)
        while i < n and depth > 0:
            ch = src[i]
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
            i += 1
        bodies[name] = src[start : i - 1]
    return bodies


def evaluate_repo(repo: Path, spec: dict[str, Any]) -> tuple[list[tuple[str, str]], dict[str, Any]]:
    """Run UX-01..UX-07 checks against `repo`; return `(failures, metrics)`."""
    failures: list[tuple[str, str]] = []
    contracts = spec["contracts"]
    metrics: dict[str, Any] = {
        "palettes_checked": 0,
        "parity_tokens_checked": 0,
        "wcag_pairs_checked": 0,
        "min_body_contrast": None,
        "min_ui_contrast": None,
    }

    theme_path = repo / "crates" / "mynote-desktop" / "src" / "theme.rs"
    ui_path = repo / "crates" / "mynote-desktop" / "src" / "ui.rs"
    tokens_path = repo / "web" / "src" / "tokens.css"

    if not theme_path.is_file():
        failures.append(("UX-01", "missing crates/mynote-desktop/src/theme.rs"))
        desktop_pals: dict[tuple[str, bool], dict[str, Any]] = {}
    else:
        desktop_pals = parse_desktop_palettes(theme_path.read_text(encoding="utf-8"))

    if not tokens_path.is_file():
        failures.append(("UX-01", "missing web/src/tokens.css"))
        web_pals: dict[tuple[str, bool], dict[str, str]] = {}
    else:
        web_pals = parse_web_palettes(tokens_path.read_text(encoding="utf-8"))

    expected_pals = [(p[0], bool(p[1])) for p in contracts["palettes"]]
    parity_pairs = [(a, b) for a, b in contracts["parity_tokens"]]

    # UX-01: Cross-surface 64-token parity (GPUI Desktop theme.rs === Web/PWA tokens.css)
    for key in expected_pals:
        d = desktop_pals.get(key)
        w = web_pals.get(key)
        if not d:
            failures.append(("UX-01", f"missing desktop EditorialPalette arm for {key}"))
            continue
        if not w:
            failures.append(("UX-01", f"missing web/src/tokens.css palette arm for {key}"))
            continue
        metrics["palettes_checked"] += 1
        for r_tok, c_tok in parity_pairs:
            metrics["parity_tokens_checked"] += 1
            rv = d.get(r_tok)
            cv = w.get(c_tok)
            if rv != cv:
                failures.append(
                    ("UX-01", f"token parity drift on {key} `{r_tok}`/`--{c_tok}`: desktop={rv} web={cv}")
                )

    # UX-02: Mathematical WCAG 2.1 AA/AAA contrast audit across all 4 palettes
    aaa_floor = float(contracts["wcag_contrast_floors"]["body_aaa"])
    aa_floor = float(contracts["wcag_contrast_floors"]["ui_text_aa"])
    min_body = 99.0
    min_ui = 99.0

    for key in expected_pals:
        v = desktop_pals.get(key)
        if not v:
            continue

        def check_hex_pair(label: str, fg_key: str, bg_val: Any, floor: float, is_body: bool = False) -> None:
            nonlocal min_body, min_ui
            fg = v.get(fg_key)
            if not isinstance(fg, str) or not isinstance(bg_val, str):
                failures.append(("UX-02", f"{key} `{label}` missing opaque hex token(s)"))
                return
            cr = contrast_ratio(fg, bg_val)
            metrics["wcag_pairs_checked"] += 1
            if is_body:
                min_body = min(min_body, cr)
            else:
                min_ui = min(min_ui, cr)
            if cr < floor:
                failures.append(
                    ("UX-02", f"{key} `{label}` contrast {cr:.2f}:1 ({fg} on {bg_val}) < {floor:.2f}:1")
                )

        for bg_key in ("bg", "bg_card", "bg_control", "glass_surface"):
            check_hex_pair(f"text/{bg_key}", "text", v.get(bg_key), aaa_floor, is_body=True)

        for fg_key, bg_key in (
            ("text_secondary", "bg_card"),
            ("text_secondary", "bg_elev"),
            ("text_muted", "bg_card"),
            ("text_muted", "bg"),
            ("accent_fg", "accent_solid"),
            ("accent_fg", "accent_top"),
            ("accent_fg", "accent_hover"),
            ("accent_fg", "accent_hover_top"),
            ("accent_fg", "accent_active"),
            ("red_fg", "red_solid"),
            ("red_fg", "red_solid_top"),
            ("red_fg", "red_solid_hover"),
            ("red_fg", "red_solid_active"),
            ("accent", "bg_card"),
            ("amber", "vault_card_bg"),
            ("red", "bg_card"),
            ("green", "bg_card"),
        ):
            check_hex_pair(f"{fg_key}/{bg_key}", fg_key, v.get(bg_key), aa_floor)

        bg_card = v.get("bg_card")
        if isinstance(bg_card, str):
            for fg_key, soft_key in (
                ("accent", "accent_soft"),
                ("amber", "amber_soft"),
                ("red", "red_soft"),
                ("green", "green_soft"),
            ):
                soft = v.get(soft_key)
                if isinstance(soft, tuple):
                    blended = blend_rgba_over_hex(soft, bg_card)
                    check_hex_pair(f"{fg_key}/{soft_key}@bg_card", fg_key, blended, aa_floor)
                else:
                    failures.append(("UX-02", f"{key} missing rgba token `{soft_key}`"))

    if min_body < 99.0:
        metrics["min_body_contrast"] = round(min_body, 2)
    if min_ui < 99.0:
        metrics["min_ui_contrast"] = round(min_ui, 2)

    # UX-03: GPUI optical elevation physics (opaque surfaces, luminance ladder, scrim bounds, halved-sigma + inset)
    opt = contracts["gpui_optical_bounds"]
    for key in expected_pals:
        v = desktop_pals.get(key)
        if not v:
            continue
        _, is_dark = key
        for surf in ("bg", "bg_elev", "bg_card", "bg_control", "glass_surface", "glass_surface_top", "glass_lens", "vault_card_bg"):
            val = v.get(surf)
            if not isinstance(val, str):
                failures.append(
                    ("UX-03", f"{key} shadowed surface `{surf}` must be opaque hex_hsla (100% alpha), got {val!r}")
                )
        scrim = v.get("scrim")
        if not isinstance(scrim, tuple):
            failures.append(("UX-03", f"{key} missing rgba `scrim` token"))
        else:
            sa = scrim[3]
            if is_dark:
                if not (opt["dark_scrim_min_alpha"] <= sa <= opt["dark_scrim_max_alpha"]):
                    failures.append(
                        ("UX-03", f"{key} dark scrim alpha {sa} outside [{opt['dark_scrim_min_alpha']}, {opt['dark_scrim_max_alpha']}]")
                    )
            else:
                if sa > opt["light_scrim_max_alpha"]:
                    failures.append(
                        ("UX-03", f"{key} light scrim alpha {sa} exceeds airy ceiling {opt['light_scrim_max_alpha']}")
                    )
        if all(isinstance(v.get(k), str) for k in ("bg", "bg_elev", "bg_card", "bg_control")):
            l_bg = relative_luminance(v["bg"])
            l_elev = relative_luminance(v["bg_elev"])
            l_card = relative_luminance(v["bg_card"])
            l_ctrl = relative_luminance(v["bg_control"])
            if is_dark:
                if not (l_bg < l_elev < l_card <= l_ctrl):
                    failures.append(
                        (
                            "UX-03",
                            f"{key} dark luminance ladder violated: bg={l_bg:.4f}, elev={l_elev:.4f}, card={l_card:.4f}, ctrl={l_ctrl:.4f}",
                        )
                    )
            else:
                if not (l_card > l_bg):
                    failures.append(("UX-03", f"{key} light paper bg_card must be brighter than canvas bg"))

        for rest_k, hov_k, act_k in (
            ("bg_control", "bg_control_hover", "bg_control_active"),
            ("accent_solid", "accent_hover", "accent_active"),
            ("red_solid", "red_solid_hover", "red_solid_active"),
            ("accent_soft", "accent_soft_hover", "accent_soft_active"),
            ("amber_soft", "amber_soft_hover", "amber_soft_active"),
            ("red_soft", "red_soft_hover", "red_soft_active"),
        ):
            if v.get(rest_k) == v.get(hov_k) or v.get(hov_k) == v.get(act_k):
                failures.append(("UX-03", f"{key} non-distinct Rest/Hover/Active states on ({rest_k}, {hov_k}, {act_k})"))

    if not ui_path.is_file():
        failures.append(("UX-03", "missing crates/mynote-desktop/src/ui.rs"))
        ui_prod = ""
    else:
        ui_prod = strip_rust_tests_and_comments(ui_path.read_text(encoding="utf-8"))
        shadow_fns = parse_fn_bodies(ui_prod, "shadow_")
        sigma_caps = {
            "shadow_card_rest": opt["max_card_blur_sigma_px"],
            "shadow_card_hover": opt["max_card_blur_sigma_px"],
            "shadow_card_focus": opt["max_card_blur_sigma_px"],
            "shadow_vault_card": opt["max_card_blur_sigma_px"],
            "shadow_control": opt["max_control_blur_sigma_px"],
            "shadow_control_hover": opt["max_control_blur_sigma_px"],
            "shadow_primary_cta": opt["max_control_blur_sigma_px"],
            "shadow_primary_cta_hover": opt["max_control_blur_sigma_px"],
            "shadow_segmented_lens": opt["max_control_blur_sigma_px"],
            "shadow_popover": opt["max_popover_blur_sigma_px"],
            "shadow_modal": opt["max_modal_blur_sigma_px"],
        }
        for fn_name, max_sigma in sigma_caps.items():
            body = shadow_fns.get(fn_name)
            if not body:
                failures.append(("UX-03", f"crates/mynote-desktop/src/ui.rs missing optical helper `{fn_name}`"))
                continue
            if ".inset()" not in body:
                failures.append(("UX-03", f"`{fn_name}` missing native `.inset()` curved specular rim"))
            for m_b in re.finditer(r"\.blur_radius\(px\(([0-9.]+)\)\)", body):
                sigma = float(m_b.group(1))
                if sigma > max_sigma:
                    failures.append(
                        ("UX-03", f"`{fn_name}` blur_radius sigma {sigma}px exceeds halved-sigma limit {max_sigma}px")
                    )

    # UX-04: Closed semantic control system & zero-slop static guard
    forbidden_emojis = tuple(contracts["forbidden_ui_emojis"])
    cdn_rx = re.compile(
        r"https?://(?:" + "|".join(re.escape(h) for h in contracts["forbidden_font_cdn_hosts"]) + r")\b",
        re.I,
    )
    desk_src = repo / "crates" / "mynote-desktop" / "src"
    if desk_src.is_dir():
        for rs in (p for p in iter_files(desk_src) if p.suffix == ".rs"):
            rel = rs.relative_to(repo).as_posix()
            prod = strip_rust_tests_and_comments(rs.read_text(encoding="utf-8"))
            if re.search(r"(?<![A-Za-z0-9_])Button::new\s*\(", prod):
                failures.append(("UX-04", f"{rel} uses legacy `Button::new(...)`; must use `UiButton`"))
            if re.search(r"\.\s*shadow_(?:sm|md|lg|xl|2xl)\s*\(", prod):
                failures.append(("UX-04", f"{rel} uses raw Tailwind `.shadow_*()`; must use halved-sigma helpers in `ui.rs`"))
            if rel not in {"crates/mynote-desktop/src/theme.rs", "crates/mynote-desktop/src/prefs.rs"}:
                if re.search(r"\bstruct\s+(?!CommandPalette)[A-Za-z0-9_]*Palette\b", prod):
                    failures.append(("UX-04", f"{rel} defines rogue local `*Palette` struct"))
            if rel != "crates/mynote-desktop/src/ui.rs" and re.search(r"\bKbd::label\s*\(", prod):
                failures.append(("UX-04", f"{rel} calls `Kbd::label(...)` directly; must use `ui_keycap`"))
            for emo in forbidden_emojis:
                if emo in prod:
                    failures.append(("UX-04", f"{rel} contains forbidden UI emoji {emo}"))

    web_src = repo / "web" / "src"
    if web_src.is_dir():
        for wp in (p for p in iter_files(web_src) if p.suffix in {".ts", ".tsx", ".css"}):
            rel = wp.relative_to(repo).as_posix()
            txt = wp.read_text(encoding="utf-8", errors="ignore")
            for emo in forbidden_emojis:
                if emo in txt:
                    failures.append(("UX-04", f"{rel} contains forbidden UI emoji {emo}"))
            if wp.suffix == ".css" and cdn_rx.search(txt):
                failures.append(("UX-04", f"{rel} references forbidden external font/style CDN"))
    for html in (repo / "web" / "pwa.html",):
        if html.is_file() and cdn_rx.search(html.read_text(encoding="utf-8", errors="ignore")):
            failures.append(("UX-04", f"{html.relative_to(repo).as_posix()} references forbidden external font/style CDN"))

    share_ts_dir = repo / "cloud-share" / "src"
    if share_ts_dir.is_dir():
        for sp in (p for p in iter_files(share_ts_dir) if p.suffix == ".ts"):
            rel = sp.relative_to(repo).as_posix()
            txt = sp.read_text(encoding="utf-8", errors="ignore")
            for emo in forbidden_emojis:
                if emo in txt:
                    failures.append(("UX-04", f"{rel} contains forbidden UI emoji {emo}"))
            if cdn_rx.search(txt):
                failures.append(("UX-04", f"{rel} references forbidden external font/style CDN"))

    core_share_dir = repo / "crates" / "mynote-core" / "src" / "share"
    if core_share_dir.is_dir():
        for rs in (p for p in iter_files(core_share_dir) if p.suffix == ".rs"):
            rel = rs.relative_to(repo).as_posix()
            prod = strip_rust_tests_and_comments(rs.read_text(encoding="utf-8", errors="ignore"))
            for emo in forbidden_emojis:
                if emo in prod:
                    failures.append(("UX-04", f"{rel} contains forbidden UI emoji {emo}"))
            if cdn_rx.search(prod):
                failures.append(("UX-04", f"{rel} references forbidden external font/style CDN"))

    # UX-05: Interactive affordance, titlebar protection, concentric radius & hit-height geometry
    if ui_prod:
        for req_tok, label in (
            (".cursor_pointer()", "pointer cursor on enabled controls"),
            (".cursor_not_allowed()", "not-allowed cursor on disabled controls"),
            ("window.prevent_default()", "titlebar click protection"),
            ("border_1()", "constant segmented border preventing layout jitter"),
        ):
            if req_tok not in ui_prod:
                failures.append(("UX-05", f"crates/mynote-desktop/src/ui.rs missing `{req_tok}` ({label})"))

        consts = parse_f32_consts(ui_prod)
        r_order = contracts["control_geometry_bounds"]["radius_order"]
        missing_r = [name for name in r_order if name not in consts]
        if missing_r:
            failures.append(("UX-05", f"crates/mynote-desktop/src/ui.rs missing radius constants: {missing_r}"))
        else:
            for a, b in zip(r_order, r_order[1:]):
                if not (consts[a] > consts[b]):
                    failures.append(("UX-05", f"concentric radius ladder broken: {a}={consts[a]} <= {b}={consts[b]}"))

        m_h = re.search(
            r"pub\s+(?:const\s+)?fn\s+height\(self\)\s*->\s*f32\s*\{\s*match\s+self\s*\{([\s\S]*?)\}\s*\}",
            ui_prod,
        )
        if not m_h:
            failures.append(("UX-05", "crates/mynote-desktop/src/ui.rs missing `ControlSize::height`"))
        else:
            h_body = m_h.group(1)
            geom = contracts["control_geometry_bounds"]
            for variant, min_px in (
                ("Compact", geom["min_compact_height_px"]),
                ("Medium", geom["min_medium_height_px"]),
                ("Large", geom["min_large_height_px"]),
            ):
                mv = re.search(rf"Self::{variant}\s*=>\s*([0-9.]+)", h_body)
                if not mv or float(mv.group(1)) < min_px:
                    got_h = mv.group(1) if mv else "missing"
                    failures.append(("UX-05", f"ControlSize::{variant} height {got_h} < {min_px}px"))

    # UX-06: Calm-focus, IME safety, synchronous PWA anti-FOUC bootstrap, and security-legible UX anchors
    pwa_html = repo / "web" / "pwa.html"
    if not pwa_html.is_file() or '<script src="/theme-init.js"></script>' not in pwa_html.read_text(encoding="utf-8"):
        failures.append(("UX-06", "web/pwa.html missing external `/theme-init.js` anti-FOUC bootstrap"))
    t_pwa = repo / "web" / "public-pwa" / "theme-init.js"
    if not t_pwa.is_file():
        failures.append(("UX-06", "missing web/public-pwa/theme-init.js (anti-FOUC bootstrap)"))
    else:
        t_pwa_txt = t_pwa.read_text(encoding="utf-8")
        for req_tok in (
            "color-scheme",
            "mynote.palette",
            "quartz_cool",
            'meta[name="theme-color"]',
            "#FAF8F4",
            "#171614",
            "#FAFBFD",
            "#15181E",
        ):
            if req_tok not in t_pwa_txt:
                failures.append(("UX-06", f"web/public-pwa/theme-init.js missing anti-FOUC token `{req_tok}`"))

    vim_rs = desk_src / "vim.rs"
    if not vim_rs.is_file() or "is_composing" not in strip_rust_tests_and_comments(vim_rs.read_text(encoding="utf-8")):
        failures.append(("UX-06", "crates/mynote-desktop/src/vim.rs missing `is_composing` CJK IME yield guard"))

    md_rs = desk_src / "markdown.rs"
    if not md_rs.is_file() or "is_blocked_image_uri" not in strip_rust_tests_and_comments(md_rs.read_text(encoding="utf-8")):
        failures.append(("UX-06", "crates/mynote-desktop/src/markdown.rs missing `is_blocked_image_uri` offline privacy guard"))

    theme_src = theme_path.read_text(encoding="utf-8") if theme_path.is_file() else ""
    if "colors.secondary = p.bg_control;" not in strip_rust_tests_and_comments(theme_src):
        failures.append(("UX-06", "theme.rs must map `colors.secondary = p.bg_control` (never sunken `bg_inset`)"))

    reader_rs = desk_src / "daemon_workbench" / "render_reader.rs"
    if not reader_rs.is_file():
        failures.append(("UX-06", "missing crates/mynote-desktop/src/daemon_workbench/render_reader.rs"))
    else:
        reader_prod = strip_rust_tests_and_comments(reader_rs.read_text(encoding="utf-8"))
        m_rh = re.search(
            r"fn\s+reader_has_article_header\s*\([^)]*\)\s*->\s*bool\s*\{([\s\S]*?)\}",
            reader_prod,
        )
        if not m_rh or "has_tier2_blocks" not in m_rh.group(1) or "!has_tier2_blocks" not in m_rh.group(1):
            failures.append(
                ("UX-06", "render_reader.rs `reader_has_article_header` must reject locked Tier 2 blocks (`!has_tier2_blocks`)")
            )

    showcase_rs = repo / "crates" / "mynote-core" / "src" / "share" / "showcase.rs"
    if not showcase_rs.is_file():
        failures.append(("UX-06", "missing crates/mynote-core/src/share/showcase.rs"))
        showcase_src = ""
        showcase_prod = ""
    else:
        showcase_src = showcase_rs.read_text(encoding="utf-8")
        showcase_prod = strip_rust_tests_and_comments(showcase_src)
        m_shell = re.search(
            r"pub fn build_encrypted_capsule_shell_html\b([\s\S]*?)(?:\npub fn |\Z)",
            showcase_prod,
        )
        if not m_shell:
            failures.append(("UX-06", "showcase.rs missing `build_encrypted_capsule_shell_html`"))
        else:
            shell_body = m_shell.group(1)
            if '<html lang=\\"en\\"' not in shell_body and '<html lang="en"' not in shell_body:
                failures.append(("UX-06", "showcase.rs encrypted outer shell must stay `<html lang=\"en\"`"))
            if 'lang=\\"zh-CN\\"' in shell_body or 'lang="zh-CN"' in shell_body:
                failures.append(("UX-06", "showcase.rs encrypted outer shell must never leak `lang=\"zh-CN\"`"))

    # UX-07: Three-surface editorial typography, asymmetric proximity, equal-sided quote framing & mobile share hygiene
    typo_bounds = contracts.get("typography_bounds", {})
    typo_rs = desk_src / "typography.rs"
    if not typo_rs.is_file():
        failures.append(("UX-07", "missing crates/mynote-desktop/src/typography.rs"))
    else:
        typo_prod = strip_rust_tests_and_comments(typo_rs.read_text(encoding="utf-8"))
        t_consts = parse_f32_consts(typo_prod)
        scale_spec = typo_bounds.get("desktop_type_scale_order", [])
        scale_vals: list[float] = []
        for const_name, expected_val in scale_spec:
            got_val = t_consts.get(const_name)
            if got_val is None:
                failures.append(("UX-07", f"typography.rs missing `{const_name}`"))
            else:
                if not got_val.is_integer() or got_val != float(expected_val):
                    failures.append(
                        ("UX-07", f"typography.rs `{const_name}`={got_val} must equal integer {expected_val}")
                    )
                scale_vals.append(got_val)
        if len(scale_vals) == len(scale_spec):
            for a, b in zip(scale_vals, scale_vals[1:]):
                if not (a < b):
                    failures.append(("UX-07", f"desktop type scale must strictly ascend: {scale_vals}"))

        lh_names = typo_bounds.get("desktop_line_height_order", [])
        lh_vals = [t_consts.get(n) for n in lh_names]
        if any(v is None for v in lh_vals):
            failures.append(("UX-07", f"typography.rs missing line-height constant(s): {lh_names}"))
        else:
            for a, b in zip(lh_vals, lh_vals[1:]):
                if not (a < b):  # type: ignore[operator]
                    failures.append(("UX-07", f"desktop role line-heights must strictly ascend: {lh_vals}"))

        gap_names = typo_bounds.get("desktop_proximity_gap_order", [])
        gap_vals = [t_consts.get(n) for n in gap_names]
        if any(v is None for v in gap_vals):
            failures.append(("UX-07", f"typography.rs missing proximity gap constant(s): {gap_names}"))
        else:
            for a, b in zip(gap_vals, gap_vals[1:]):
                if not (a < b):  # type: ignore[operator]
                    failures.append(("UX-07", f"desktop proximity gaps must strictly ascend: {gap_vals}"))

        lo_m, hi_m = typo_bounds.get("reader_prose_measure_range_px", [600.0, 700.0])
        prose_m = t_consts.get("MEASURE_READER_PROSE_PX")
        wide_m = t_consts.get("MEASURE_READER_WIDE_PX")
        if prose_m is None or wide_m is None:
            failures.append(("UX-07", "typography.rs missing Focus Reader measure constants"))
        elif not (lo_m <= prose_m <= hi_m and prose_m < wide_m):
            failures.append(
                ("UX-07", f"Focus Reader measure out of bounds: prose={prose_m} wide={wide_m} range=[{lo_m}, {hi_m}]")
            )

        min_ratio = float(typo_bounds.get("heading_min_top_to_bottom_ratio", 3.0))
        min_scale = float(typo_bounds.get("heading_min_body_scale", 1.0))
        max_h_lh = float(typo_bounds.get("heading_max_line_height", 1.40))
        m_hm = re.search(r"pub const fn heading_metrics\b[\s\S]*?match level\s*\{([\s\S]*?)\n    \}\n\}", typo_prod)
        if not m_hm:
            failures.append(("UX-07", "typography.rs missing `heading_metrics` match arms"))
        else:
            arms = re.findall(r"(1|2|3|_)\s*=>\s*HeadingMetrics\s*\{([\s\S]*?)\}", m_hm.group(1))
            parsed_arms: dict[str, dict[str, float]] = {}
            for arm_k, arm_body in arms:
                kv = {
                    mk.group(1): float(mk.group(2))
                    for mk in re.finditer(r"(font_scale|line_height|margin_top_px|margin_bottom_px):\s*([0-9.]+)", arm_body)
                }
                parsed_arms[arm_k] = kv
            if set(parsed_arms.keys()) != {"1", "2", "3", "_"}:
                failures.append(("UX-07", f"typography.rs `heading_metrics` missing arms: got {sorted(parsed_arms)}"))
            else:
                scales = [parsed_arms[k]["font_scale"] for k in ("1", "2", "3", "_")]
                if not (scales[0] > scales[1] > scales[2] > scales[3] >= min_scale):
                    failures.append(
                        ("UX-07", f"heading_metrics font_scale must strictly descend with floor >= {min_scale}: {scales}")
                    )
                for arm_k in ("1", "2", "3", "_"):
                    kv = parsed_arms[arm_k]
                    if kv["line_height"] > max_h_lh:
                        failures.append(
                            ("UX-07", f"heading_metrics arm `{arm_k}` line_height {kv['line_height']} > {max_h_lh}")
                        )
                    if kv["margin_bottom_px"] <= 0 or kv["margin_top_px"] < min_ratio * kv["margin_bottom_px"]:
                        failures.append(
                            (
                                "UX-07",
                                f"heading_metrics arm `{arm_k}` violates asymmetric proximity: "
                                f"top={kv['margin_top_px']} < {min_ratio} * bottom={kv['margin_bottom_px']}",
                            )
                        )

        m_bq = re.search(r"pub fn markdown_blockquote_style\b[^{]*\{([\s\S]*?)\n\}", typo_prod)
        if not m_bq or ".border_1()" not in m_bq.group(1) or ".border_l" in m_bq.group(1):
            failures.append(
                ("UX-07", "typography.rs `markdown_blockquote_style` must use equal-sided `.border_1()` without `.border_l`")
            )

    if md_rs.is_file():
        md_prod = strip_rust_tests_and_comments(md_rs.read_text(encoding="utf-8"))
        if ".with_blockquote_style(" not in md_prod:
            failures.append(("UX-07", "crates/mynote-desktop/src/markdown.rs must wire `.with_blockquote_style(...)`"))

    popover_rs = desk_src / "workbench_overlays" / "popover.rs"
    if popover_rs.is_file():
        pop_prod = strip_rust_tests_and_comments(popover_rs.read_text(encoding="utf-8"))
        if "GAP_GROUP_PX" not in pop_prod or "h(px(1.0)).bg(pal.border_subtle)" in pop_prod:
            failures.append(
                ("UX-07", "popover.rs must group sections with `GAP_GROUP_PX` and omit `h(px(1.0)).bg(pal.border_subtle)` dividers")
            )

    detail_form_rs = desk_src / "workbench_panels" / "plugins" / "detail_form.rs"
    if detail_form_rs.is_file():
        df_prod = strip_rust_tests_and_comments(detail_form_rs.read_text(encoding="utf-8"))
        if "GAP_GROUP_PX" not in df_prod or ".border_t_1()" in df_prod:
            failures.append(
                ("UX-07", "plugins/detail_form.rs must group sections with `GAP_GROUP_PX` and omit `.border_t_1()` dividers")
            )

    tokens_css = tokens_path.read_text(encoding="utf-8") if tokens_path.is_file() else ""
    pwa_css_path = repo / "web" / "src" / "pwa" / "pwa.css"
    pwa_css = pwa_css_path.read_text(encoding="utf-8") if pwa_css_path.is_file() else ""
    viewer_ts_path = repo / "cloud-share" / "src" / "viewer.ts"
    viewer_ts = viewer_ts_path.read_text(encoding="utf-8") if viewer_ts_path.is_file() else ""
    viewer_no_comments = re.sub(r"(?m)^\s*//.*$", "", viewer_ts)

    m_sc_css = re.search(r'pub const SHOWCASE_CSS: &str = r#"([\s\S]*?)"#;', showcase_src)
    showcase_css = m_sc_css.group(1) if m_sc_css else ""
    if not showcase_css:
        failures.append(("UX-07", "showcase.rs missing `pub const SHOWCASE_CSS` raw block"))

    for label, text in (
        ("web/src/tokens.css", tokens_css),
        ("web/src/pwa/pwa.css", pwa_css),
        ("showcase.rs SHOWCASE_CSS", showcase_css),
        ("cloud-share/src/viewer.ts", viewer_no_comments),
    ):
        for req_tok in ("font-kerning: normal;", "text-autospace: normal;", "text-autospace: no-autospace;"):
            if req_tok not in text:
                failures.append(("UX-07", f"{label} missing typography token `{req_tok}`"))

    for label, text in (("web/src/pwa/pwa.css", pwa_css), ("showcase.rs SHOWCASE_CSS", showcase_css)):
        for req_tok in ("max-width: min(100%, 40ic);", "tabular-nums"):
            if req_tok not in text:
                failures.append(("UX-07", f"{label} missing reading/numeral token `{req_tok}`"))

    for label, text in (("web/src/tokens.css", tokens_css), ("showcase.rs SHOWCASE_CSS", showcase_css)):
        if "text-rendering: optimizeLegibility" in text:
            failures.append(("UX-07", f"{label} must not use `text-rendering: optimizeLegibility` on body prose"))

    if "var(--text-sec)" in pwa_css:
        failures.append(("UX-07", "web/src/pwa/pwa.css contains undefined `var(--text-sec)` (use `var(--text-secondary)`)"))

    for label, text in (
        ("web/src/pwa/pwa.css", pwa_css),
        ("showcase.rs SHOWCASE_CSS", showcase_css),
        ("cloud-share/src/viewer.ts", viewer_no_comments),
    ):
        for bad_b in ("border-left", "border-inline-start"):
            if bad_b in text:
                failures.append(("UX-07", f"{label} must use equal-sided 1px borders, forbidden `{bad_b}` found"))

    for mobile_guard in (".mn-topbar .mn-badge { display: none; }", ".mn-fm-pills { display: none; }"):
        if mobile_guard not in showcase_css:
            failures.append(("UX-07", f"showcase.rs SHOWCASE_CSS missing 390px mobile overlap guard `{mobile_guard}`"))

    return failures, metrics


def copy_ux_fixture(src_repo: Path, dst: Path) -> None:
    rel_files = [
        "crates/mynote-desktop/src/theme.rs",
        "crates/mynote-desktop/src/ui.rs",
        "crates/mynote-desktop/src/vim.rs",
        "crates/mynote-desktop/src/markdown.rs",
        "crates/mynote-desktop/src/prefs.rs",
        "crates/mynote-desktop/src/typography.rs",
        "crates/mynote-desktop/src/workbench_overlays/popover.rs",
        "crates/mynote-desktop/src/workbench_panels/plugins/detail_form.rs",
        "crates/mynote-desktop/src/daemon_workbench/render_reader.rs",
        "crates/mynote-core/src/share/showcase.rs",
        "cloud-share/src/viewer.ts",
        "web/src/tokens.css",
        "web/src/pwa/pwa.css",
        "web/pwa.html",
        "web/public-pwa/theme-init.js",
    ]
    for rel in rel_files:
        sp = src_repo / rel
        if sp.is_file():
            dp = dst / rel
            dp.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(sp, dp)


def run_selftest(src_repo: Path, spec: dict[str, Any]) -> int:
    """Mutant-first verification (`MUX-01`..`MUX-12`): every planted UX regression must fail with exact code."""
    base_tmp = Path(tempfile.mkdtemp(prefix="mynote-ux-eval-selftest-"))
    try:
        clean = base_tmp / "clean"
        copy_ux_fixture(src_repo, clean)
        clean_failures, _ = evaluate_repo(clean, spec)
        if clean_failures:
            print(f"[ux-eval-selftest] FAIL: clean baseline fixture failed: {clean_failures}", file=sys.stderr)
            return 1

        mutants: list[tuple[str, str, Any]] = [
            (
                "MUX-01",
                "UX-01",
                lambda r: (r / "web/src/tokens.css").write_text(
                    (r / "web/src/tokens.css").read_text(encoding="utf-8").replace("#F5F3EE", "#F0ECE0", 1),
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-02",
                "UX-02",
                lambda r: (r / "crates/mynote-desktop/src/theme.rs").write_text(
                    (r / "crates/mynote-desktop/src/theme.rs")
                    .read_text(encoding="utf-8")
                    .replace("accent_hover: hex_hsla(0x2D6BEA)", "accent_hover: hex_hsla(0x93C5FD)", 1),
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-03",
                "UX-03",
                lambda r: (r / "crates/mynote-desktop/src/theme.rs").write_text(
                    (r / "crates/mynote-desktop/src/theme.rs")
                    .read_text(encoding="utf-8")
                    .replace("scrim: rgba_hsla(24, 23, 21, 0.18)", "scrim: rgba_hsla(24, 23, 21, 0.45)", 1),
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-04",
                "UX-03",
                lambda r: (r / "crates/mynote-desktop/src/theme.rs").write_text(
                    (r / "crates/mynote-desktop/src/theme.rs")
                    .read_text(encoding="utf-8")
                    .replace("glass_surface: hex_hsla(0xFDFCFA)", "glass_surface: rgba_hsla(253, 252, 250, 0.86)", 1),
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-05",
                "UX-04",
                lambda r: (r / "crates/mynote-desktop/src/rogue.rs").write_text(
                    'struct PanelPalette;\npub fn f() { let _ = Button::new("x").shadow_lg(); let _ = "🔒"; }\n',
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-06",
                "UX-04",
                lambda r: (r / "web/src/tokens.css").write_text(
                    (r / "web/src/tokens.css").read_text(encoding="utf-8")
                    + '\n@import url("https://fonts.googleapis.com/css2?family=Inter");\n',
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-07",
                "UX-05",
                lambda r: (r / "crates/mynote-desktop/src/ui.rs").write_text(
                    (r / "crates/mynote-desktop/src/ui.rs")
                    .read_text(encoding="utf-8")
                    .replace(".cursor_pointer()", ".cursor_default()"),
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-08",
                "UX-06",
                lambda r: (r / "web/public-pwa/theme-init.js").write_text("// drifted\n", encoding="utf-8"),
            ),
            (
                "MUX-09",
                "UX-04",
                lambda r: (r / "cloud-share/src/viewer.ts").write_text(
                    (r / "cloud-share/src/viewer.ts").read_text(encoding="utf-8")
                    + '\n// https://fonts.googleapis.com/css2?family=Inter\n',
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-10",
                "UX-06",
                lambda r: (r / "crates/mynote-core/src/share/showcase.rs").write_text(
                    (r / "crates/mynote-core/src/share/showcase.rs")
                    .read_text(encoding="utf-8")
                    .replace('<html lang=\\"en\\" data-palette=\\"{palette}\\"', '<html lang=\\"zh-CN\\" data-palette=\\"{palette}\\"', 1),
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-11",
                "UX-07",
                lambda r: (r / "crates/mynote-desktop/src/typography.rs").write_text(
                    (r / "crates/mynote-desktop/src/typography.rs")
                    .read_text(encoding="utf-8")
                    .replace("margin_top_px: 22.0", "margin_top_px: 8.0", 1),
                    encoding="utf-8",
                ),
            ),
            (
                "MUX-12",
                "UX-07",
                lambda r: (r / "crates/mynote-core/src/share/showcase.rs").write_text(
                    (r / "crates/mynote-core/src/share/showcase.rs")
                    .read_text(encoding="utf-8")
                    .replace(
                        ".mn-quote {",
                        ".mn-quote { border-left: 3px solid red;",
                        1,
                    ),
                    encoding="utf-8",
                ),
            ),
        ]

        for mutant_id, expected_code, mutate in mutants:
            mdir = base_tmp / mutant_id
            shutil.copytree(clean, mdir)
            mutate(mdir)
            got_failures, _ = evaluate_repo(mdir, spec)
            got_codes = [c for c, _ in got_failures]
            if expected_code not in got_codes:
                print(
                    f"[ux-eval-selftest] FAIL: {mutant_id} ({expected_code}) escaped! got={got_codes}",
                    file=sys.stderr,
                )
                return 1

        print(f"[ux-eval] selftest: MUX-01..MUX-{len(mutants):02d} planted UX mutants 100% caught PASS")
        return 0
    finally:
        shutil.rmtree(base_tmp, ignore_errors=True)


def main() -> int:
    parser = argparse.ArgumentParser(description="Run frozen Plane-A UX philosophy & design-system evals (UX-01..UX-07).")
    parser.add_argument("--repo", default=str(ROOT), help="Target repository root")
    parser.add_argument("--selftest", action="store_true", help="Run MUX-01..MUX-12 planted-mutant self-tests")
    parser.add_argument("--json", action="store_true", dest="as_json", help="Emit structured JSON summary")
    args = parser.parse_args()

    spec = load_spec()
    repo = Path(args.repo).resolve()

    if args.selftest:
        return run_selftest(repo, spec)

    failures, metrics = evaluate_repo(repo, spec)
    if args.as_json:
        print(
            json.dumps(
                {
                    "ok": len(failures) == 0,
                    "decision_ref": spec["decision_ref"],
                    "invariant_ref": spec["invariant_ref"],
                    "metrics": metrics,
                    "failures": [{"code": c, "detail": d} for c, d in failures],
                },
                ensure_ascii=False,
                indent=2,
            )
        )
        return 0 if not failures else 1

    if failures:
        for code, msg in failures:
            print(f"[ux-eval] FAIL {code}: {msg}", file=sys.stderr)
        return 1

    print(
        f"[ux-eval] PASS UX-01..UX-07 ("
        f"{metrics['palettes_checked']} palettes, "
        f"{metrics['parity_tokens_checked']} cross-surface parity tokens, "
        f"{metrics['wcag_pairs_checked']} WCAG pairs: "
        f"min body={metrics['min_body_contrast']}:1 AAA, min UI={metrics['min_ui_contrast']}:1 AA)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
