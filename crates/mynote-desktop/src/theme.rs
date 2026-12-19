//! Warm Alabaster (Light) & Obsidian Carbon (Dark) editorial theme tokens and GPUI wiring.

use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::theme::{
    ActiveTheme, Theme, ThemeColor, ThemeConfig, ThemeConfigColors, ThemeMode,
};
use gpui_kit::{
    App, FontFeatures, Global, Hsla, Rgba, SharedString, Window, WindowAppearance, font, px, rgb,
};

use crate::prefs::{ThemePalette, ThemePreference};

#[derive(Clone, Copy, Debug)]
struct ActiveThemePalette(ThemePalette);

impl Global for ActiveThemePalette {}

/// Return the active desktop color-tone palette (`EditorialWarm` by default).
pub fn active_theme_palette(cx: &App) -> ThemePalette {
    cx.try_global::<ActiveThemePalette>()
        .map(|g| g.0)
        .unwrap_or_default()
}

/// Resolved desktop color palette supporting dual color tones (Warm Alabaster / Obsidian Carbon
/// and Cool Quartz / Graphite Slate) plus optical glass overlay chrome tokens.
#[derive(Clone, Copy, Debug)]
pub struct EditorialPalette {
    pub palette: ThemePalette,
    pub is_dark: bool,
    pub bg: Hsla,
    pub bg_elev: Hsla,
    pub bg_card: Hsla,
    pub bg_inset: Hsla,
    pub bg_hover: Hsla,
    pub bg_active: Hsla,
    pub bg_control: Hsla,
    pub bg_control_hover: Hsla,
    pub bg_control_active: Hsla,
    pub border: Hsla,
    pub border_subtle: Hsla,
    pub border_control: Hsla,
    pub border_control_hover: Hsla,
    pub border_focus: Hsla,
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_solid: Hsla,
    pub accent_top: Hsla,
    pub accent_hover: Hsla,
    pub accent_hover_top: Hsla,
    pub accent_active: Hsla,
    pub accent_fg: Hsla,
    pub accent_soft: Hsla,
    pub accent_soft_hover: Hsla,
    pub accent_soft_active: Hsla,
    pub green: Hsla,
    pub green_soft: Hsla,
    pub green_soft_hover: Hsla,
    pub green_soft_active: Hsla,
    pub amber: Hsla,
    pub amber_soft: Hsla,
    pub amber_soft_hover: Hsla,
    pub amber_soft_active: Hsla,
    pub red: Hsla,
    pub red_soft: Hsla,
    pub red_soft_hover: Hsla,
    pub red_soft_active: Hsla,
    pub red_solid: Hsla,
    pub red_solid_top: Hsla,
    pub red_solid_hover: Hsla,
    pub red_solid_active: Hsla,
    pub red_fg: Hsla,
    pub vault_tint: Hsla,
    pub vault_card_bg: Hsla,
    pub vault_border: Hsla,
    pub vault_glass_stripe: Hsla,
    pub glass_surface: Hsla,
    pub glass_surface_top: Hsla,
    pub glass_track: Hsla,
    pub glass_lens: Hsla,
    pub glass_rim: Hsla,
    pub glass_specular: Hsla,
    pub glass_caustic: Hsla,
    pub shadow_ring: Hsla,
    pub shadow_ink: Hsla,
    pub scrim: Hsla,
    pub image_outline: Hsla,
    pub diff_add_bg: Hsla,
    pub diff_add_fg: Hsla,
    pub diff_del_bg: Hsla,
    pub diff_del_fg: Hsla,
}

#[inline]
fn hex_hsla(hex: u32) -> Hsla {
    Hsla::from(rgb(hex))
}

#[inline]
fn rgba_hsla(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Hsla::from(Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a,
    })
}

impl EditorialPalette {
    /// Return the Warm Alabaster Light or Obsidian Carbon Dark palette.
    pub fn for_dark(is_dark: bool) -> Self {
        Self::for_style(ThemePalette::EditorialWarm, is_dark)
    }

