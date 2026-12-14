//! Warm Alabaster (Light) & Obsidian Carbon (Dark) editorial theme tokens and GPUI wiring.

use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::theme::{
    ActiveTheme, Theme, ThemeColor, ThemeConfig, ThemeConfigColors, ThemeMode,
};
use gpui_kit::{
    App, FontFeatures, Hsla, Rgba, SharedString, Window, WindowAppearance, font, px, rgb,
};

use crate::prefs::ThemePreference;

/// Resolved editorial color palette matching `web/src/tokens.css`.
#[derive(Clone, Copy, Debug)]
pub struct EditorialPalette {
    pub is_dark: bool,
    pub bg: Hsla,
    pub bg_elev: Hsla,
    pub bg_card: Hsla,
    pub bg_inset: Hsla,
    pub bg_hover: Hsla,
    pub bg_active: Hsla,
    pub border: Hsla,
    pub border_subtle: Hsla,
    pub border_focus: Hsla,
    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent: Hsla,
    pub accent_solid: Hsla,
    pub accent_fg: Hsla,
    pub green: Hsla,
    pub green_soft: Hsla,
    pub amber: Hsla,
    pub amber_soft: Hsla,
    pub red: Hsla,
    pub red_soft: Hsla,
    pub vault_tint: Hsla,
    pub vault_border: Hsla,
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
        if is_dark {
            let green = hex_hsla(0x52D39E);
            let green_soft = rgba_hsla(82, 211, 158, 0.13);
            let red = hex_hsla(0xF48585);
            let red_soft = rgba_hsla(244, 133, 133, 0.13);
            Self {
                is_dark: true,
                bg: hex_hsla(0x111110),
                bg_elev: hex_hsla(0x171614),
                bg_card: hex_hsla(0x1C1B19),
                bg_inset: hex_hsla(0x131210),
                bg_hover: hex_hsla(0x252320),
                bg_active: hex_hsla(0x2D2B27),
                border: hex_hsla(0x2A2825),
                border_subtle: rgba_hsla(255, 255, 255, 0.11),
                border_focus: hex_hsla(0x7AA4CF),
                text: hex_hsla(0xECEAE4),
                text_secondary: hex_hsla(0xC4C0B7),
                text_muted: hex_hsla(0xACA79D),
                accent: hex_hsla(0x8CB4E0),
                accent_solid: hex_hsla(0x3B6694),
                accent_fg: hex_hsla(0xFAF8F4),
                green,
                green_soft,
                amber: hex_hsla(0xEAB350),
                amber_soft: rgba_hsla(234, 176, 74, 0.13),
                red,
                red_soft,
                vault_tint: rgba_hsla(234, 176, 74, 0.055),
                vault_border: rgba_hsla(234, 179, 80, 0.34),
                image_outline: rgba_hsla(255, 255, 255, 0.1),
                diff_add_bg: green_soft,
                diff_add_fg: green,
                diff_del_bg: red_soft,
                diff_del_fg: red,
            }
        } else {
            let green = hex_hsla(0x156A48);
            let green_soft = rgba_hsla(21, 106, 72, 0.09);
            let red = hex_hsla(0xB42828);
            let red_soft = rgba_hsla(180, 40, 40, 0.09);
            Self {
                is_dark: false,
                bg: hex_hsla(0xF5F3EE),
                bg_elev: hex_hsla(0xFAF8F4),
                bg_card: hex_hsla(0xFFFFFF),
                bg_inset: hex_hsla(0xEFECE5),
                bg_hover: hex_hsla(0xEAE6DC),
                bg_active: hex_hsla(0xE3DFD3),
                border: hex_hsla(0xDDD7CB),
                border_subtle: rgba_hsla(24, 23, 21, 0.085),
                border_focus: hex_hsla(0x3C6791),
                text: hex_hsla(0x181715),
                text_secondary: hex_hsla(0x4A463F),
                text_muted: hex_hsla(0x656056),
                accent: hex_hsla(0x2E5A88),
                accent_solid: hex_hsla(0x2B527A),
                accent_fg: hex_hsla(0xFFFFFF),
                green,
                green_soft,
                amber: hex_hsla(0x8F5100),
                amber_soft: rgba_hsla(180, 105, 8, 0.09),
                red,
                red_soft,
                vault_tint: rgba_hsla(180, 105, 8, 0.045),
                vault_border: rgba_hsla(143, 81, 0, 0.35),
                image_outline: rgba_hsla(0, 0, 0, 0.1),
                diff_add_bg: green_soft,
                diff_add_fg: green,
                diff_del_bg: red_soft,
                diff_del_fg: red,
            }
        }
    }

    /// Resolve the active palette from GPUI's global `Theme`.
    pub fn from_cx(cx: &App) -> Self {
        let is_dark = cx.has_global::<Theme>() && cx.theme().mode.is_dark();
        Self::for_dark(is_dark)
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

fn populate_config_colors(colors: &mut ThemeConfigColors, is_dark: bool) {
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
        colors.overlay = opt_str("#0000009E");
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
        colors.overlay = opt_str("#18171561");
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

/// Return the Warm Alabaster (Light) or Obsidian Carbon (Dark) syntax highlight theme.
pub fn editorial_highlight_theme(is_dark: bool) -> Arc<HighlightTheme> {
    if is_dark {
        static DARK: OnceLock<Arc<HighlightTheme>> = OnceLock::new();
        Arc::clone(DARK.get_or_init(|| {
            Arc::new(
                serde_json::from_str::<HighlightTheme>(EDITORIAL_DARK_HIGHLIGHT_JSON)
                    .expect("valid Obsidian Carbon highlight theme JSON"),
            )
        }))
    } else {
        static LIGHT: OnceLock<Arc<HighlightTheme>> = OnceLock::new();
        Arc::clone(LIGHT.get_or_init(|| {
            Arc::new(
                serde_json::from_str::<HighlightTheme>(EDITORIAL_LIGHT_HIGHLIGHT_JSON)
                    .expect("valid Warm Alabaster highlight theme JSON"),
            )
        }))
    }
}

fn configure_editorial_theme_config(
    cfg: &mut ThemeConfig,
    is_dark: bool,
    font_family: &SharedString,
    mono_font_family: &SharedString,
) {
    cfg.is_default = true;
    cfg.name = if is_dark {
        SharedString::from("Obsidian Carbon")
    } else {
        SharedString::from("Warm Alabaster")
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
    cfg.radius = Some(6);
    cfg.radius_lg = Some(10);
    cfg.shadow = Some(true);
    cfg.highlight = Some(editorial_highlight_theme(is_dark).style.clone());
    populate_config_colors(&mut cfg.colors, is_dark);
}

fn apply_palette_to_theme_color(colors: &mut ThemeColor, p: &EditorialPalette) {
    colors.background = p.bg;
    colors.foreground = p.text;
    colors.border = p.border;
    colors.input = p.border;
    colors.ring = p.border_focus;
    colors.caret = p.accent;
    colors.selection = p.accent.alpha(if p.is_dark { 0.24 } else { 0.16 });

    colors.primary = p.accent_solid;
    colors.primary_foreground = p.accent_fg;
    colors.secondary = p.bg_inset;
    colors.secondary_foreground = p.text;
    colors.secondary_hover = p.bg_hover;
    colors.secondary_active = p.bg_active;

    colors.accent = p.bg_hover;
    colors.accent_foreground = p.text;
    colors.muted = if p.is_dark { p.bg_card } else { p.bg_inset };
    colors.muted_foreground = p.text_muted;

    colors.popover = p.bg_elev;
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

    colors.button = p.bg_card;
    colors.button_foreground = p.text;
    colors.button_hover = p.bg_hover;
    colors.button_active = p.bg_active;
    colors.button_primary = p.accent_solid;
    colors.button_primary_foreground = p.accent_fg;
    colors.button_secondary = p.bg_inset;
    colors.button_secondary_foreground = p.text;
    colors.button_secondary_hover = p.bg_hover;
    colors.button_secondary_active = p.bg_active;
    colors.button_danger = p.red_soft;
    colors.button_danger_foreground = p.red;

    colors.drag_border = p.border_focus;
    colors.drop_target = p.accent.alpha(0.18);
    colors.window_border = p.border;
    colors.red = p.red;
    colors.green = p.green;
    colors.blue = p.accent;
    colors.yellow = p.amber;
}

/// Apply the Warm Alabaster (Light) & Obsidian Carbon (Dark) editorial theme across
/// `Theme::light_theme`, `Theme::dark_theme`, active `Theme::colors`, and window appearance.
pub fn apply_editorial_theme(
    pref: ThemePreference,
    window: Option<&mut Window>,
    cx: &mut App,
) {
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
        configure_editorial_theme_config(light, false, &font_family, &mono_font_family);
        let dark = Rc::make_mut(&mut theme.dark_theme);
        configure_editorial_theme_config(dark, true, &font_family, &mono_font_family);
    });

    match pref {
        ThemePreference::System => Theme::sync_system_appearance(window, cx),
        ThemePreference::Light => Theme::change(ThemeMode::Light, window, cx),
        ThemePreference::Dark => Theme::change(ThemeMode::Dark, window, cx),
    }

    Theme::update(cx, |theme| {
        let palette = EditorialPalette::for_dark(theme.mode.is_dark());
        theme.font_family = font_family;
        theme.font_size = px(14.0);
        theme.mono_font_family = mono_font_family;
        theme.mono_font_size = px(12.5);
        theme.radius = px(6.0);
        theme.radius_lg = px(10.0);
        theme.highlight_theme = editorial_highlight_theme(palette.is_dark);
        apply_palette_to_theme_color(&mut theme.colors, &palette);
    });
    Theme::sync_base(cx);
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
}
