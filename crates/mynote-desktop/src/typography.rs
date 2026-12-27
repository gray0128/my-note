//! Single-source-of-truth desktop typography tokens, reading measures, proximity spacing,
//! and GPUI `TextViewStyle` builders for `mynote-desktop`.
//!
//! All pixel sizes are rem-independent (`window.rem_size() == px(14.0)`), avoiding
//! fractional Tailwind steps (`text_xs` = 10.5px, `text_sm` = 12.25px) on crisp desktop displays.

use gpui_kit::{FontWeight, Hsla, StyleRefinement, Styled as _, hsla, px, relative, rgb};

use crate::prefs::ThemePalette;
use crate::theme::{EditorialPalette, tnum_features};

// ---------------------------------------------------------------------------
// Desktop Type Scale (integer CSS/logical px, rem-independent)
// ---------------------------------------------------------------------------

/// Micro labels: badges, counters, keycaps, metadata chips (`11px`).
pub const SIZE_MICRO: f32 = 11.0;
/// Captions: hints, secondary descriptions, timestamps, table/reader metadata (`12px`).
pub const SIZE_CAPTION: f32 = 12.0;
/// Dense UI copy: settings labels, sidebar nav, collapsed card summaries, modal copy (`13px`).
pub const SIZE_UI: f32 = 13.0;
/// Primary body prose in stream cards & modal titles (`14px`).
pub const SIZE_BODY: f32 = 14.0;
/// Focus Reader long-form body prose (`15px`).
pub const SIZE_READER: f32 = 15.0;
/// Focus Reader standalone article display title (`22px`).
pub const SIZE_DISPLAY: f32 = 22.0;

// ---------------------------------------------------------------------------
// Role Line-Heights & Reading Measures
// ---------------------------------------------------------------------------

pub const LH_DISPLAY: f32 = 1.28;
pub const LH_HEADING: f32 = 1.32;
pub const LH_UI: f32 = 1.45;
pub const LH_CODE: f32 = 1.50;
pub const LH_BODY: f32 = 1.60;
pub const LH_READER: f32 = 1.65;

/// Comfortable Focus Reader prose column (~42 CJK / ~65ch English at `15px`).
pub const MEASURE_READER_PROSE_PX: f32 = 660.0;
/// Wider Focus Reader breakout column for code blocks & wide structured segments.
pub const MEASURE_READER_WIDE_PX: f32 = 760.0;
/// Vertical gap between Markdown paragraphs (`0.85rem` ≈ `11.9px` at `14px` rem).
pub const PARAGRAPH_GAP_REMS: f32 = 0.85;

// ---------------------------------------------------------------------------
// Proximity Spacing Tokens ("内紧外松")
// ---------------------------------------------------------------------------

/// Tight label <-> description pair (`4px`).
pub const GAP_PAIR_PX: f32 = 4.0;
/// Related control rows inside one visual group (`8px`).
pub const GAP_ROW_PX: f32 = 8.0;
/// Sibling form options within a section (`14px`).
pub const GAP_ITEM_PX: f32 = 14.0;
/// Distinct visual groups — replaces artificial `1px` horizontal dividers (`18px`).
pub const GAP_GROUP_PX: f32 = 18.0;

// ---------------------------------------------------------------------------
// Markdown Heading Scale & Proximity Metrics
// ---------------------------------------------------------------------------

/// Square hit-box size (`20×20px`) for collapsible Markdown heading chevrons in stream cards.
pub const COLLAPSIBLE_CHEVRON_BOX_PX: f32 = 20.0;

const fn centered_chevron_top_px(font_scale: f32, line_height: f32) -> f32 {
    let raw = (SIZE_BODY * font_scale * line_height - COLLAPSIBLE_CHEVRON_BOX_PX) * 0.5;
    if raw <= 0.0 {
        0.0
    } else {
        ((raw + 0.5) as u32) as f32
    }
}

/// Level-indexed Markdown heading typography and collapsible-section proximity metrics.
///
/// Every level maintains asymmetric proximity (`margin_top_px >= 3.0 * margin_bottom_px`) so
/// headings bind tightly to their own section body while clearly separating from prior content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeadingMetrics {
    pub font_scale: f32,
    pub line_height: f32,
    pub margin_top_px: f32,
    pub margin_bottom_px: f32,
    pub chevron_top_px: f32,
}