    /// Return the resolved palette for a color-tone style and light/dark mode.
    pub fn for_style(style: ThemePalette, is_dark: bool) -> Self {
        match (style, is_dark) {
            (ThemePalette::EditorialWarm, true) => {
                let green = hex_hsla(0x52D39E);
                let green_soft = rgba_hsla(82, 211, 158, 0.13);
                let red = hex_hsla(0xF48585);
                let red_soft = rgba_hsla(244, 133, 133, 0.13);
                Self {
                    palette: ThemePalette::EditorialWarm,
                    is_dark: true,
                    bg: hex_hsla(0x111110),
                    bg_elev: hex_hsla(0x171614),
                    bg_card: hex_hsla(0x1C1B19),
                    bg_inset: hex_hsla(0x131210),
                    bg_hover: hex_hsla(0x252320),
                    bg_active: hex_hsla(0x2D2B27),
                    bg_control: hex_hsla(0x262421),
                    bg_control_hover: hex_hsla(0x312E2A),
                    bg_control_active: hex_hsla(0x1E1D1A),
                    border: hex_hsla(0x2A2825),
                    border_subtle: rgba_hsla(255, 255, 255, 0.10),
                    border_control: rgba_hsla(255, 255, 255, 0.14),
                    border_control_hover: rgba_hsla(255, 255, 255, 0.24),
                    border_focus: hex_hsla(0x7AA4CF),
                    text: hex_hsla(0xECEAE4),
                    text_secondary: hex_hsla(0xC4C0B7),
                    text_muted: hex_hsla(0xACA79D),
                    accent: hex_hsla(0x8CB4E0),
                    accent_solid: hex_hsla(0x3B6694),
                    accent_top: hex_hsla(0x446E9B),
                    accent_hover: hex_hsla(0x45719F),
                    accent_hover_top: hex_hsla(0x4774A3),
                    accent_active: hex_hsla(0x2E5278),
                    accent_fg: hex_hsla(0xFAF8F4),
                    accent_soft: rgba_hsla(140, 180, 224, 0.14),
                    accent_soft_hover: rgba_hsla(140, 180, 224, 0.22),
                    accent_soft_active: rgba_hsla(140, 180, 224, 0.30),
                    green,
                    green_soft,
                    green_soft_hover: rgba_hsla(82, 211, 158, 0.21),
                    green_soft_active: rgba_hsla(82, 211, 158, 0.29),
                    amber: hex_hsla(0xEAB350),
                    amber_soft: rgba_hsla(234, 176, 74, 0.13),
                    amber_soft_hover: rgba_hsla(234, 176, 74, 0.21),
                    amber_soft_active: rgba_hsla(234, 176, 74, 0.29),
                    red,
                    red_soft,
                    red_soft_hover: rgba_hsla(244, 133, 133, 0.21),
                    red_soft_active: rgba_hsla(244, 133, 133, 0.30),
                    red_solid: hex_hsla(0xC43B3B),
                    red_solid_top: hex_hsla(0xC93F3F),
                    red_solid_hover: hex_hsla(0xCA4040),
                    red_solid_active: hex_hsla(0xA62D2D),
                    red_fg: hex_hsla(0xFAF8F4),
                    vault_tint: rgba_hsla(234, 176, 74, 0.055),
                    vault_card_bg: hex_hsla(0x221E18),
                    vault_border: rgba_hsla(234, 179, 80, 0.34),
                    vault_glass_stripe: rgba_hsla(234, 176, 74, 0.052),
                    glass_surface: hex_hsla(0x1F1E1C),
                    glass_surface_top: hex_hsla(0x262421),
                    glass_track: rgba_hsla(255, 255, 255, 0.075),
                    glass_lens: hex_hsla(0x32302B),
                    glass_rim: rgba_hsla(255, 255, 255, 0.14),
                    glass_specular: rgba_hsla(255, 255, 255, 0.16),
                    glass_caustic: rgba_hsla(255, 255, 255, 0.06),
                    shadow_ring: rgba_hsla(255, 255, 255, 0.10),
                    shadow_ink: rgba_hsla(0, 0, 0, 1.0),
                    scrim: rgba_hsla(0, 0, 0, 0.62),
                    image_outline: rgba_hsla(255, 255, 255, 0.1),
                    diff_add_bg: green_soft,
                    diff_add_fg: green,
                    diff_del_bg: red_soft,
                    diff_del_fg: red,
                }
            }
            (ThemePalette::EditorialWarm, false) => {
                let green = hex_hsla(0x156A48);
                let green_soft = rgba_hsla(21, 106, 72, 0.09);
                let red = hex_hsla(0xB42828);
                let red_soft = rgba_hsla(180, 40, 40, 0.09);
                Self {
                    palette: ThemePalette::EditorialWarm,
                    is_dark: false,
                    bg: hex_hsla(0xF5F3EE),
                    bg_elev: hex_hsla(0xFAF8F4),
                    bg_card: hex_hsla(0xFFFFFF),
                    bg_inset: hex_hsla(0xEFECE5),
                    bg_hover: hex_hsla(0xEAE6DC),
                    bg_active: hex_hsla(0xE3DFD3),
                    bg_control: hex_hsla(0xFFFFFF),
                    bg_control_hover: hex_hsla(0xF6F4EE),
                    bg_control_active: hex_hsla(0xEBE7DD),
                    border: hex_hsla(0xDDD7CB),
                    border_subtle: rgba_hsla(24, 23, 21, 0.085),
                    border_control: rgba_hsla(24, 23, 21, 0.14),
                    border_control_hover: rgba_hsla(24, 23, 21, 0.24),
                    border_focus: hex_hsla(0x3C6791),
                    text: hex_hsla(0x181715),
                    text_secondary: hex_hsla(0x4A463F),
                    text_muted: hex_hsla(0x656056),
                    accent: hex_hsla(0x2E5A88),
                    accent_solid: hex_hsla(0x2B527A),
                    accent_top: hex_hsla(0x386694),
                    accent_hover: hex_hsla(0x224364),
                    accent_hover_top: hex_hsla(0x2E5882),
                    accent_active: hex_hsla(0x1A344F),
                    accent_fg: hex_hsla(0xFFFFFF),
                    accent_soft: rgba_hsla(46, 90, 136, 0.10),
                    accent_soft_hover: rgba_hsla(46, 90, 136, 0.16),
                    accent_soft_active: rgba_hsla(46, 90, 136, 0.23),
                    green,
                    green_soft,
                    green_soft_hover: rgba_hsla(21, 106, 72, 0.15),
                    green_soft_active: rgba_hsla(21, 106, 72, 0.22),
                    amber: hex_hsla(0x8F5100),
                    amber_soft: rgba_hsla(180, 105, 8, 0.09),
                    amber_soft_hover: rgba_hsla(180, 105, 8, 0.16),
                    amber_soft_active: rgba_hsla(180, 105, 8, 0.24),
                    red,
                    red_soft,
                    red_soft_hover: rgba_hsla(180, 40, 40, 0.16),
                    red_soft_active: rgba_hsla(180, 40, 40, 0.24),
                    red_solid: hex_hsla(0xB42828),
                    red_solid_top: hex_hsla(0xC93636),
                    red_solid_hover: hex_hsla(0x9C2020),
                    red_solid_active: hex_hsla(0x821919),
                    red_fg: hex_hsla(0xFFFFFF),
                    vault_tint: rgba_hsla(180, 105, 8, 0.045),
                    vault_card_bg: hex_hsla(0xFCF8F0),
                    vault_border: rgba_hsla(143, 81, 0, 0.35),
                    vault_glass_stripe: rgba_hsla(180, 105, 8, 0.045),
                    glass_surface: hex_hsla(0xFDFCFA),
                    glass_surface_top: hex_hsla(0xFFFFFF),
                    glass_track: rgba_hsla(24, 23, 21, 0.06),
                    glass_lens: hex_hsla(0xFFFFFF),
                    glass_rim: rgba_hsla(24, 23, 21, 0.11),
                    glass_specular: rgba_hsla(255, 255, 255, 0.92),
                    glass_caustic: rgba_hsla(255, 255, 255, 0.65),
                    shadow_ring: rgba_hsla(24, 23, 21, 0.08),
                    shadow_ink: rgba_hsla(24, 23, 21, 1.0),
                    scrim: rgba_hsla(24, 23, 21, 0.18),
                    image_outline: rgba_hsla(0, 0, 0, 0.1),
                    diff_add_bg: green_soft,
                    diff_add_fg: green,
                    diff_del_bg: red_soft,
                    diff_del_fg: red,
                }
            }
            (ThemePalette::QuartzCool, true) => {
                let green = hex_hsla(0x34D399);
                let green_soft = rgba_hsla(52, 211, 153, 0.13);
                let red = hex_hsla(0xF87171);
                let red_soft = rgba_hsla(248, 113, 113, 0.13);
                Self {
                    palette: ThemePalette::QuartzCool,
                    is_dark: true,
                    bg: hex_hsla(0x0F1115),
                    bg_elev: hex_hsla(0x15181E),
                    bg_card: hex_hsla(0x1B1F27),
                    bg_inset: hex_hsla(0x11141A),
                    bg_hover: hex_hsla(0x232834),
                    bg_active: hex_hsla(0x2B3140),
                    bg_control: hex_hsla(0x232834),
                    bg_control_hover: hex_hsla(0x2D3445),
                    bg_control_active: hex_hsla(0x1A1E27),
                    border: hex_hsla(0x29303D),
                    border_subtle: rgba_hsla(255, 255, 255, 0.10),
                    border_control: rgba_hsla(255, 255, 255, 0.14),
                    border_control_hover: rgba_hsla(255, 255, 255, 0.24),
                    border_focus: hex_hsla(0x60A5FA),
                    text: hex_hsla(0xECEFF5),
                    text_secondary: hex_hsla(0xC0C6D4),
                    text_muted: hex_hsla(0x9AA2B2),
                    accent: hex_hsla(0x60A5FA),
                    accent_solid: hex_hsla(0x2563EB),
                    accent_top: hex_hsla(0x2A68EA),
                    accent_hover: hex_hsla(0x2D6BEA),
                    accent_hover_top: hex_hsla(0x2E6CEB),
                    accent_active: hex_hsla(0x1D4ED8),
                    accent_fg: hex_hsla(0xFFFFFF),
                    accent_soft: rgba_hsla(96, 165, 250, 0.14),
                    accent_soft_hover: rgba_hsla(96, 165, 250, 0.19),
                    accent_soft_active: rgba_hsla(96, 165, 250, 0.28),
                    green,
                    green_soft,
                    green_soft_hover: rgba_hsla(52, 211, 153, 0.21),
                    green_soft_active: rgba_hsla(52, 211, 153, 0.29),
                    amber: hex_hsla(0xFBBF24),
                    amber_soft: rgba_hsla(251, 191, 36, 0.13),
                    amber_soft_hover: rgba_hsla(251, 191, 36, 0.21),
                    amber_soft_active: rgba_hsla(251, 191, 36, 0.29),
                    red,
                    red_soft,
                    red_soft_hover: rgba_hsla(248, 113, 113, 0.18),
                    red_soft_active: rgba_hsla(248, 113, 113, 0.28),
                    red_solid: hex_hsla(0xC92A2A),
                    red_solid_top: hex_hsla(0xD63434),
                    red_solid_hover: hex_hsla(0xD43232),
                    red_solid_active: hex_hsla(0xB91C1C),
                    red_fg: hex_hsla(0xFFFFFF),
                    vault_tint: rgba_hsla(251, 191, 36, 0.055),
                    vault_card_bg: hex_hsla(0x20201B),
                    vault_border: rgba_hsla(251, 191, 36, 0.34),
                    vault_glass_stripe: rgba_hsla(251, 191, 36, 0.052),
                    glass_surface: hex_hsla(0x1D212A),
                    glass_surface_top: hex_hsla(0x242935),
                    glass_track: rgba_hsla(255, 255, 255, 0.075),
                    glass_lens: hex_hsla(0x2D3342),
                    glass_rim: rgba_hsla(255, 255, 255, 0.15),
                    glass_specular: rgba_hsla(255, 255, 255, 0.17),
                    glass_caustic: rgba_hsla(255, 255, 255, 0.06),
                    shadow_ring: rgba_hsla(255, 255, 255, 0.10),
                    shadow_ink: rgba_hsla(0, 0, 0, 1.0),
                    scrim: rgba_hsla(4, 6, 12, 0.62),
                    image_outline: rgba_hsla(255, 255, 255, 0.1),
                    diff_add_bg: green_soft,
                    diff_add_fg: green,
                    diff_del_bg: red_soft,
                    diff_del_fg: red,
                }
            }
            (ThemePalette::QuartzCool, false) => {
                let green = hex_hsla(0x136F4A);
                let green_soft = rgba_hsla(19, 111, 74, 0.09);
                let red = hex_hsla(0xBE2626);
                let red_soft = rgba_hsla(190, 38, 38, 0.09);
                Self {
                    palette: ThemePalette::QuartzCool,
                    is_dark: false,
                    bg: hex_hsla(0xF4F6F9),
                    bg_elev: hex_hsla(0xFAFBFD),
                    bg_card: hex_hsla(0xFFFFFF),
                    bg_inset: hex_hsla(0xEBEEF3),
                    bg_hover: hex_hsla(0xE3E7EE),
                    bg_active: hex_hsla(0xD9DFE8),
                    bg_control: hex_hsla(0xFFFFFF),
                    bg_control_hover: hex_hsla(0xF3F5F9),
                    bg_control_active: hex_hsla(0xE5E9F1),
                    border: hex_hsla(0xD5DCE6),
                    border_subtle: rgba_hsla(15, 23, 42, 0.085),
                    border_control: rgba_hsla(15, 23, 42, 0.14),
                    border_control_hover: rgba_hsla(15, 23, 42, 0.24),
                    border_focus: hex_hsla(0x2563EB),
                    text: hex_hsla(0x12151C),
                    text_secondary: hex_hsla(0x434956),
                    text_muted: hex_hsla(0x646B7A),
                    accent: hex_hsla(0x2563EB),
                    accent_solid: hex_hsla(0x2563EB),
                    accent_top: hex_hsla(0x2E6CF0),
                    accent_hover: hex_hsla(0x1D4ED8),
                    accent_hover_top: hex_hsla(0x2C60E6),
                    accent_active: hex_hsla(0x1E40AF),
                    accent_fg: hex_hsla(0xFFFFFF),
                    accent_soft: rgba_hsla(37, 99, 235, 0.09),
                    accent_soft_hover: rgba_hsla(37, 99, 235, 0.14),
                    accent_soft_active: rgba_hsla(37, 99, 235, 0.22),
                    green,
                    green_soft,
                    green_soft_hover: rgba_hsla(19, 111, 74, 0.15),
                    green_soft_active: rgba_hsla(19, 111, 74, 0.22),
                    amber: hex_hsla(0x9A4D00),
                    amber_soft: rgba_hsla(180, 95, 6, 0.09),
                    amber_soft_hover: rgba_hsla(180, 95, 6, 0.16),
                    amber_soft_active: rgba_hsla(180, 95, 6, 0.24),
                    red,
                    red_soft,
                    red_soft_hover: rgba_hsla(190, 38, 38, 0.16),
                    red_soft_active: rgba_hsla(190, 38, 38, 0.24),
                    red_solid: hex_hsla(0xBE2626),
                    red_solid_top: hex_hsla(0xD43535),
                    red_solid_hover: hex_hsla(0xA11E1E),
                    red_solid_active: hex_hsla(0x841A1A),
                    red_fg: hex_hsla(0xFFFFFF),
                    vault_tint: rgba_hsla(180, 95, 6, 0.045),
                    vault_card_bg: hex_hsla(0xFCF9F2),
                    vault_border: rgba_hsla(154, 77, 0, 0.34),
                    vault_glass_stripe: rgba_hsla(154, 77, 0, 0.045),
                    glass_surface: hex_hsla(0xFFFFFF),
                    glass_surface_top: hex_hsla(0xFFFFFF),
                    glass_track: rgba_hsla(15, 23, 42, 0.065),
                    glass_lens: hex_hsla(0xFFFFFF),
                    glass_rim: rgba_hsla(15, 23, 42, 0.11),
                    glass_specular: rgba_hsla(255, 255, 255, 0.96),
                    glass_caustic: rgba_hsla(255, 255, 255, 0.70),
                    shadow_ring: rgba_hsla(15, 23, 42, 0.08),
                    shadow_ink: rgba_hsla(15, 23, 42, 1.0),
                    scrim: rgba_hsla(15, 23, 42, 0.18),
                    image_outline: rgba_hsla(0, 0, 0, 0.1),
                    diff_add_bg: green_soft,
                    diff_add_fg: green,
                    diff_del_bg: red_soft,
                    diff_del_fg: red,
                }
            }
        }
    }

