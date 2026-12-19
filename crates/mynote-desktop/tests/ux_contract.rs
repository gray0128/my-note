//! Tier 1 executable UX design-system & accessibility contract tests (`D15`).
//!
//! Guards the five core UX pillars enforced by `.ael/system.k`
//! (`decision.d15_editorial_paper_and_optical_chrome_ux` and
//! `invariant.ux_design_system_and_accessibility_parity`):
//! 1. WCAG 2.1 AA/AAA mathematical legibility across all 4 palettes and solid/soft states.
//! 2. GPUI optical elevation physics: opaque shadowed surfaces, halved-sigma blur ceilings,
//!    native `.inset()` top specular rims, airy light scrim, and ascending dark luminance ladder.
//! 3. Concentric radius monotonicity & rem-independent desktop hit-target geometry.
//! 4. Theme wiring integrity (`secondary` elevated control != sunken `bg_inset`, `overlay == scrim`).
//! 5. Keyboard-first CJK IME safety & offline zero-external-image privacy UX.

use gpui_kit::component::theme::ActiveTheme;
use gpui_kit::{Hsla, Rgba, TestAppContext, px};
use mynote_desktop::markdown::is_blocked_image_uri;
use mynote_desktop::prefs::{ThemePalette, ThemePreference};
use mynote_desktop::theme::{EditorialPalette, apply_desktop_theme};
use mynote_desktop::ui::{
    ControlSize, R_CARD, R_CTRL_LG, R_CTRL_MD, R_CTRL_SM, R_INSET, R_MODAL, R_PILL, R_POPOVER,
    shadow_card_focus, shadow_card_hover, shadow_card_rest, shadow_control, shadow_control_active,
    shadow_control_hover, shadow_modal, shadow_popover, shadow_primary_cta,
    shadow_primary_cta_active, shadow_primary_cta_hover, shadow_segmented_lens, shadow_vault_card,
};
use mynote_desktop::vim::{VimCommand, VimState};

const ALL_STYLES: [ThemePalette; 2] = [ThemePalette::EditorialWarm, ThemePalette::QuartzCool];