pub const fn heading_metrics(level: u8) -> HeadingMetrics {
    match level {
        1 => HeadingMetrics {
            font_scale: 1.60,
            line_height: 1.25,
            margin_top_px: 22.0,
            margin_bottom_px: 6.0,
            chevron_top_px: centered_chevron_top_px(1.60, 1.25),
        },
        2 => HeadingMetrics {
            font_scale: 1.32,
            line_height: 1.30,
            margin_top_px: 18.0,
            margin_bottom_px: 5.0,
            chevron_top_px: centered_chevron_top_px(1.32, 1.30),
        },
        3 => HeadingMetrics {
            font_scale: 1.12,
            line_height: 1.35,
            margin_top_px: 14.0,
            margin_bottom_px: 4.0,
            chevron_top_px: centered_chevron_top_px(1.12, 1.35),
        },
        _ => HeadingMetrics {
            font_scale: 1.00,
            line_height: 1.40,
            margin_top_px: 12.0,
            margin_bottom_px: 3.0,
            chevron_top_px: centered_chevron_top_px(1.00, 1.40),
        },
    }
}

// ---------------------------------------------------------------------------
// GPUI TextViewStyle Builders
// ---------------------------------------------------------------------------

/// Heading typography refinement scaled relative to `body_px` (`SIZE_BODY` in cards,
/// `SIZE_READER` in Focus Reader) and passed into `TextViewStyle::with_heading`.
///
/// Intentionally sets only typographic properties (`font_size`, `line_height`, `font_weight`)
/// and leaves padding/margin unset: `gpui-base` `BlockNode::Heading` derives `is_first`,
/// `is_last`, and `PrevBlock`-aware vertical spacing from this `font_size` and `paragraph_gap`,
/// and applies this refinement unconditionally after computing those gaps.
pub fn markdown_heading_style_for_body(level: u8, body_px: f32) -> StyleRefinement {
    let m = heading_metrics(level);
    StyleRefinement::default()
        .text_size(px((body_px * m.font_scale).round()))
        .line_height(relative(m.line_height))
        .font_weight(FontWeight::SEMIBOLD)
}

/// Heading typography refinement for default `SIZE_BODY` (`14px`) Markdown surfaces.
pub fn markdown_heading_style(level: u8) -> StyleRefinement {
    markdown_heading_style_for_body(level, SIZE_BODY)
}

/// Resolved `(foreground, background, border)` colors for Markdown inline code pills.
pub fn inline_code_colors(pal: &EditorialPalette) -> (Hsla, Hsla, Hsla) {
    let fg: Hsla = if matches!(pal.palette, ThemePalette::QuartzCool) {
        if pal.is_dark {
            pal.accent
        } else {
            // `pal.accent` (#2563EB) sits at 4.44:1 over `bg_inset` (#EBEEF3);
            // `pal.accent_hover` (#1D4ED8) stays in-palette while clearing WCAG AA (>= 4.5:1).
            pal.accent_hover
        }
    } else if pal.is_dark {
        rgb(0xE89E84).into()
    } else {
        rgb(0x9E4A2E).into()
    };
    let bg: Hsla = if pal.is_dark {
        hsla(0.0, 0.0, 1.0, 0.075)
    } else {
        pal.bg_inset
    };
    (fg, bg, pal.border_subtle)
}

/// Crisp rounded pill presentation passed into `TextViewStyle::with_inline_code_style`.
///
/// Leaves vertical padding unset so `gpui-base` centers the pill symmetrically around
/// `cap_height` with balanced descender clearance and border thickness.
pub fn inline_code_pill_style(pal: &EditorialPalette) -> StyleRefinement {
    let (fg, bg, border) = inline_code_colors(pal);
    StyleRefinement::default()
        .text_color(fg)
        .bg(bg)
        .border_1()
        .border_color(border)
        .rounded(px(4.0))
        .px(px(5.0))
}

/// Markdown table cell style enabling OpenType tabular numerals (`tnum`) for aligned columns.
pub fn markdown_table_cell_style() -> StyleRefinement {
    StyleRefinement::default().font_features(tnum_features())
}

/// Equal-sided `1px` framed blockquote card replacing `gpui-base`'s default left bar,
/// matching the Share Showcase and Mobile PWA editorial paper blockquote style.
pub fn markdown_blockquote_style(pal: &EditorialPalette) -> StyleRefinement {
    StyleRefinement::default()
        .border_1()
        .border_color(pal.border)
        .rounded(px(8.0))
        .bg(pal.bg_elev)
        .px(px(14.0))
        .py(px(10.0))
        .text_color(pal.text_secondary)
}