    /// Resolve the active palette from GPUI's global `Theme` and color-tone style.
    pub fn from_cx(cx: &App) -> Self {
        let is_dark = cx.has_global::<Theme>() && cx.theme().mode.is_dark();
        Self::for_style(active_theme_palette(cx), is_dark)
    }
}

/// Enable OpenType tabular numerals (`tnum`) for aligned counters, timestamps, and badges.
pub fn tnum_features() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
}

pub fn resolve_mono_font_family(cx: &App) -> SharedString {
    if cfg!(target_family = "wasm") && cx.text_system().all_font_names().is_empty() {
        return ".SystemUIFont".into();
    }
    let text_system = cx.text_system();
    let missing = text_system.resolve_font(&font("__mynote_missing_font_probe__"));
    let candidates = [
        "SF Mono",
        "JetBrains Mono",
        "Cascadia Mono",
        "Menlo",
        "Monaco",
        "Consolas",
        "DejaVu Sans Mono",
        "Noto Sans Mono",
    ];
    for candidate in candidates {
        if text_system.resolve_font(&font(candidate)) != missing {
            return SharedString::from(candidate);
        }
    }
    ".SystemUIFont".into()
}

fn opt_str(s: &str) -> Option<SharedString> {
    Some(SharedString::from(s.to_owned()))
}