fn srgb_channel_to_linear(c: f32) -> f32 {
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(color: Hsla) -> f32 {
    let rgba = Rgba::from(color);
    0.2126 * srgb_channel_to_linear(rgba.r)
        + 0.7152 * srgb_channel_to_linear(rgba.g)
        + 0.0722 * srgb_channel_to_linear(rgba.b)
}

fn composite_over(fg: Hsla, bg: Hsla) -> Hsla {
    let f = Rgba::from(fg);
    let b = Rgba::from(bg);
    let a = f.a.clamp(0.0, 1.0);
    Hsla::from(Rgba {
        r: f.r * a + b.r * (1.0 - a),
        g: f.g * a + b.g * (1.0 - a),
        b: f.b * a + b.b * (1.0 - a),
        a: 1.0,
    })
}

fn contrast_ratio(fg: Hsla, bg: Hsla) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

fn assert_contrast(
    style: ThemePalette,
    is_dark: bool,
    label: &str,
    fg: Hsla,
    bg: Hsla,
    min_ratio: f32,
) {
    let ratio = contrast_ratio(fg, bg);
    assert!(
        ratio >= min_ratio,
        "{style:?} dark={is_dark} `{label}` contrast {ratio:.2}:1 fell below {min_ratio:.2}:1"
    );
}

#[test]
fn wcag_aa_and_aaa_contrast_hold_across_all_four_palettes_and_action_tones() {
    for style in ALL_STYLES {
        for is_dark in [false, true] {
            let p = EditorialPalette::for_style(style, is_dark);

            // Primary reading ink on paper/obsidian/control/glass must achieve WCAG AAA (>= 7.0:1).
            assert_contrast(style, is_dark, "text/bg", p.text, p.bg, 7.0);
            assert_contrast(style, is_dark, "text/bg_card", p.text, p.bg_card, 7.0);
            assert_contrast(style, is_dark, "text/bg_control", p.text, p.bg_control, 7.0);
            assert_contrast(
                style,
                is_dark,
                "text/glass_surface",
                p.text,
                p.glass_surface,
                7.0,
            );

            // Secondary & muted hierarchy ink must stay WCAG AA (>= 4.5:1).
            assert_contrast(
                style,
                is_dark,
                "text_secondary/bg_card",
                p.text_secondary,
                p.bg_card,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "text_secondary/bg_elev",
                p.text_secondary,
                p.bg_elev,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "text_muted/bg_card",
                p.text_muted,
                p.bg_card,
                4.5,
            );
            assert_contrast(style, is_dark, "text_muted/bg", p.text_muted, p.bg, 4.5);

            // Primary & DangerSolid CTAs (both top/bottom gradient stops across rest, hover, active) >= 4.5:1.
            assert_contrast(
                style,
                is_dark,
                "accent_fg/accent_solid",
                p.accent_fg,
                p.accent_solid,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "accent_fg/accent_top",
                p.accent_fg,
                p.accent_top,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "accent_fg/accent_hover",
                p.accent_fg,
                p.accent_hover,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "accent_fg/accent_hover_top",
                p.accent_fg,
                p.accent_hover_top,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "accent_fg/accent_active",
                p.accent_fg,
                p.accent_active,
                4.5,
            );

            assert_contrast(
                style,
                is_dark,
                "red_fg/red_solid",
                p.red_fg,
                p.red_solid,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "red_fg/red_solid_top",
                p.red_fg,
                p.red_solid_top,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "red_fg/red_solid_hover",
                p.red_fg,
                p.red_solid_hover,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "red_fg/red_solid_active",
                p.red_fg,
                p.red_solid_active,
                4.5,
            );

            // Semantic ink & tinted soft pills over cards must stay WCAG AA (>= 4.5:1).
            assert_contrast(style, is_dark, "accent/bg_card", p.accent, p.bg_card, 4.5);
            assert_contrast(
                style,
                is_dark,
                "accent/accent_soft@card",
                p.accent,
                composite_over(p.accent_soft, p.bg_card),
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "amber/vault_card_bg",
                p.amber,
                p.vault_card_bg,
                4.5,
            );
            assert_contrast(
                style,
                is_dark,
                "amber/amber_soft@card",
                p.amber,
                composite_over(p.amber_soft, p.bg_card),
                4.5,
            );
            assert_contrast(style, is_dark, "red/bg_card", p.red, p.bg_card, 4.5);
            assert_contrast(
                style,
                is_dark,
                "red/red_soft@card",
                p.red,
                composite_over(p.red_soft, p.bg_card),
                4.5,
            );
            assert_contrast(style, is_dark, "green/bg_card", p.green, p.bg_card, 4.5);
            assert_contrast(
                style,
                is_dark,
                "green/green_soft@card",
                p.green,
                composite_over(p.green_soft, p.bg_card),
                4.5,
            );
        }
    }
}

#[test]
fn gpui_optical_elevation_physics_and_tactile_state_separation_hold() {
    for style in ALL_STYLES {
        for is_dark in [false, true] {
            let p = EditorialPalette::for_style(style, is_dark);

            // 1. Every shadowed GPUI surface MUST be 100% opaque (drop shadows do not clip interiors).
            for (name, c) in [
                ("bg", p.bg),
                ("bg_elev", p.bg_elev),
                ("bg_card", p.bg_card),
                ("bg_control", p.bg_control),
                ("glass_surface", p.glass_surface),
                ("glass_surface_top", p.glass_surface_top),
                ("glass_lens", p.glass_lens),
                ("vault_card_bg", p.vault_card_bg),
            ] {
                assert!(
                    (c.a - 1.0).abs() < 1e-5,
                    "{style:?} dark={is_dark} `{name}` must stay 100% opaque, got alpha={}",
                    c.a
                );
            }

            // 2. Dark-mode elevation luminance ladder strictly ascends so controls never sink below cards.
            if is_dark {
                let l_bg = relative_luminance(p.bg);
                let l_elev = relative_luminance(p.bg_elev);
                let l_card = relative_luminance(p.bg_card);
                let l_ctrl = relative_luminance(p.bg_control);
                assert!(l_bg < l_elev, "{style:?} dark bg must be darker than bg_elev");
                assert!(
                    l_elev < l_card,
                    "{style:?} dark bg_elev must be darker than bg_card"
                );
                assert!(
                    l_card <= l_ctrl,
                    "{style:?} dark bg_control must sit at or above bg_card"
                );
                assert!(
                    (0.50..=0.72).contains(&p.scrim.a),
                    "{style:?} dark scrim alpha {} outside [0.50, 0.72]",
                    p.scrim.a
                );
            } else {
                // Light-mode paper sits brighter than desk canvas, with airy scrim veil (< 25%).
                assert!(relative_luminance(p.bg_card) > relative_luminance(p.bg));
                assert!(
                    p.scrim.a <= 0.25,
                    "{style:?} light scrim alpha {} exceeds airy 0.25 ceiling",
                    p.scrim.a
                );
            }

            // 3. Native `.inset()` curved specular rims & halved-sigma blur ceilings.
            let bounded_stacks = [
                ("card_rest", shadow_card_rest(&p), px(10.0)),
                ("card_hover", shadow_card_hover(&p), px(12.0)),
                ("card_focus", shadow_card_focus(&p), px(12.0)),
                ("vault_card", shadow_vault_card(&p), px(10.0)),
                ("control", shadow_control(&p), px(4.0)),
                ("control_hover", shadow_control_hover(&p), px(5.0)),
                ("control_active", shadow_control_active(&p), px(3.0)),
                ("primary_cta", shadow_primary_cta(&p, p.accent_solid), px(6.0)),
                (
                    "primary_cta_hover",
                    shadow_primary_cta_hover(&p, p.accent_hover),
                    px(8.0),
                ),
                ("primary_cta_active", shadow_primary_cta_active(&p), px(3.0)),
                ("segmented_lens", shadow_segmented_lens(&p), px(4.0)),
                ("popover", shadow_popover(&p), px(16.0)),
                ("modal", shadow_modal(&p), px(24.0)),
            ];
            for (name, stack, max_sigma) in bounded_stacks {
                assert!(
                    stack.iter().any(|s| s.inset),
                    "{style:?} dark={is_dark} `{name}` shadow stack missing native `.inset()` layer"
                );
                for layer in &stack {
                    assert!(
                        layer.blur_radius <= max_sigma,
                        "{style:?} dark={is_dark} `{name}` blur sigma {:?} exceeds halved-sigma ceiling {:?}",
                        layer.blur_radius,
                        max_sigma
                    );
                }
            }

            // 4. Every interactive tone must expose distinct Rest / Hover / Active states.
            assert_ne!(p.bg_control, p.bg_control_hover);
            assert_ne!(p.bg_control_hover, p.bg_control_active);
            assert_ne!(p.accent_solid, p.accent_hover);
            assert_ne!(p.accent_hover, p.accent_active);
            assert_ne!(p.red_solid, p.red_solid_hover);
            assert_ne!(p.red_solid_hover, p.red_solid_active);
            assert_ne!(p.accent_soft, p.accent_soft_hover);
            assert_ne!(p.accent_soft_hover, p.accent_soft_active);
            assert_ne!(p.amber_soft, p.amber_soft_hover);
            assert_ne!(p.amber_soft_hover, p.amber_soft_active);
            assert_ne!(p.red_soft, p.red_soft_hover);
            assert_ne!(p.red_soft_hover, p.red_soft_active);
        }
    }
}

#[test]
fn concentric_radius_ladder_and_rem_independent_hit_targets_hold() {
    assert!(R_PILL > R_MODAL);
    assert!(R_MODAL > R_CARD);
    assert!(R_CARD > R_POPOVER);
    assert!(R_POPOVER > R_INSET);
    assert!(R_INSET > R_CTRL_LG);
    assert!(R_CTRL_LG > R_CTRL_MD);
    assert!(R_CTRL_MD > R_CTRL_SM);

    assert!(ControlSize::Compact.height() >= 26.0);
    assert!(ControlSize::Medium.height() >= 28.0);
    assert!(ControlSize::Large.height() >= 34.0);
    assert!(ControlSize::Large.height() > ControlSize::Medium.height());
    assert!(ControlSize::Medium.height() > ControlSize::Compact.height());
}

#[gpui_kit::test]
fn desktop_theme_wiring_preserves_elevated_controls_and_airy_scrim(cx: &mut TestAppContext) {
    cx.update(|cx| {
        for style in ALL_STYLES {
            for (pref, is_dark) in [
                (ThemePreference::Light, false),
                (ThemePreference::Dark, true),
            ] {
                apply_desktop_theme(pref, style, None, cx);
                let pal = EditorialPalette::from_cx(cx);
                let tc = &cx.theme().colors;
                assert_eq!(pal.palette, style);
                assert_eq!(pal.is_dark, is_dark);
                // Secondary controls must map to elevated `bg_control`, never sunken `bg_inset`.
                assert_eq!(tc.secondary, pal.bg_control);
                assert_ne!(tc.secondary, pal.bg_inset);
                assert_eq!(tc.overlay, pal.scrim);
                assert_eq!(tc.popover, pal.glass_surface);
            }
        }
    });
}

#[test]
fn keyboard_ime_safety_and_offline_image_privacy_ux_hold() {
    let mut vim = VimState::new(true);
    for key in ["h", "j", "k", "l", "i", "a", "d", "x", "u", "v", "escape"] {
        assert_eq!(
            vim.handle_key(key, false, false, false, false, true, 0, true, true),
            VimCommand::PassThrough,
            "Vim modal adapter must never hijack `{key}` during active CJK IME composition"
        );
    }

    // Offline-first privacy UX: external HTTP/HTTPS/file images and SVG data URLs stay blocked.
    for blocked in [
        "https://cdn.example.invalid/pixel.png",
        "http://example.invalid/a.jpg",
        "//example.invalid/b.webp",
        "file:///etc/hosts",
        "data:image/svg+xml,<svg/>",
    ] {
        assert!(
            is_blocked_image_uri(blocked),
            "expected external/SVG image URI to be blocked: {blocked}"
        );
    }
    assert!(!is_blocked_image_uri("data:image/png;base64,AAAA"));
}