fn populate_config_colors(colors: &mut ThemeConfigColors, style: ThemePalette, is_dark: bool) {
    if style == ThemePalette::QuartzCool {
        if is_dark {
            colors.background = opt_str("#0F1115");
            colors.foreground = opt_str("#ECEFF5");
            colors.border = opt_str("#29303D");
            colors.input = opt_str("#323A4A");
            colors.ring = opt_str("#60A5FA");
            colors.caret = opt_str("#60A5FA");
            colors.selection = opt_str("#60A5FA3D");

            colors.primary = opt_str("#2563EB");
            colors.primary_foreground = opt_str("#F8FAFC");
            colors.primary_hover = opt_str("#3B82F6");
            colors.primary_active = opt_str("#1D4ED8");

            colors.secondary = opt_str("#232834");
            colors.secondary_foreground = opt_str("#ECEFF5");
            colors.secondary_hover = opt_str("#2B3140");
            colors.secondary_active = opt_str("#343B4D");

            colors.accent = opt_str("#232834");
            colors.accent_foreground = opt_str("#ECEFF5");
            colors.muted = opt_str("#15181E");
            colors.muted_foreground = opt_str("#9AA2B2");

            colors.popover = opt_str("#1B1F27");
            colors.popover_foreground = opt_str("#ECEFF5");
            colors.accordion = opt_str("#1B1F27");
            colors.group_box = opt_str("#15181E");
            colors.group_box_foreground = opt_str("#ECEFF5");

            colors.danger = opt_str("#F87171");
            colors.danger_foreground = opt_str("#0F1115");
            colors.danger_hover = opt_str("#FCA5A5");
            colors.danger_active = opt_str("#EF4444");

            colors.success = opt_str("#34D399");
            colors.success_foreground = opt_str("#0F1115");
            colors.success_hover = opt_str("#6EE7B7");
            colors.success_active = opt_str("#10B981");

            colors.warning = opt_str("#FBBF24");
            colors.warning_foreground = opt_str("#0F1115");
            colors.warning_hover = opt_str("#FCD34D");
            colors.warning_active = opt_str("#F59E0B");

            colors.info = opt_str("#60A5FA");
            colors.info_foreground = opt_str("#0F1115");
            colors.info_hover = opt_str("#93C5FD");
            colors.info_active = opt_str("#3B82F6");

            colors.link = opt_str("#60A5FA");
            colors.link_hover = opt_str("#93C5FD");
            colors.link_active = opt_str("#3B82F6");

            colors.sidebar = opt_str("#15181E");
            colors.sidebar_border = opt_str("#29303D");
            colors.sidebar_foreground = opt_str("#C0C6D4");
            colors.sidebar_accent = opt_str("#232834");
            colors.sidebar_accent_foreground = opt_str("#ECEFF5");
            colors.sidebar_primary = opt_str("#2563EB");
            colors.sidebar_primary_foreground = opt_str("#F8FAFC");

            colors.list = opt_str("#15181E");
            colors.list_even = opt_str("#15181E");
            colors.list_head = opt_str("#11141A");
            colors.list_hover = opt_str("#232834");
            colors.list_active = opt_str("#2B3140");
            colors.list_active_border = opt_str("#60A5FA");
            colors.list_highlight_foreground = opt_str("#60A5FA");

            colors.tab = opt_str("#0F111500");
            colors.tab_bar = opt_str("#15181E");
            colors.tab_bar_segmented = opt_str("#11141A");
            colors.tab_foreground = opt_str("#9AA2B2");
            colors.tab_active = opt_str("#2A303D");
            colors.tab_active_foreground = opt_str("#ECEFF5");

            colors.title_bar = opt_str("#15181E");
            colors.title_bar_border = opt_str("#29303D");
            colors.status_bar = opt_str("#15181E");
            colors.status_bar_border = opt_str("#29303D");

            colors.scrollbar = opt_str("#0F111500");
            colors.scrollbar_thumb = opt_str("#FFFFFF29");
            colors.scrollbar_thumb_hover = opt_str("#FFFFFF4D");

            colors.switch = opt_str("#2B3140");
            colors.switch_thumb = opt_str("#ECEFF5");
            colors.skeleton = opt_str("#232834");
            colors.overlay = opt_str("#04060C85");
            colors.window_border = opt_str("#29303D");
            colors.drag_border = opt_str("#60A5FA");
            colors.drop_target = opt_str("#60A5FA33");

            colors.button = opt_str("#1B1F27");
            colors.button_foreground = opt_str("#ECEFF5");
            colors.button_hover = opt_str("#232834");
            colors.button_active = opt_str("#2B3140");
            colors.button_primary = opt_str("#2563EB");
            colors.button_primary_foreground = opt_str("#F8FAFC");
            colors.button_primary_hover = opt_str("#3B82F6");
            colors.button_primary_active = opt_str("#1D4ED8");
            colors.button_secondary = opt_str("#232834");
            colors.button_secondary_foreground = opt_str("#ECEFF5");
            colors.button_secondary_hover = opt_str("#2B3140");
            colors.button_secondary_active = opt_str("#343B4D");
            colors.button_danger = opt_str("#F8717121");
            colors.button_danger_foreground = opt_str("#F87171");
            colors.button_danger_hover = opt_str("#F8717133");
            colors.button_danger_active = opt_str("#F8717147");
        } else {
            colors.background = opt_str("#F4F6F9");
            colors.foreground = opt_str("#12151C");
            colors.border = opt_str("#D5DCE6");
            colors.input = opt_str("#CBD3DF");
            colors.ring = opt_str("#2563EB");
            colors.caret = opt_str("#2563EB");
            colors.selection = opt_str("#2563EB26");

            colors.primary = opt_str("#2563EB");
            colors.primary_foreground = opt_str("#FFFFFF");
            colors.primary_hover = opt_str("#1D4ED8");
            colors.primary_active = opt_str("#1E40AF");

            colors.secondary = opt_str("#EBEEF3");
            colors.secondary_foreground = opt_str("#12151C");
            colors.secondary_hover = opt_str("#E3E7EE");
            colors.secondary_active = opt_str("#D9DFE8");

            colors.accent = opt_str("#E3E7EE");
            colors.accent_foreground = opt_str("#12151C");
            colors.muted = opt_str("#EBEEF3");
            colors.muted_foreground = opt_str("#646B7A");

            colors.popover = opt_str("#FAFBFD");
            colors.popover_foreground = opt_str("#12151C");
            colors.accordion = opt_str("#FFFFFF");
            colors.group_box = opt_str("#FAFBFD");
            colors.group_box_foreground = opt_str("#12151C");

            colors.danger = opt_str("#BE2626");
            colors.danger_foreground = opt_str("#FFFFFF");
            colors.danger_hover = opt_str("#9F1F1F");
            colors.danger_active = opt_str("#841A1A");

            colors.success = opt_str("#136F4A");
            colors.success_foreground = opt_str("#FFFFFF");
            colors.success_hover = opt_str("#0F5A3C");
            colors.success_active = opt_str("#0C4730");

            colors.warning = opt_str("#9A4D00");
            colors.warning_foreground = opt_str("#FFFFFF");
            colors.warning_hover = opt_str("#7F3F00");
            colors.warning_active = opt_str("#663200");

            colors.info = opt_str("#2563EB");
            colors.info_foreground = opt_str("#FFFFFF");
            colors.info_hover = opt_str("#1D4ED8");
            colors.info_active = opt_str("#1E40AF");

            colors.link = opt_str("#2563EB");
            colors.link_hover = opt_str("#1D4ED8");
            colors.link_active = opt_str("#1E40AF");

            colors.sidebar = opt_str("#FAFBFD");
            colors.sidebar_border = opt_str("#D5DCE6");
            colors.sidebar_foreground = opt_str("#434956");
            colors.sidebar_accent = opt_str("#E3E7EE");
            colors.sidebar_accent_foreground = opt_str("#12151C");
            colors.sidebar_primary = opt_str("#2563EB");
            colors.sidebar_primary_foreground = opt_str("#FFFFFF");

            colors.list = opt_str("#FAFBFD");
            colors.list_even = opt_str("#FAFBFD");
            colors.list_head = opt_str("#EBEEF3");
            colors.list_hover = opt_str("#E3E7EE");
            colors.list_active = opt_str("#D9DFE8");
            colors.list_active_border = opt_str("#2563EB");
            colors.list_highlight_foreground = opt_str("#2563EB");

            colors.tab = opt_str("#F4F6F900");
            colors.tab_bar = opt_str("#EBEEF3");
            colors.tab_bar_segmented = opt_str("#E5E9F0");
            colors.tab_foreground = opt_str("#646B7A");
            colors.tab_active = opt_str("#FFFFFF");
            colors.tab_active_foreground = opt_str("#12151C");

            colors.title_bar = opt_str("#FAFBFD");
            colors.title_bar_border = opt_str("#D5DCE6");
            colors.status_bar = opt_str("#FAFBFD");
            colors.status_bar_border = opt_str("#D5DCE6");

            colors.scrollbar = opt_str("#F4F6F900");
            colors.scrollbar_thumb = opt_str("#0F172A29");
            colors.scrollbar_thumb_hover = opt_str("#0F172A4D");

            colors.switch = opt_str("#CBD3DF");
            colors.switch_thumb = opt_str("#FFFFFF");
            colors.skeleton = opt_str("#E3E7EE");
            colors.overlay = opt_str("#0F172A2E");
            colors.window_border = opt_str("#D5DCE6");
            colors.drag_border = opt_str("#2563EB");
            colors.drop_target = opt_str("#2563EB24");

            colors.button = opt_str("#FFFFFF");
            colors.button_foreground = opt_str("#12151C");
            colors.button_hover = opt_str("#E3E7EE");
            colors.button_active = opt_str("#D9DFE8");
            colors.button_primary = opt_str("#2563EB");
            colors.button_primary_foreground = opt_str("#FFFFFF");
            colors.button_primary_hover = opt_str("#1D4ED8");
            colors.button_primary_active = opt_str("#1E40AF");
            colors.button_secondary = opt_str("#EBEEF3");
            colors.button_secondary_foreground = opt_str("#12151C");
            colors.button_secondary_hover = opt_str("#E3E7EE");
            colors.button_secondary_active = opt_str("#D9DFE8");
            colors.button_danger = opt_str("#BE262617");
            colors.button_danger_foreground = opt_str("#BE2626");
            colors.button_danger_hover = opt_str("#BE262624");
            colors.button_danger_active = opt_str("#BE262633");
        }
        return;
    }

    if is_dark {
        colors.background = opt_str("#111110");
        colors.foreground = opt_str("#ECEAE4");
        colors.border = opt_str("#2A2825");
        colors.input = opt_str("#34312D");
        colors.ring = opt_str("#7AA4CF");
        colors.caret = opt_str("#8CB4E0");
        colors.selection = opt_str("#8CB4E03D");

        colors.primary = opt_str("#3B6694");
        colors.primary_foreground = opt_str("#FAF8F4");
        colors.primary_hover = opt_str("#4976A6");
        colors.primary_active = opt_str("#2F547B");

        colors.secondary = opt_str("#252320");
        colors.secondary_foreground = opt_str("#ECEAE4");
        colors.secondary_hover = opt_str("#2D2B27");
        colors.secondary_active = opt_str("#383631");

        colors.accent = opt_str("#252320");
        colors.accent_foreground = opt_str("#ECEAE4");
        colors.muted = opt_str("#171614");
        colors.muted_foreground = opt_str("#ACA79D");

        colors.popover = opt_str("#171614");
        colors.popover_foreground = opt_str("#ECEAE4");
        colors.accordion = opt_str("#1C1B19");
        colors.group_box = opt_str("#171614");
        colors.group_box_foreground = opt_str("#ECEAE4");

        colors.danger = opt_str("#F48585");
        colors.danger_foreground = opt_str("#111110");
        colors.danger_hover = opt_str("#F69999");
        colors.danger_active = opt_str("#E06D6D");

        colors.success = opt_str("#52D39E");
        colors.success_foreground = opt_str("#111110");
        colors.success_hover = opt_str("#69DBA9");
        colors.success_active = opt_str("#3DBB88");

        colors.warning = opt_str("#EAB350");
        colors.warning_foreground = opt_str("#111110");
        colors.warning_hover = opt_str("#F0C06B");
        colors.warning_active = opt_str("#D49C39");

        colors.info = opt_str("#8CB4E0");
        colors.info_foreground = opt_str("#111110");
        colors.info_hover = opt_str("#A2C3E8");
        colors.info_active = opt_str("#749EC9");

        colors.link = opt_str("#8CB4E0");
        colors.link_hover = opt_str("#A7C7EA");
        colors.link_active = opt_str("#7AA4CF");

        colors.sidebar = opt_str("#171614");
        colors.sidebar_border = opt_str("#2A2825");
        colors.sidebar_foreground = opt_str("#C4C0B7");
        colors.sidebar_accent = opt_str("#252320");
        colors.sidebar_accent_foreground = opt_str("#ECEAE4");
        colors.sidebar_primary = opt_str("#3B6694");
        colors.sidebar_primary_foreground = opt_str("#FAF8F4");

        colors.list = opt_str("#171614");
        colors.list_even = opt_str("#171614");
        colors.list_head = opt_str("#131210");
        colors.list_hover = opt_str("#252320");
        colors.list_active = opt_str("#2D2B27");
        colors.list_active_border = opt_str("#7AA4CF");
        colors.list_highlight_foreground = opt_str("#8CB4E0");

        colors.tab = opt_str("#11111000");
        colors.tab_bar = opt_str("#171614");
        colors.tab_bar_segmented = opt_str("#111110");
        colors.tab_foreground = opt_str("#ACA79D");
        colors.tab_active = opt_str("#1C1B19");
        colors.tab_active_foreground = opt_str("#ECEAE4");

        colors.title_bar = opt_str("#171614");
        colors.title_bar_border = opt_str("#2A2825");
        colors.status_bar = opt_str("#171614");
        colors.status_bar_border = opt_str("#2A2825");

        colors.scrollbar = opt_str("#11111000");
        colors.scrollbar_thumb = opt_str("#FFFFFF29");
        colors.scrollbar_thumb_hover = opt_str("#FFFFFF4D");

        colors.switch = opt_str("#2D2B27");
        colors.switch_thumb = opt_str("#ECEAE4");
        colors.skeleton = opt_str("#252320");
        colors.overlay = opt_str("#00000080");
        colors.window_border = opt_str("#2A2825");
        colors.drag_border = opt_str("#7AA4CF");
        colors.drop_target = opt_str("#8CB4E033");

        colors.button = opt_str("#1C1B19");
        colors.button_foreground = opt_str("#ECEAE4");
        colors.button_hover = opt_str("#252320");
        colors.button_active = opt_str("#2D2B27");
        colors.button_primary = opt_str("#3B6694");
        colors.button_primary_foreground = opt_str("#FAF8F4");
        colors.button_primary_hover = opt_str("#4976A6");
        colors.button_primary_active = opt_str("#2F547B");
        colors.button_secondary = opt_str("#252320");
        colors.button_secondary_foreground = opt_str("#ECEAE4");
        colors.button_secondary_hover = opt_str("#2D2B27");
        colors.button_secondary_active = opt_str("#383631");
        colors.button_danger = opt_str("#F4858521");
        colors.button_danger_foreground = opt_str("#F48585");
        colors.button_danger_hover = opt_str("#F4858533");
        colors.button_danger_active = opt_str("#F4858547");
    } else {
        colors.background = opt_str("#F5F3EE");
        colors.foreground = opt_str("#181715");
        colors.border = opt_str("#DDD7CB");
        colors.input = opt_str("#D5D0C6");
        colors.ring = opt_str("#3C6791");
        colors.caret = opt_str("#2E5A88");
        colors.selection = opt_str("#2E5A8829");

        colors.primary = opt_str("#2B527A");
        colors.primary_foreground = opt_str("#FFFFFF");
        colors.primary_hover = opt_str("#224364");
        colors.primary_active = opt_str("#1C3854");

        colors.secondary = opt_str("#EFECE5");
        colors.secondary_foreground = opt_str("#181715");
        colors.secondary_hover = opt_str("#EAE6DC");
        colors.secondary_active = opt_str("#E3DFD3");

        colors.accent = opt_str("#EAE6DC");
        colors.accent_foreground = opt_str("#181715");
        colors.muted = opt_str("#EFECE5");
        colors.muted_foreground = opt_str("#656056");

        colors.popover = opt_str("#FAF8F4");
        colors.popover_foreground = opt_str("#181715");
        colors.accordion = opt_str("#FFFFFF");
        colors.group_box = opt_str("#FAF8F4");
        colors.group_box_foreground = opt_str("#181715");

        colors.danger = opt_str("#B42828");
        colors.danger_foreground = opt_str("#FFFFFF");
        colors.danger_hover = opt_str("#9A2020");
        colors.danger_active = opt_str("#821919");

        colors.success = opt_str("#156A48");
        colors.success_foreground = opt_str("#FFFFFF");
        colors.success_hover = opt_str("#11573B");
        colors.success_active = opt_str("#0D462F");

        colors.warning = opt_str("#8F5100");
        colors.warning_foreground = opt_str("#FFFFFF");
        colors.warning_hover = opt_str("#784300");
        colors.warning_active = opt_str("#613600");

        colors.info = opt_str("#2E5A88");
        colors.info_foreground = opt_str("#FFFFFF");
        colors.info_hover = opt_str("#254B73");
        colors.info_active = opt_str("#1E3D5E");

        colors.link = opt_str("#2E5A88");
        colors.link_hover = opt_str("#224364");
        colors.link_active = opt_str("#1C3854");

        colors.sidebar = opt_str("#FAF8F4");
        colors.sidebar_border = opt_str("#DDD7CB");
        colors.sidebar_foreground = opt_str("#4A463F");
        colors.sidebar_accent = opt_str("#EAE6DC");
        colors.sidebar_accent_foreground = opt_str("#181715");
        colors.sidebar_primary = opt_str("#2B527A");
        colors.sidebar_primary_foreground = opt_str("#FFFFFF");

        colors.list = opt_str("#FAF8F4");
        colors.list_even = opt_str("#FAF8F4");
        colors.list_head = opt_str("#EFECE5");
        colors.list_hover = opt_str("#EAE6DC");
        colors.list_active = opt_str("#E3DFD3");
        colors.list_active_border = opt_str("#3C6791");
        colors.list_highlight_foreground = opt_str("#2E5A88");

        colors.tab = opt_str("#F5F3EE00");
        colors.tab_bar = opt_str("#EFECE5");
        colors.tab_bar_segmented = opt_str("#EAE6DE");
        colors.tab_foreground = opt_str("#656056");
        colors.tab_active = opt_str("#FFFFFF");
        colors.tab_active_foreground = opt_str("#181715");

        colors.title_bar = opt_str("#FAF8F4");
        colors.title_bar_border = opt_str("#DDD7CB");
        colors.status_bar = opt_str("#FAF8F4");
        colors.status_bar_border = opt_str("#DDD7CB");

        colors.scrollbar = opt_str("#F5F3EE00");
        colors.scrollbar_thumb = opt_str("#18171529");
        colors.scrollbar_thumb_hover = opt_str("#1817154D");

        colors.switch = opt_str("#D5D0C6");
        colors.switch_thumb = opt_str("#FFFFFF");
        colors.skeleton = opt_str("#EAE6DC");
        colors.overlay = opt_str("#1817152E");
        colors.window_border = opt_str("#DDD7CB");
        colors.drag_border = opt_str("#3C6791");
        colors.drop_target = opt_str("#2E5A8824");

        colors.button = opt_str("#FFFFFF");
        colors.button_foreground = opt_str("#181715");
        colors.button_hover = opt_str("#EAE6DC");
        colors.button_active = opt_str("#E3DFD3");
        colors.button_primary = opt_str("#2B527A");
        colors.button_primary_foreground = opt_str("#FFFFFF");
        colors.button_primary_hover = opt_str("#224364");
        colors.button_primary_active = opt_str("#1C3854");
        colors.button_secondary = opt_str("#EFECE5");
        colors.button_secondary_foreground = opt_str("#181715");
        colors.button_secondary_hover = opt_str("#EAE6DC");
        colors.button_secondary_active = opt_str("#E3DFD3");
        colors.button_danger = opt_str("#B4282817");
        colors.button_danger_foreground = opt_str("#B42828");
        colors.button_danger_hover = opt_str("#B4282824");
        colors.button_danger_active = opt_str("#B4282833");
    }
}

const EDITORIAL_LIGHT_HIGHLIGHT_JSON: &str = r##"{
  "name": "Warm Alabaster",
  "appearance": "light",
  "style": {
    "editor.foreground": "#181715",
    "editor.background": "#FFFFFF",
    "editor.active_line.background": "#F5F3EE",
    "editor.line_number": "#8C867A",
    "editor.active_line_number": "#4A463F",
    "editor.invisible": "#65605655",
    "editor.gutter.background": "#FAF8F4",
    "error": "#B42828",
    "warning": "#8F5100",
    "info": "#2E5A88",
    "success": "#156A48",
    "hint": "#656056",
    "created": "#156A48",
    "modified": "#8F5100",
    "deleted": "#B42828",
    "syntax": {
      "attribute": { "color": "#8F5100" },
      "boolean": { "color": "#8F5100" },
      "comment": { "color": "#7D776C", "font_style": "italic" },
      "comment.doc": { "color": "#7D776C", "font_style": "italic" },
      "constant": { "color": "#8F5100" },
      "constructor": { "color": "#1E6B7B" },
      "embedded": { "color": "#181715" },
      "emphasis": { "font_style": "italic" },
      "emphasis.strong": { "font_weight": 700 },
      "enum": { "color": "#1E6B7B" },
      "function": { "color": "#2E5A88" },
      "hint": { "color": "#7D776C" },
      "keyword": { "color": "#7A3E7D" },
      "label": { "color": "#2E5A88" },
      "link_text": { "color": "#2E5A88", "font_style": "normal" },
      "link_uri": { "color": "#656056", "font_style": "italic" },
      "number": { "color": "#8F5100" },
      "operator": { "color": "#656056" },
      "preproc": { "color": "#7A3E7D" },
      "primary": { "color": "#181715" },
      "property": { "color": "#2B527A" },
      "punctuation": { "color": "#656056" },
      "punctuation.bracket": { "color": "#656056" },
      "punctuation.delimiter": { "color": "#656056" },
      "punctuation.list_marker": { "color": "#8F5100" },
      "punctuation.special": { "color": "#7A3E7D" },
      "string": { "color": "#156A48" },
      "string.escape": { "color": "#8F5100" },
      "string.regex": { "color": "#156A48" },
      "string.special": { "color": "#9E4A2E" },
      "string.special.symbol": { "color": "#9E4A2E" },
      "tag": { "color": "#9E4A2E" },
      "tag.doctype": { "color": "#656056" },
      "text.code.span": { "color": "#9E4A2E" },
      "text.literal": { "color": "#9E4A2E" },
      "title": { "color": "#2E5A88", "font_weight": 600 },
      "type": { "color": "#1E6B7B" },
      "variable": { "color": "#181715" },
      "variable.special": { "color": "#7A3E7D" },
      "variant": { "color": "#1E6B7B" }
    }
  }
}"##;

const EDITORIAL_DARK_HIGHLIGHT_JSON: &str = r##"{
  "name": "Obsidian Carbon",
  "appearance": "dark",
  "style": {
    "editor.foreground": "#ECEAE4",
    "editor.background": "#1C1B19",
    "editor.active_line.background": "#252320",
    "editor.line_number": "#6F6B63",
    "editor.active_line_number": "#C4C0B7",
    "editor.invisible": "#ACA79D55",
    "editor.gutter.background": "#171614",
    "error": "#F48585",
    "warning": "#EAB350",
    "info": "#8CB4E0",
    "success": "#52D39E",
    "hint": "#ACA79D",
    "created": "#52D39E",
    "modified": "#EAB350",
    "deleted": "#F48585",
    "syntax": {
      "attribute": { "color": "#EAB350" },
      "boolean": { "color": "#EAB350" },
      "comment": { "color": "#7E7970", "font_style": "italic" },
      "comment.doc": { "color": "#7E7970", "font_style": "italic" },
      "constant": { "color": "#EAB350" },
      "constructor": { "color": "#6EC4C4" },
      "embedded": { "color": "#ECEAE4" },
      "emphasis": { "font_style": "italic" },
      "emphasis.strong": { "font_weight": 700 },
      "enum": { "color": "#6EC4C4" },
      "function": { "color": "#8CB4E0" },
      "hint": { "color": "#ACA79D" },
      "keyword": { "color": "#C49AD8" },
      "label": { "color": "#8CB4E0" },
      "link_text": { "color": "#8CB4E0", "font_style": "normal" },
      "link_uri": { "color": "#ACA79D", "font_style": "italic" },
      "number": { "color": "#EAB350" },
      "operator": { "color": "#ACA79D" },
      "preproc": { "color": "#C49AD8" },
      "primary": { "color": "#ECEAE4" },
      "property": { "color": "#A7C7EA" },
      "punctuation": { "color": "#ACA79D" },
      "punctuation.bracket": { "color": "#ACA79D" },
      "punctuation.delimiter": { "color": "#ACA79D" },
      "punctuation.list_marker": { "color": "#EAB350" },
      "punctuation.special": { "color": "#C49AD8" },
      "string": { "color": "#7BC49E" },
      "string.escape": { "color": "#EAB350" },
      "string.regex": { "color": "#7BC49E" },
      "string.special": { "color": "#E89E84" },
      "string.special.symbol": { "color": "#E89E84" },
      "tag": { "color": "#E89E84" },
      "tag.doctype": { "color": "#ACA79D" },
      "text.code.span": { "color": "#E89E84" },
      "text.literal": { "color": "#E89E84" },
      "title": { "color": "#8CB4E0", "font_weight": 600 },
      "type": { "color": "#6EC4C4" },
      "variable": { "color": "#ECEAE4" },
      "variable.special": { "color": "#C49AD8" },
      "variant": { "color": "#6EC4C4" }
    }
  }
}"##;

const QUARTZ_LIGHT_HIGHLIGHT_JSON: &str = r##"{
  "name": "Cool Quartz",
  "appearance": "light",
  "style": {
    "editor.foreground": "#12151C",
    "editor.background": "#FFFFFF",
    "editor.active_line.background": "#F4F6F9",
    "editor.line_number": "#8A92A3",
    "editor.active_line_number": "#434956",
    "editor.invisible": "#646B7A55",
    "editor.gutter.background": "#FAFBFD",
    "error": "#BE2626",
    "warning": "#9A4D00",
    "info": "#2563EB",
    "success": "#136F4A",
    "hint": "#646B7A",
    "created": "#136F4A",
    "modified": "#9A4D00",
    "deleted": "#BE2626",
    "syntax": {
      "attribute": { "color": "#9A4D00" },
      "boolean": { "color": "#9A4D00" },
      "comment": { "color": "#737C8F", "font_style": "italic" },
      "comment.doc": { "color": "#737C8F", "font_style": "italic" },
      "constant": { "color": "#9A4D00" },
      "constructor": { "color": "#0F766E" },
      "embedded": { "color": "#12151C" },
      "emphasis": { "font_style": "italic" },
      "emphasis.strong": { "font_weight": 700 },
      "enum": { "color": "#0F766E" },
      "function": { "color": "#1D4ED8" },
      "hint": { "color": "#737C8F" },
      "keyword": { "color": "#6D28D9" },
      "label": { "color": "#1D4ED8" },
      "link_text": { "color": "#2563EB", "font_style": "normal" },
      "link_uri": { "color": "#646B7A", "font_style": "italic" },
      "number": { "color": "#B45309" },
      "operator": { "color": "#434956" },
      "preproc": { "color": "#6D28D9" },
      "primary": { "color": "#12151C" },
      "property": { "color": "#1E40AF" },
      "punctuation": { "color": "#646B7A" },
      "punctuation.bracket": { "color": "#646B7A" },
      "punctuation.delimiter": { "color": "#646B7A" },
      "punctuation.list_marker": { "color": "#9A4D00" },
      "punctuation.special": { "color": "#6D28D9" },
      "string": { "color": "#136F4A" },
      "string.escape": { "color": "#9A4D00" },
      "string.regex": { "color": "#136F4A" },
      "string.special": { "color": "#BE2626" },
      "string.special.symbol": { "color": "#BE2626" },
      "tag": { "color": "#BE2626" },
      "tag.doctype": { "color": "#646B7A" },
      "text.code.span": { "color": "#1D4ED8" },
      "text.literal": { "color": "#1D4ED8" },
      "title": { "color": "#1D4ED8", "font_weight": 600 },
      "type": { "color": "#0F766E" },
      "variable": { "color": "#12151C" },
      "variable.special": { "color": "#6D28D9" },
      "variant": { "color": "#0F766E" }
    }
  }
}"##;

const QUARTZ_DARK_HIGHLIGHT_JSON: &str = r##"{
  "name": "Graphite Slate",
  "appearance": "dark",
  "style": {
    "editor.foreground": "#ECEFF5",
    "editor.background": "#1B1F27",
    "editor.active_line.background": "#232834",
    "editor.line_number": "#687082",
    "editor.active_line_number": "#C0C6D4",
    "editor.invisible": "#9AA2B255",
    "editor.gutter.background": "#15181E",
    "error": "#F87171",
    "warning": "#FBBF24",
    "info": "#60A5FA",
    "success": "#34D399",
    "hint": "#9AA2B2",
    "created": "#34D399",
    "modified": "#FBBF24",
    "deleted": "#F87171",
    "syntax": {
      "attribute": { "color": "#FBBF24" },
      "boolean": { "color": "#FBBF24" },
      "comment": { "color": "#7B8498", "font_style": "italic" },
      "comment.doc": { "color": "#7B8498", "font_style": "italic" },
      "constant": { "color": "#FBBF24" },
      "constructor": { "color": "#5EEAD4" },
      "embedded": { "color": "#ECEFF5" },
      "emphasis": { "font_style": "italic" },
      "emphasis.strong": { "font_weight": 700 },
      "enum": { "color": "#5EEAD4" },
      "function": { "color": "#60A5FA" },
      "hint": { "color": "#9AA2B2" },
      "keyword": { "color": "#C4B5FD" },
      "label": { "color": "#60A5FA" },
      "link_text": { "color": "#60A5FA", "font_style": "normal" },
      "link_uri": { "color": "#9AA2B2", "font_style": "italic" },
      "number": { "color": "#FBBF24" },
      "operator": { "color": "#9AA2B2" },
      "preproc": { "color": "#C4B5FD" },
      "primary": { "color": "#ECEFF5" },
      "property": { "color": "#93C5FD" },
      "punctuation": { "color": "#9AA2B2" },
      "punctuation.bracket": { "color": "#9AA2B2" },
      "punctuation.delimiter": { "color": "#9AA2B2" },
      "punctuation.list_marker": { "color": "#FBBF24" },
      "punctuation.special": { "color": "#C4B5FD" },
      "string": { "color": "#6EE7B7" },
      "string.escape": { "color": "#FBBF24" },
      "string.regex": { "color": "#6EE7B7" },
      "string.special": { "color": "#FCA5A5" },
      "string.special.symbol": { "color": "#FCA5A5" },
      "tag": { "color": "#FCA5A5" },
      "tag.doctype": { "color": "#9AA2B2" },
      "text.code.span": { "color": "#93C5FD" },
      "text.literal": { "color": "#93C5FD" },
      "title": { "color": "#60A5FA", "font_weight": 600 },
      "type": { "color": "#5EEAD4" },
      "variable": { "color": "#ECEFF5" },
      "variable.special": { "color": "#C4B5FD" },
      "variant": { "color": "#5EEAD4" }
    }
  }
}"##;

/// Return the cached syntax highlight theme for the given color-tone style and light/dark mode.
pub fn highlight_theme_for(style: ThemePalette, is_dark: bool) -> Arc<HighlightTheme> {
    match (style, is_dark) {
        (ThemePalette::EditorialWarm, true) => {
            static WARM_DARK: OnceLock<Arc<HighlightTheme>> = OnceLock::new();
            Arc::clone(WARM_DARK.get_or_init(|| {
                Arc::new(
                    serde_json::from_str::<HighlightTheme>(EDITORIAL_DARK_HIGHLIGHT_JSON)
                        .expect("valid Obsidian Carbon highlight theme JSON"),
                )
            }))
        }
        (ThemePalette::EditorialWarm, false) => {
            static WARM_LIGHT: OnceLock<Arc<HighlightTheme>> = OnceLock::new();
            Arc::clone(WARM_LIGHT.get_or_init(|| {
                Arc::new(
                    serde_json::from_str::<HighlightTheme>(EDITORIAL_LIGHT_HIGHLIGHT_JSON)
                        .expect("valid Warm Alabaster highlight theme JSON"),
                )
            }))
        }
        (ThemePalette::QuartzCool, true) => {
            static QUARTZ_DARK: OnceLock<Arc<HighlightTheme>> = OnceLock::new();
            Arc::clone(QUARTZ_DARK.get_or_init(|| {
                Arc::new(
                    serde_json::from_str::<HighlightTheme>(QUARTZ_DARK_HIGHLIGHT_JSON)
                        .expect("valid Graphite Slate highlight theme JSON"),
                )
            }))
        }
        (ThemePalette::QuartzCool, false) => {
            static QUARTZ_LIGHT: OnceLock<Arc<HighlightTheme>> = OnceLock::new();
            Arc::clone(QUARTZ_LIGHT.get_or_init(|| {
                Arc::new(
                    serde_json::from_str::<HighlightTheme>(QUARTZ_LIGHT_HIGHLIGHT_JSON)
                        .expect("valid Cool Quartz highlight theme JSON"),
                )
            }))
        }
    }
}

/// Return the Warm Alabaster (Light) or Obsidian Carbon (Dark) syntax highlight theme.
pub fn editorial_highlight_theme(is_dark: bool) -> Arc<HighlightTheme> {
    highlight_theme_for(ThemePalette::EditorialWarm, is_dark)
}

fn configure_theme_config(
    cfg: &mut ThemeConfig,
    style: ThemePalette,
    is_dark: bool,
    font_family: &SharedString,
    mono_font_family: &SharedString,
) {
    cfg.is_default = true;
    cfg.name = match (style, is_dark) {
        (ThemePalette::EditorialWarm, false) => SharedString::from("Warm Alabaster"),
        (ThemePalette::EditorialWarm, true) => SharedString::from("Obsidian Carbon"),
        (ThemePalette::QuartzCool, false) => SharedString::from("Cool Quartz"),
        (ThemePalette::QuartzCool, true) => SharedString::from("Graphite Slate"),
    };
    cfg.mode = if is_dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    cfg.font_family = Some(font_family.clone());
    cfg.font_size = Some(14.0);
    cfg.mono_font_family = Some(mono_font_family.clone());
    cfg.mono_font_size = Some(12.5);
    cfg.radius = Some(7);
    cfg.radius_lg = Some(14);
    cfg.shadow = Some(true);
    cfg.highlight = Some(highlight_theme_for(style, is_dark).style.clone());
    populate_config_colors(&mut cfg.colors, style, is_dark);
}

fn apply_palette_to_theme_color(colors: &mut ThemeColor, p: &EditorialPalette) {
    colors.background = p.bg;
    colors.foreground = p.text;
    colors.border = p.border;
    colors.input = p.border_control;
    colors.ring = p.border_focus;
    colors.caret = p.accent;
    colors.selection = p.accent.alpha(if p.is_dark { 0.24 } else { 0.16 });

    colors.primary = p.accent_solid;
    colors.primary_foreground = p.accent_fg;
    colors.secondary = p.bg_control;
    colors.secondary_foreground = p.text;
    colors.secondary_hover = p.bg_control_hover;
    colors.secondary_active = p.bg_control_active;

    colors.accent = p.bg_hover;
    colors.accent_foreground = p.text;
    colors.muted = if p.is_dark { p.bg_card } else { p.bg_inset };
    colors.muted_foreground = p.text_muted;

    colors.popover = p.glass_surface;
    colors.popover_foreground = p.text;
    colors.accordion = p.bg_card;
    colors.group_box = p.bg_elev;
    colors.group_box_foreground = p.text;

    let semantic_fg = if p.is_dark { p.bg } else { p.accent_fg };
    colors.danger = p.red;
    colors.danger_foreground = semantic_fg;
    colors.success = p.green;
    colors.success_foreground = semantic_fg;
    colors.warning = p.amber;
    colors.warning_foreground = semantic_fg;
    colors.info = p.accent;
    colors.info_foreground = semantic_fg;

    colors.link = p.accent;
    colors.link_hover = p.accent;
    colors.link_active = p.border_focus;

    colors.sidebar = p.bg_elev;
    colors.sidebar_border = p.border;
    colors.sidebar_foreground = p.text_secondary;
    colors.sidebar_accent = p.bg_hover;
    colors.sidebar_accent_foreground = p.text;
    colors.sidebar_primary = p.accent_solid;
    colors.sidebar_primary_foreground = p.accent_fg;

    colors.list = p.bg_elev;
    colors.list_even = p.bg_elev;
    colors.list_head = p.bg_inset;
    colors.list_hover = p.bg_hover;
    colors.list_active = p.bg_active;
    colors.list_active_border = p.border_focus;
    colors.list_highlight_foreground = p.accent;

    colors.tab = p.bg.alpha(0.0);
    colors.tab_bar = p.bg_inset;
    colors.tab_foreground = p.text_muted;
    colors.tab_active = p.bg_card;
    colors.tab_active_foreground = p.text;

    colors.title_bar = p.bg_elev;
    colors.title_bar_border = p.border;
    colors.status_bar = p.bg_elev;
    colors.status_bar_border = p.border;

    colors.overlay = p.scrim;

    colors.button = p.bg_control;
    colors.button_foreground = p.text;
    colors.button_hover = p.bg_control_hover;
    colors.button_active = p.bg_control_active;
    colors.button_primary = p.accent_solid;
    colors.button_primary_foreground = p.accent_fg;
    colors.button_primary_hover = p.accent_hover;
    colors.button_primary_active = p.accent_active;
    colors.button_secondary = p.bg_control;
    colors.button_secondary_foreground = p.text;
    colors.button_secondary_hover = p.bg_control_hover;
    colors.button_secondary_active = p.bg_control_active;
    colors.button_danger = p.red_soft;
    colors.button_danger_foreground = p.red;
    colors.button_danger_hover = p.red_soft_hover;
    colors.button_danger_active = p.red_soft_active;

    colors.drag_border = p.border_focus;
    colors.drop_target = p.accent.alpha(0.18);
    colors.window_border = p.border;
    colors.red = p.red;
    colors.green = p.green;
    colors.blue = p.accent;
    colors.yellow = p.amber;
}

/// Apply the selected desktop color-tone style and light/dark preference across
/// `Theme::light_theme`, `Theme::dark_theme`, active `Theme::colors`, and window appearance.
pub fn apply_desktop_theme(
    pref: ThemePreference,
    style: ThemePalette,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    cx.set_global(ActiveThemePalette(style));

    match pref {
        ThemePreference::System => cx.set_window_appearance(None),
        ThemePreference::Light => cx.set_window_appearance(Some(WindowAppearance::Light)),
        ThemePreference::Dark => cx.set_window_appearance(Some(WindowAppearance::Dark)),
    }

    if !cx.has_global::<Theme>() {
        gpui_kit::init(cx);
    }

    let font_family: SharedString = ".SystemUIFont".into();
    let mono_font_family = resolve_mono_font_family(cx);

    Theme::update(cx, |theme| {
        let light = Rc::make_mut(&mut theme.light_theme);
        configure_theme_config(light, style, false, &font_family, &mono_font_family);
        let dark = Rc::make_mut(&mut theme.dark_theme);
        configure_theme_config(dark, style, true, &font_family, &mono_font_family);
    });

    match pref {
        ThemePreference::System => Theme::sync_system_appearance(window, cx),
        ThemePreference::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemePreference::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }

    Theme::update(cx, |theme| {
        let palette = EditorialPalette::for_style(style, theme.mode.is_dark());
        theme.font_family = font_family;
        theme.font_size = px(14.0);
        theme.mono_font_family = mono_font_family;
        theme.mono_font_size = px(12.5);
        theme.radius = px(7.0);
        theme.radius_lg = px(14.0);
        theme.highlight_theme = highlight_theme_for(style, palette.is_dark);
        apply_palette_to_theme_color(&mut theme.colors, &palette);
    });
    Theme::sync_base(cx);
}

/// Apply the current color-tone style with the given light/dark preference.
pub fn apply_editorial_theme(
    pref: ThemePreference,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    let style = active_theme_palette(cx);
    apply_desktop_theme(pref, style, window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editorial_palettes_match_light_and_dark_tokens() {
        let light = EditorialPalette::for_dark(false);
        assert!(!light.is_dark);
        assert_eq!(light.bg, hex_hsla(0xF5F3EE));
        assert_eq!(light.bg_elev, hex_hsla(0xFAF8F4));
        assert_eq!(light.bg_card, hex_hsla(0xFFFFFF));
        assert_eq!(light.bg_inset, hex_hsla(0xEFECE5));
        assert_eq!(light.bg_hover, hex_hsla(0xEAE6DC));
        assert_eq!(light.bg_active, hex_hsla(0xE3DFD3));
        assert_eq!(light.border, hex_hsla(0xDDD7CB));
        assert_eq!(light.border_focus, hex_hsla(0x3C6791));
        assert_eq!(light.text, hex_hsla(0x181715));
        assert_eq!(light.text_secondary, hex_hsla(0x4A463F));
        assert_eq!(light.text_muted, hex_hsla(0x656056));
        assert_eq!(light.accent, hex_hsla(0x2E5A88));
        assert_eq!(light.green, hex_hsla(0x156A48));
        assert_eq!(light.amber, hex_hsla(0x8F5100));
        assert_eq!(light.red, hex_hsla(0xB42828));
        assert!((light.image_outline.a - 0.1).abs() < 0.01);
        assert_eq!(light.diff_add_fg, light.green);
        assert_eq!(light.diff_del_fg, light.red);

        let dark = EditorialPalette::for_dark(true);
        assert!(dark.is_dark);
        assert_eq!(dark.bg, hex_hsla(0x111110));
        assert_eq!(dark.bg_elev, hex_hsla(0x171614));
        assert_eq!(dark.bg_card, hex_hsla(0x1C1B19));
        assert_eq!(dark.bg_inset, hex_hsla(0x131210));
        assert_eq!(dark.bg_hover, hex_hsla(0x252320));
        assert_eq!(dark.bg_active, hex_hsla(0x2D2B27));
        assert_eq!(dark.border, hex_hsla(0x2A2825));
        assert_eq!(dark.border_focus, hex_hsla(0x7AA4CF));
        assert_eq!(dark.text, hex_hsla(0xECEAE4));
        assert_eq!(dark.text_secondary, hex_hsla(0xC4C0B7));
        assert_eq!(dark.text_muted, hex_hsla(0xACA79D));
        assert_eq!(dark.accent, hex_hsla(0x8CB4E0));
        assert_eq!(dark.green, hex_hsla(0x52D39E));
        assert_eq!(dark.amber, hex_hsla(0xEAB350));
        assert_eq!(dark.red, hex_hsla(0xF48585));
        assert!((dark.image_outline.a - 0.1).abs() < 0.01);
        assert_eq!(dark.diff_add_fg, dark.green);
        assert_eq!(dark.diff_del_fg, dark.red);
    }

    #[test]
    fn tnum_features_enables_tabular_numerals() {
        let features = tnum_features();
        assert_eq!(features.tag_value_list(), &[("tnum".to_string(), 1)]);
    }

    #[test]
    fn editorial_highlight_themes_match_light_and_dark_surfaces() {
        let light_pal = EditorialPalette::for_dark(false);
        let light_hl = editorial_highlight_theme(false);
        assert_eq!(light_hl.name, "Warm Alabaster");
        assert_eq!(light_hl.style.editor_background, Some(light_pal.bg_card));
        assert_eq!(light_hl.style.editor_foreground, Some(light_pal.text));
        assert!(light_hl.style.syntax.keyword.is_some());
        assert!(light_hl.style.syntax.string.is_some());

        let dark_pal = EditorialPalette::for_dark(true);
        let dark_hl = editorial_highlight_theme(true);
        assert_eq!(dark_hl.name, "Obsidian Carbon");
        assert_eq!(dark_hl.style.editor_background, Some(dark_pal.bg_card));
        assert_eq!(dark_hl.style.editor_foreground, Some(dark_pal.text));
        assert!(dark_hl.style.syntax.keyword.is_some());
        assert!(dark_hl.style.syntax.string.is_some());
    }

    #[gpui_kit::test]
    fn apply_editorial_theme_populates_light_dark_and_active_theme(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| {
            apply_editorial_theme(ThemePreference::Dark, None, cx);
            let dark_palette = EditorialPalette::from_cx(cx);
            assert!(dark_palette.is_dark);
            assert_eq!(cx.theme().colors.background, dark_palette.bg);
            assert_eq!(cx.theme().colors.foreground, dark_palette.text);
            assert_eq!(cx.theme().light_theme.name.as_ref(), "Warm Alabaster");
            assert_eq!(cx.theme().dark_theme.name.as_ref(), "Obsidian Carbon");

            apply_editorial_theme(ThemePreference::Light, None, cx);
            let light_palette = EditorialPalette::from_cx(cx);
            assert!(!light_palette.is_dark);
            assert_eq!(cx.theme().colors.background, light_palette.bg);
            assert_eq!(cx.theme().colors.foreground, light_palette.text);
        });
    }

    #[gpui_kit::test]
    fn apply_desktop_theme_switches_warm_and_quartz_palettes(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(|cx| {
            apply_desktop_theme(ThemePreference::Light, ThemePalette::QuartzCool, None, cx);
            let q_light = EditorialPalette::from_cx(cx);
            assert_eq!(q_light.palette, ThemePalette::QuartzCool);
            assert!(!q_light.is_dark);
            assert_eq!(q_light.bg, hex_hsla(0xF4F6F9));
            assert_eq!(q_light.accent, hex_hsla(0x2563EB));
            assert_eq!(cx.theme().light_theme.name.as_ref(), "Cool Quartz");
            assert_eq!(cx.theme().dark_theme.name.as_ref(), "Graphite Slate");
            assert_eq!(cx.theme().highlight_theme.name, "Cool Quartz");

            apply_desktop_theme(ThemePreference::Dark, ThemePalette::QuartzCool, None, cx);
            let q_dark = EditorialPalette::from_cx(cx);
            assert_eq!(q_dark.palette, ThemePalette::QuartzCool);
            assert!(q_dark.is_dark);
            assert_eq!(q_dark.bg, hex_hsla(0x0F1115));
            assert_eq!(q_dark.accent, hex_hsla(0x60A5FA));
            assert_eq!(cx.theme().highlight_theme.name, "Graphite Slate");

            // Switching light/dark via apply_editorial_theme preserves the active QuartzCool tone.
            apply_editorial_theme(ThemePreference::Light, None, cx);
            assert_eq!(active_theme_palette(cx), ThemePalette::QuartzCool);
            assert_eq!(cx.theme().colors.background, hex_hsla(0xF4F6F9));

            apply_desktop_theme(ThemePreference::Light, ThemePalette::EditorialWarm, None, cx);
            assert_eq!(active_theme_palette(cx), ThemePalette::EditorialWarm);
            assert_eq!(cx.theme().colors.background, hex_hsla(0xF5F3EE));
            assert_eq!(cx.theme().highlight_theme.name, "Warm Alabaster");

            // Shadowed GPUI surfaces must stay 100% opaque to avoid shadow bleed-through.
            for style in [ThemePalette::EditorialWarm, ThemePalette::QuartzCool] {
                for is_dark in [false, true] {
                    let pal = EditorialPalette::for_style(style, is_dark);
                    assert!(
                        (pal.glass_surface.a - 1.0).abs() < 1e-5,
                        "glass_surface must be opaque for {style:?} dark={is_dark}, got a={}",
                        pal.glass_surface.a
                    );
                    assert!(
                        (pal.vault_card_bg.a - 1.0).abs() < 1e-5,
                        "vault_card_bg must be opaque for {style:?} dark={is_dark}, got a={}",
                        pal.vault_card_bg.a
                    );
                }
            }
        });
    }
}
