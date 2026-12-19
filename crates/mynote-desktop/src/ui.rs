//! Unified desktop UI design system: optical elevation shadows, surface chrome,
//! segmented controls, and interactive button/action primitives.
//!
//! Built directly around `gpui-pre 0.3.16` rendering physics:
//! - GPUI interprets `BoxShadow::blur_radius` as Gaussian `sigma` (`CSS blur / 2`), so every
//!   elevation recipe halves CSS blur radii to eliminate grey haze.
//! - Curved 1px top specular highlights use native `.inset()` `BoxShadow` with `blur_radius(0)`
//!   so specular edges follow exact rounded-corner SDFs without extra layout nodes.
//! - Primary CTAs and floating glass surfaces use 2-stop Bayer-dithered `linear_gradient(180., ..)`
//!   with 100% opaque fills so outer drop shadows never bleed through element interiors.
//! - Every enabled interactive control enforces `.cursor_pointer()` and distinct Rest / Hover /
//!   Active tactile states, eliminating Arrow-vs-Hand cursor drift and dead press states.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, BoxShadow, ClickEvent, Div, ElementId, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, RenderOnce,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled, Window, div,
    linear_color_stop, linear_gradient, px, transparent_black,
};

use crate::theme::{EditorialPalette, tnum_features};

// ---------------------------------------------------------------------------
// Concentric Radius & Control Geometry Scale (independent of rem_size = 14px)
// ---------------------------------------------------------------------------

pub const R_MODAL: f32 = 16.0;
pub const R_CARD: f32 = 14.0;
pub const R_POPOVER: f32 = 12.0;
pub const R_INSET: f32 = 10.0;
pub const R_CTRL_LG: f32 = 9.0;
pub const R_CTRL_MD: f32 = 8.0;
pub const R_CTRL_SM: f32 = 7.0;
pub const R_PILL: f32 = 999.0;

// ---------------------------------------------------------------------------
// Halved-Sigma Multi-Layer Optical Elevation Shadows
// ---------------------------------------------------------------------------

/// Resting paper card elevation: crisp translucent rim + tight contact + gentle ambient lift.
pub fn shadow_card_rest(pal: &EditorialPalette) -> Vec<BoxShadow> {
    if pal.is_dark {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.14))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), pal.shadow_ink.alpha(0.36))
                .blur_radius(px(1.5))
                .spread_radius(px(0.0)),
            BoxShadow::new(px(0.0), px(4.0), pal.shadow_ink.alpha(0.28))
                .blur_radius(px(6.5))
                .spread_radius(px(-2.0)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.85))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), pal.shadow_ink.alpha(0.045))
                .blur_radius(px(1.2))
                .spread_radius(px(0.0)),
            BoxShadow::new(px(0.0), px(3.0), pal.shadow_ink.alpha(0.04))
                .blur_radius(px(5.0))
                .spread_radius(px(-2.0)),
        ]
    }
}

/// Hovered paper card elevation: gently lifts off the desk canvas.
pub fn shadow_card_hover(pal: &EditorialPalette) -> Vec<BoxShadow> {
    if pal.is_dark {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.18))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(2.0), pal.shadow_ink.alpha(0.42))
                .blur_radius(px(2.5))
                .spread_radius(px(0.0)),
            BoxShadow::new(px(0.0), px(6.0), pal.shadow_ink.alpha(0.32))
                .blur_radius(px(8.5))
                .spread_radius(px(-3.0)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.92))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.5), pal.shadow_ink.alpha(0.06))
                .blur_radius(px(2.0))
                .spread_radius(px(0.0)),
            BoxShadow::new(px(0.0), px(5.0), pal.shadow_ink.alpha(0.055))
                .blur_radius(px(7.0))
                .spread_radius(px(-3.0)),
        ]
    }
}

/// Focused paper card elevation: subtle accent outer halo + deeper diffuse lift.
pub fn shadow_card_focus(pal: &EditorialPalette) -> Vec<BoxShadow> {
    let halo = pal.border_focus.alpha(if pal.is_dark { 0.24 } else { 0.18 });
    if pal.is_dark {
        vec![
            BoxShadow::new(px(0.0), px(0.0), halo)
                .blur_radius(px(0.0))
                .spread_radius(px(1.5)),
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.13))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(2.0), pal.shadow_ink.alpha(0.42))
                .blur_radius(px(3.0)),
            BoxShadow::new(px(0.0), px(8.0), pal.shadow_ink.alpha(0.38))
                .blur_radius(px(10.0))
                .spread_radius(px(-3.0)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(0.0), halo)
                .blur_radius(px(0.0))
                .spread_radius(px(1.5)),
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.95))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(2.0), pal.shadow_ink.alpha(0.06))
                .blur_radius(px(2.5)),
            BoxShadow::new(px(0.0), px(7.0), pal.shadow_ink.alpha(0.075))
                .blur_radius(px(9.5))
                .spread_radius(px(-3.0)),
        ]
    }
}

/// Locked Tier 2 Vault privacy card elevation: crisp warm specular top sheen + calm lift.
pub fn shadow_vault_card(pal: &EditorialPalette) -> Vec<BoxShadow> {
    if pal.is_dark {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.amber.alpha(0.22))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), pal.shadow_ink.alpha(0.30))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(2.0), pal.shadow_ink.alpha(0.34))
                .blur_radius(px(2.5)),
            BoxShadow::new(px(0.0), px(6.0), pal.shadow_ink.alpha(0.28))
                .blur_radius(px(8.0))
                .spread_radius(px(-2.0)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.90))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), pal.amber.alpha(0.10))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), pal.shadow_ink.alpha(0.05))
                .blur_radius(px(1.5)),
            BoxShadow::new(px(0.0), px(4.0), pal.amber.alpha(0.06))
                .blur_radius(px(6.5))
                .spread_radius(px(-2.0)),
        ]
    }
}

/// Tactile elevated secondary control shadow (rest / hover / pressed).
pub fn shadow_control(pal: &EditorialPalette) -> Vec<BoxShadow> {
    if pal.is_dark {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.11))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), pal.shadow_ink.alpha(0.30))
                .blur_radius(px(1.2)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.95))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), pal.shadow_ink.alpha(0.06))
                .blur_radius(px(1.2)),
            BoxShadow::new(px(0.0), px(2.0), pal.shadow_ink.alpha(0.035))
                .blur_radius(px(2.5))
                .spread_radius(px(-1.0)),
        ]
    }
}

pub fn shadow_control_hover(pal: &EditorialPalette) -> Vec<BoxShadow> {
    if pal.is_dark {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.16))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.5), pal.shadow_ink.alpha(0.36))
                .blur_radius(px(2.0)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.98))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.5), pal.shadow_ink.alpha(0.08))
                .blur_radius(px(1.8)),
            BoxShadow::new(px(0.0), px(3.0), pal.shadow_ink.alpha(0.05))
                .blur_radius(px(3.5))
                .spread_radius(px(-1.0)),
        ]
    }
}

pub fn shadow_control_active(pal: &EditorialPalette) -> Vec<BoxShadow> {
    let press = pal.shadow_ink.alpha(if pal.is_dark { 0.42 } else { 0.12 });
    vec![BoxShadow::new(px(0.0), px(1.0), press).blur_radius(px(1.2)).inset()]
}

/// Tinted optical glass Primary CTA shadow: curved white top rim + subtle dark base + restrained accent lift.
pub fn shadow_primary_cta(pal: &EditorialPalette, tint: Hsla) -> Vec<BoxShadow> {
    let top_rim = Hsla {
        h: 0.0,
        s: 0.0,
        l: 1.0,
        a: if pal.is_dark { 0.24 } else { 0.34 },
    };
    let bot_rim = pal.shadow_ink.alpha(if pal.is_dark { 0.32 } else { 0.14 });
    vec![
        BoxShadow::new(px(0.0), px(1.0), top_rim)
            .blur_radius(px(0.0))
            .inset(),
        BoxShadow::new(px(0.0), px(-1.0), bot_rim)
            .blur_radius(px(0.0))
            .inset(),
        BoxShadow::new(px(0.0), px(1.0), pal.shadow_ink.alpha(if pal.is_dark { 0.34 } else { 0.09 }))
            .blur_radius(px(1.0)),
        BoxShadow::new(px(0.0), px(2.5), tint.alpha(if pal.is_dark { 0.28 } else { 0.18 }))
            .blur_radius(px(4.0))
            .spread_radius(px(-1.5)),
    ]
}

pub fn shadow_primary_cta_hover(pal: &EditorialPalette, tint: Hsla) -> Vec<BoxShadow> {
    let top_rim = Hsla {
        h: 0.0,
        s: 0.0,
        l: 1.0,
        a: if pal.is_dark { 0.30 } else { 0.42 },
    };
    let bot_rim = pal.shadow_ink.alpha(if pal.is_dark { 0.28 } else { 0.14 });
    vec![
        BoxShadow::new(px(0.0), px(1.0), top_rim)
            .blur_radius(px(0.0))
            .inset(),
        BoxShadow::new(px(0.0), px(-1.0), bot_rim)
            .blur_radius(px(0.0))
            .inset(),
        BoxShadow::new(px(0.0), px(1.5), pal.shadow_ink.alpha(if pal.is_dark { 0.38 } else { 0.12 }))
            .blur_radius(px(1.5)),
        BoxShadow::new(px(0.0), px(4.0), tint.alpha(if pal.is_dark { 0.36 } else { 0.24 }))
            .blur_radius(px(5.5))
            .spread_radius(px(-1.5)),
    ]
}

pub fn shadow_primary_cta_active(pal: &EditorialPalette) -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(
            px(0.0),
            px(1.5),
            pal.shadow_ink.alpha(if pal.is_dark { 0.48 } else { 0.28 }),
        )
        .blur_radius(px(1.8))
        .inset(),
    ]
}

/// Recessed segmented-track trough shadow.
pub fn shadow_inset_track(pal: &EditorialPalette) -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(
            px(0.0),
            px(1.0),
            pal.shadow_ink.alpha(if pal.is_dark { 0.34 } else { 0.075 }),
        )
        .blur_radius(px(1.2))
        .inset(),
    ]
}

/// Active lens pill lifted cleanly inside a recessed segmented track.
pub fn shadow_segmented_lens(pal: &EditorialPalette) -> Vec<BoxShadow> {
    if pal.is_dark {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.18))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), pal.shadow_ink.alpha(0.42))
                .blur_radius(px(1.5)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular.alpha(0.98))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), pal.shadow_ink.alpha(0.09))
                .blur_radius(px(1.5)),
            BoxShadow::new(px(0.0), px(2.0), pal.shadow_ink.alpha(0.05))
                .blur_radius(px(2.0))
                .spread_radius(px(-1.0)),
        ]
    }
}

/// Floating glass popover / context-menu elevation (1px translucent outer ring + curved specular + halved-sigma depth).
pub fn shadow_popover(pal: &EditorialPalette) -> Vec<BoxShadow> {
    if pal.is_dark {
        vec![
            BoxShadow::new(px(0.0), px(0.0), pal.glass_rim)
                .blur_radius(px(0.0))
                .spread_radius(px(1.0)),
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular)
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), pal.glass_caustic)
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(4.0), pal.shadow_ink.alpha(0.48))
                .blur_radius(px(5.0))
                .spread_radius(px(-1.0)),
            BoxShadow::new(px(0.0), px(12.0), pal.shadow_ink.alpha(0.44))
                .blur_radius(px(14.0))
                .spread_radius(px(-4.0)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(0.0), pal.glass_rim)
                .blur_radius(px(0.0))
                .spread_radius(px(1.0)),
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular)
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), pal.glass_caustic)
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(3.0), pal.shadow_ink.alpha(0.08))
                .blur_radius(px(4.0))
                .spread_radius(px(-1.0)),
            BoxShadow::new(px(0.0), px(10.0), pal.shadow_ink.alpha(0.10))
                .blur_radius(px(12.0))
                .spread_radius(px(-3.0)),
        ]
    }
}

/// Floating glass modal dialog elevation: deeper ambient lift with crisp curved rim & specular top.
pub fn shadow_modal(pal: &EditorialPalette) -> Vec<BoxShadow> {
    if pal.is_dark {
        vec![
            BoxShadow::new(px(0.0), px(0.0), pal.glass_rim)
                .blur_radius(px(0.0))
                .spread_radius(px(1.0)),
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular)
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), pal.glass_caustic)
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(6.0), pal.shadow_ink.alpha(0.54))
                .blur_radius(px(7.0))
                .spread_radius(px(-2.0)),
            BoxShadow::new(px(0.0), px(20.0), pal.shadow_ink.alpha(0.56))
                .blur_radius(px(22.0))
                .spread_radius(px(-6.0)),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(0.0), pal.glass_rim)
                .blur_radius(px(0.0))
                .spread_radius(px(1.0)),
            BoxShadow::new(px(0.0), px(1.0), pal.glass_specular)
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), pal.glass_caustic)
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(4.0), pal.shadow_ink.alpha(0.08))
                .blur_radius(px(6.0))
                .spread_radius(px(-2.0)),
            BoxShadow::new(px(0.0), px(16.0), pal.shadow_ink.alpha(0.14))
                .blur_radius(px(18.0))
                .spread_radius(px(-5.0)),
        ]
    }
}

/// Luminous status dot halo shadow (reproduces HTML `.sync-dot` halo ring).
pub fn shadow_status_dot(halo: Hsla) -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.0), px(0.0), halo)
            .blur_radius(px(0.0))
            .spread_radius(px(2.5)),
    ]
}

// ---------------------------------------------------------------------------
// Surface Chrome Builders
// ---------------------------------------------------------------------------

/// Floating optical glass popover container (context menus, dropdowns, appearance popover).
/// Uses 100% opaque gradient fill + outer ring & curved top specular via `shadow_popover`.
pub fn ui_popover_surface(id: impl Into<ElementId>, radius: f32, pal: &EditorialPalette) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .rounded(px(radius))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(pal.glass_surface_top, 0.0),
            linear_color_stop(pal.glass_surface, 1.0),
        ))
        .shadow(shadow_popover(pal))
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
}

/// Floating optical glass modal container used by `render_modal_backdrop` and Quick Capture.
pub fn ui_modal_surface(width_px: f32, pal: &EditorialPalette) -> Div {
    div()
        .relative()
        .w_full()
        .max_w(px(width_px))
        .rounded(px(R_MODAL))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(pal.glass_surface_top, 0.0),
            linear_color_stop(pal.glass_surface, 1.0),
        ))
        .shadow(shadow_modal(pal))
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
}

/// Crisp keyboard shortcut keycap pill (`⌘K`, `Esc`, `⌘Z`).
pub fn ui_keycap(label: impl Into<SharedString>, pal: &EditorialPalette) -> Div {
    div()
        .px(px(5.5))
        .py(px(1.5))
        .rounded(px(5.0))
        .bg(pal.bg_control)
        .border_1()
        .border_color(pal.border_control)
        .shadow(vec![
            BoxShadow::new(
                px(0.0),
                px(1.0),
                pal.shadow_ink.alpha(if pal.is_dark { 0.30 } else { 0.06 }),
            )
            .blur_radius(px(0.5)),
        ])
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_muted)
        .font_features(tnum_features())
        .whitespace_nowrap()
        .child(label.into())
}

/// Unified status dot with concentric soft halo ring.
pub fn ui_status_dot(color: Hsla, halo: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .w(px(7.0))
        .h(px(7.0))
        .rounded(px(999.0))
        .bg(color)
        .shadow(shadow_status_dot(halo))
}

/// Unified dropdown/context menu item with consistent hover, press feedback, and cursor.
pub fn ui_menu_item(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    danger: bool,
    disabled: bool,
    pal: &EditorialPalette,
) -> Stateful<Div> {
    let fg = if disabled {
        pal.text_muted.opacity(0.46)
    } else if danger {
        pal.red
    } else {
        pal.text
    };
    let icon_fg = if disabled {
        pal.text_muted.opacity(0.46)
    } else if danger {
        pal.red
    } else {
        pal.text_secondary
    };
    let hover_bg = if danger { pal.red_soft } else { pal.bg_hover };
    let active_bg = if danger { pal.red_soft_hover } else { pal.bg_active };

    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .justify_start()
        .gap_2()
        .px(px(9.0))
        .py(px(6.0))
        .rounded(px(R_CTRL_SM))
        .text_size(px(12.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .when(disabled, |el| el.cursor_not_allowed())
        .when(!disabled, |el| {
            el.cursor_pointer()
                .hover(move |h| h.bg(hover_bg))
                .active(move |a| a.bg(active_bg))
        })
        .child(
            div()
                .w(px(16.0))
                .h(px(16.0))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .child(Icon::new(icon).with_size(px(14.0)).text_color(icon_fg)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_left()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(label.into()),
        )
}

// ---------------------------------------------------------------------------
// Unified Interactive Control System (`UiButton`)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionTone {
    /// Single most prominent action per surface: top-lit accent gradient + specular rim + tinted lift.
    Primary,
    /// Standard elevated button: opaque crisp surface + hairline border + subtle tactile shadow.
    Secondary,
    /// Quiet toolbar/header/inline action: transparent at rest, crisp tinted hover & press well.
    Ghost,
    /// Highlighted contextual accent pill (active toggles, "合并两叶").
    SoftAccent,
    /// Tier 2 Vault / amber caution pill ("系统认证解锁", "解锁保险库").
    SoftAmber,
    /// Explicit destructive action button ("移除", "立即碎纸"): soft red fill + crisp red hairline border.
    Danger,
    /// High-stakes final destructive confirmation CTA: solid top-lit red gradient.
    DangerSolid,
    /// Quiet destructive row/utility action: transparent at rest, soft red hover well.
    DangerGhost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlSize {
    /// 26px tall, 12px text: card headers, dense list row actions, inline chips.
    Compact,
    /// 28px tall, 12.5px text: topbar controls, modal headers, form actions paired with `Input::small()`.
    Medium,
    /// 34px tall, 13px text: primary modal footer CTAs, vault veil unlock, onboarding actions.
    Large,
}

impl ControlSize {
    pub fn height(self) -> f32 {
        match self {
            Self::Compact => 26.0,
            Self::Medium => 28.0,
            Self::Large => 34.0,
        }
    }

    pub fn px_default(self) -> f32 {
        match self {
            Self::Compact => 9.5,
            Self::Medium => 11.5,
            Self::Large => 15.0,
        }
    }

    pub fn radius_default(self) -> f32 {
        match self {
            Self::Compact => R_CTRL_SM,
            Self::Medium => R_CTRL_MD,
            Self::Large => R_CTRL_LG,
        }
    }

    pub fn font_px(self) -> f32 {
        match self {
            Self::Compact => 12.0,
            Self::Medium => 12.5,
            Self::Large => 13.0,
        }
    }

    pub fn icon_px(self, icon_only: bool) -> f32 {
        match (self, icon_only) {
            (Self::Compact, true) => 14.0,
            (Self::Compact, false) => 13.0,
            (Self::Medium, true) => 15.0,
            (Self::Medium, false) => 13.5,
            (Self::Large, true) => 16.0,
            (Self::Large, false) => 14.5,
        }
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct UiButton {
    id: ElementId,
    tone: ActionTone,
    size: ControlSize,
    pill: bool,
    icon: Option<IconName>,
    trailing_icon: Option<IconName>,
    label: Option<SharedString>,
    extra_children: Vec<AnyElement>,
    tooltip: Option<SharedString>,
    debug_selector: Option<Box<dyn Fn() -> String + 'static>>,
    disabled: bool,
    loading: bool,
    selected: bool,
    full_width: bool,
    in_titlebar: bool,
    stop_propagation: bool,
    on_click: Option<ClickHandler>,
}

impl UiButton {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            tone: ActionTone::Secondary,
            size: ControlSize::Medium,
            pill: false,
            icon: None,
            trailing_icon: None,
            label: None,
            extra_children: Vec::new(),
            tooltip: None,
            debug_selector: None,
            disabled: false,
            loading: false,
            selected: false,
            full_width: false,
            in_titlebar: false,
            stop_propagation: false,
            on_click: None,
        }
    }

    pub fn tone(mut self, tone: ActionTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn primary(self) -> Self {
        self.tone(ActionTone::Primary)
    }

    pub fn secondary(self) -> Self {
        self.tone(ActionTone::Secondary)
    }

    pub fn ghost(self) -> Self {
        self.tone(ActionTone::Ghost)
    }

    pub fn soft_accent(self) -> Self {
        self.tone(ActionTone::SoftAccent)
    }

    pub fn soft_amber(self) -> Self {
        self.tone(ActionTone::SoftAmber)
    }

    pub fn danger(self) -> Self {
        self.tone(ActionTone::Danger)
    }

    pub fn danger_solid(self) -> Self {
        self.tone(ActionTone::DangerSolid)
    }

    pub fn danger_ghost(self) -> Self {
        self.tone(ActionTone::DangerGhost)
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn compact(self) -> Self {
        self.size(ControlSize::Compact)
    }

    pub fn medium(self) -> Self {
        self.size(ControlSize::Medium)
    }

    pub fn large(self) -> Self {
        self.size(ControlSize::Large)
    }

    pub fn pill(mut self) -> Self {
        self.pill = true;
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn trailing_icon(mut self, icon: IconName) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn child_el(mut self, el: impl IntoElement) -> Self {
        self.extra_children.push(el.into_any_element());
        self
    }

    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    pub fn tooltip_opt(mut self, tip: Option<SharedString>) -> Self {
        self.tooltip = tip;
        self
    }

    pub fn debug_selector(mut self, f: impl Fn() -> String + 'static) -> Self {
        self.debug_selector = Some(Box::new(f));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn w_full(mut self) -> Self {
        self.full_width = true;
        self
    }

    /// Prevent `TitleBar` window-drag initiation on left mouse-down.
    pub fn in_titlebar(mut self) -> Self {
        self.in_titlebar = true;
        self
    }

    /// Stop left mouse-down propagation so clicking inside a row/card does not activate its parent.
    pub fn stop_propagation(mut self) -> Self {
        self.stop_propagation = true;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for UiButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let effective_disabled = self.disabled || self.loading;
        let is_icon_only = self.label.is_none()
            && self.extra_children.is_empty()
            && self.trailing_icon.is_none()
            && self.icon.is_some();

        let h = self.size.height();
        let radius = if self.pill {
            R_PILL
        } else {
            self.size.radius_default()
        };
        let font_px = self.size.font_px();
        let icon_px = self.size.icon_px(is_icon_only);

        // Optical padding: icon side = text side - 2px for visual balance (surfaces.md).
        let base_px = self.size.px_default() + if self.pill { 2.5 } else { 0.0 };
        let has_leading = self.icon.is_some();
        let has_trailing = self.trailing_icon.is_some();
        let pl_val = if is_icon_only {
            0.0
        } else if has_leading {
            (base_px - 2.0).max(6.0)
        } else {
            base_px
        };
        let pr_val = if is_icon_only {
            0.0
        } else if has_trailing {
            (base_px - 2.0).max(6.0)
        } else {
            base_px
        };

        let tone = if self.selected && self.tone == ActionTone::Ghost {
            ActionTone::SoftAccent
        } else {
            self.tone
        };

        let (fg, font_weight) = match tone {
            ActionTone::Primary => (pal.accent_fg, FontWeight::SEMIBOLD),
            ActionTone::DangerSolid => (pal.red_fg, FontWeight::SEMIBOLD),
            ActionTone::Secondary => (pal.text, FontWeight::MEDIUM),
            ActionTone::Ghost => (
                if is_icon_only {
                    pal.text_secondary
                } else {
                    pal.text_secondary
                },
                FontWeight::MEDIUM,
            ),
            ActionTone::SoftAccent => (pal.accent, FontWeight::SEMIBOLD),
            ActionTone::SoftAmber => (pal.amber, FontWeight::SEMIBOLD),
            ActionTone::Danger => (pal.red, FontWeight::MEDIUM),
            ActionTone::DangerGhost => (pal.red, FontWeight::MEDIUM),
        };

        let mut root = div()
            .id(self.id)
            .relative()
            .flex_shrink_0()
            .h(px(h))
            .when(is_icon_only, |el| el.w(px(h)))
            .when(!is_icon_only, |el| el.pl(px(pl_val)).pr(px(pr_val)))
            .when(self.full_width, |el| el.w_full())
            .rounded(px(radius))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(5.0))
            .text_size(px(font_px))
            .font_weight(font_weight)
            .text_color(fg)
            .whitespace_nowrap();

        if let Some(sel_fn) = self.debug_selector {
            root = root.debug_selector(sel_fn);
        }

        // Apply rest + hover + active surface physics per semantic tier
        match tone {
            ActionTone::Primary => {
                let rest_bg = linear_gradient(
                    180.0,
                    linear_color_stop(pal.accent_top, 0.0),
                    linear_color_stop(pal.accent_solid, 1.0),
                );
                let hover_bg = linear_gradient(
                    180.0,
                    linear_color_stop(pal.accent_hover_top, 0.0),
                    linear_color_stop(pal.accent_hover, 1.0),
                );
                let active_bg = pal.accent_active;
                let rest_shadow = shadow_primary_cta(&pal, pal.accent_solid);
                let hover_shadow = shadow_primary_cta_hover(&pal, pal.accent_hover);
                let active_shadow = shadow_primary_cta_active(&pal);
                root = root
                    .bg(rest_bg)
                    .border_1()
                    .border_color(pal.accent_active.alpha(if pal.is_dark { 0.45 } else { 0.35 }))
                    .shadow(rest_shadow)
                    .when(!effective_disabled, |el| {
                        el.hover(move |h| h.bg(hover_bg).shadow(hover_shadow.clone()))
                            .active(move |a| a.bg(active_bg).shadow(active_shadow.clone()))
                    });
            }
            ActionTone::DangerSolid => {
                let rest_bg = linear_gradient(
                    180.0,
                    linear_color_stop(pal.red_solid_top, 0.0),
                    linear_color_stop(pal.red_solid, 1.0),
                );
                let hover_bg = pal.red_solid_hover;
                let active_bg = pal.red_solid_active;
                let rest_shadow = shadow_primary_cta(&pal, pal.red_solid);
                let hover_shadow = shadow_primary_cta_hover(&pal, pal.red_solid_hover);
                let active_shadow = shadow_primary_cta_active(&pal);
                root = root
                    .bg(rest_bg)
                    .border_1()
                    .border_color(pal.red_solid_active.alpha(0.42))
                    .shadow(rest_shadow)
                    .when(!effective_disabled, |el| {
                        el.hover(move |h| h.bg(hover_bg).shadow(hover_shadow.clone()))
                            .active(move |a| a.bg(active_bg).shadow(active_shadow.clone()))
                    });
            }
            ActionTone::Secondary => {
                let hover_bg = pal.bg_control_hover;
                let active_bg = pal.bg_control_active;
                let border_hover = pal.border_control_hover;
                let rest_shadow = shadow_control(&pal);
                let hover_shadow = shadow_control_hover(&pal);
                let active_shadow = shadow_control_active(&pal);
                root = root
                    .bg(pal.bg_control)
                    .border_1()
                    .border_color(pal.border_control)
                    .shadow(rest_shadow)
                    .when(!effective_disabled, |el| {
                        el.hover(move |h| {
                            h.bg(hover_bg)
                                .border_color(border_hover)
                                .shadow(hover_shadow.clone())
                        })
                        .active(move |a| {
                            a.bg(active_bg)
                                .border_color(border_hover)
                                .shadow(active_shadow.clone())
                        })
                    });
            }
            ActionTone::Ghost => {
                let hover_bg = pal.bg_hover;
                let active_bg = pal.bg_active;
                let hover_fg = pal.text;
                let active_shadow = shadow_control_active(&pal);
                root = root
                    .border_1()
                    .border_color(transparent_black())
                    .when(!effective_disabled, |el| {
                        el.hover(move |h| h.bg(hover_bg).text_color(hover_fg))
                            .active(move |a| {
                                a.bg(active_bg)
                                    .text_color(hover_fg)
                                    .shadow(active_shadow.clone())
                            })
                    });
            }
            ActionTone::SoftAccent => {
                let rest_border = pal.accent.alpha(if pal.is_dark { 0.34 } else { 0.28 });
                let hover_border = pal.accent.alpha(if pal.is_dark { 0.52 } else { 0.44 });
                let hover_bg = pal.accent_soft_hover;
                let active_bg = pal.accent_soft_active;
                let active_shadow = shadow_control_active(&pal);
                root = root
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(rest_border)
                    .when(!effective_disabled, |el| {
                        el.hover(move |h| h.bg(hover_bg).border_color(hover_border))
                            .active(move |a| {
                                a.bg(active_bg)
                                    .border_color(hover_border)
                                    .shadow(active_shadow.clone())
                            })
                    });
            }
            ActionTone::SoftAmber => {
                let rest_border = pal.vault_border;
                let hover_border = pal.amber.alpha(if pal.is_dark { 0.56 } else { 0.52 });
                let hover_bg = pal.amber_soft_hover;
                let active_bg = pal.amber_soft_active;
                let active_shadow = shadow_control_active(&pal);
                root = root
                    .bg(pal.amber_soft)
                    .border_1()
                    .border_color(rest_border)
                    .when(!effective_disabled, |el| {
                        el.hover(move |h| h.bg(hover_bg).border_color(hover_border))
                            .active(move |a| {
                                a.bg(active_bg)
                                    .border_color(hover_border)
                                    .shadow(active_shadow.clone())
                            })
                    });
            }
            ActionTone::Danger => {
                let rest_border = pal.red.alpha(if pal.is_dark { 0.34 } else { 0.28 });
                let hover_border = pal.red.alpha(if pal.is_dark { 0.56 } else { 0.48 });
                let hover_bg = pal.red_soft_hover;
                let active_bg = pal.red_soft_active;
                let active_shadow = shadow_control_active(&pal);
                root = root
                    .bg(pal.red_soft)
                    .border_1()
                    .border_color(rest_border)
                    .when(!effective_disabled, |el| {
                        el.hover(move |h| h.bg(hover_bg).border_color(hover_border))
                            .active(move |a| {
                                a.bg(active_bg)
                                    .border_color(hover_border)
                                    .shadow(active_shadow.clone())
                            })
                    });
            }
            ActionTone::DangerGhost => {
                let hover_border = pal.red.alpha(if pal.is_dark { 0.32 } else { 0.24 });
                let hover_bg = pal.red_soft;
                let active_bg = pal.red_soft_hover;
                let active_shadow = shadow_control_active(&pal);
                root = root
                    .border_1()
                    .border_color(transparent_black())
                    .when(!effective_disabled, |el| {
                        el.hover(move |h| h.bg(hover_bg).border_color(hover_border))
                            .active(move |a| {
                                a.bg(active_bg)
                                    .border_color(hover_border)
                                    .shadow(active_shadow.clone())
                            })
                    });
            }
        }

        if effective_disabled {
            root = root.opacity(0.46).cursor_not_allowed();
        } else {
            root = root.cursor_pointer();
        }

        if self.in_titlebar || self.stop_propagation {
            let prevent = self.in_titlebar;
            let stop = self.stop_propagation;
            root = root.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if prevent {
                    window.prevent_default();
                }
                if stop {
                    cx.stop_propagation();
                }
            });
        }

        if let Some(tip) = self.tooltip {
            root = root.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        }

        if !effective_disabled {
            if let Some(cb) = self.on_click {
                root = root.on_click(move |ev, window, cx| cb(ev, window, cx));
            }
        }

        if let Some(icon) = self.icon {
            let icon_color = match tone {
                ActionTone::Ghost if !is_icon_only => pal.text_muted,
                _ => fg,
            };
            root = root.child(
                Icon::new(icon)
                    .with_size(px(icon_px))
                    .text_color(icon_color),
            );
        }

        if let Some(label) = self.label {
            root = root.child(label);
        }

        for extra in self.extra_children {
            root = root.child(extra);
        }

        if let Some(trailing) = self.trailing_icon {
            root = root.child(
                Icon::new(trailing)
                    .with_size(px((icon_px - 1.5).max(11.0)))
                    .text_color(fg.alpha(0.78)),
            );
        }

        root
    }
}

/// Standard modal/drawer top-right close button (`X` icon, unified across all overlays & panels).
pub fn ui_close_button(
    id: impl Into<ElementId>,
    tooltip_label: impl Into<SharedString>,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> UiButton {
    UiButton::new(id)
        .ghost()
        .compact()
        .icon(IconName::X)
        .tooltip(tooltip_label)
        .on_click(on_close)
}

// ---------------------------------------------------------------------------
// Unified Segmented Lens Control (`ui_segmented_track` + `ui_segmented_item`)
// ---------------------------------------------------------------------------

/// Recessed capsule trough for mutually exclusive mode/theme/tab selectors.
pub fn ui_segmented_track(pill: bool, pal: &EditorialPalette) -> Div {
    let r = if pill { R_PILL } else { R_CTRL_MD + 2.0 };
    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.5))
        .rounded(px(r))
        .bg(pal.glass_track)
        .shadow(shadow_inset_track(pal))
}

/// Shared base for one segment inside `ui_segmented_track`. Uses a constant `border_1()` on both
/// active and inactive states so toggling never causes a 2px width/height jitter.
fn ui_segmented_item_base(
    id: impl Into<ElementId>,
    active: bool,
    pill: bool,
    pal: &EditorialPalette,
) -> Stateful<Div> {
    let r = if pill { R_PILL } else { R_CTRL_SM };
    let hover_bg = pal.bg_hover.alpha(if pal.is_dark { 0.55 } else { 0.60 });
    let active_bg = pal.bg_active.alpha(if pal.is_dark { 0.72 } else { 0.75 });
    let hover_fg = pal.text;

    div()
        .id(id)
        .h(px(22.0))
        .px(px(9.5))
        .rounded(px(r))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .text_size(px(11.5))
        .whitespace_nowrap()
        .cursor_pointer()
        .border_1()
        .when(active, |el| {
            el.bg(pal.glass_lens)
                .border_color(pal.glass_rim)
                .shadow(shadow_segmented_lens(pal))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text)
        })
        .when(!active, |el| {
            el.border_color(transparent_black())
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_secondary)
                .hover(move |h| h.bg(hover_bg).text_color(hover_fg))
                .active(move |a| a.bg(active_bg).text_color(hover_fg))
        })
}

/// One text segment inside `ui_segmented_track`.
pub fn ui_segmented_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    pill: bool,
    pal: &EditorialPalette,
) -> Stateful<Div> {
    ui_segmented_item_base(id, active, pill, pal).child(label.into())
}

/// One color-swatch-prefixed segment inside `ui_segmented_track` (e.g., palette selector).
pub fn ui_segmented_item_with_dot(
    id: impl Into<ElementId>,
    dot_color: Hsla,
    label: impl Into<SharedString>,
    active: bool,
    pill: bool,
    pal: &EditorialPalette,
) -> Stateful<Div> {
    ui_segmented_item_base(id, active, pill, pal)
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .rounded(px(999.0))
                .flex_shrink_0()
                .bg(dot_color),
        )
        .child(label.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::ThemePalette;

    #[test]
    fn elevation_and_control_tokens_stay_high_contrast_across_all_four_palettes() {
        for style in [ThemePalette::EditorialWarm, ThemePalette::QuartzCool] {
            for is_dark in [false, true] {
                let pal = EditorialPalette::for_style(style, is_dark);

                // Floating glass & modal surfaces must stay 100% opaque so drop shadows never bleed through.
                assert!((pal.glass_surface.a - 1.0).abs() < 1e-5);
                assert!((pal.glass_surface_top.a - 1.0).abs() < 1e-5);
                assert!((pal.bg_control.a - 1.0).abs() < 1e-5);

                // Secondary controls in dark mode must NEVER sink darker than bg_elev / bg_card.
                if is_dark {
                    assert!(
                        pal.bg_control.l > pal.bg_elev.l,
                        "dark bg_control must be lighter than bg_elev for {style:?}"
                    );
                    assert!(
                        pal.bg_control.l >= pal.bg_card.l,
                        "dark bg_control must not sink below bg_card for {style:?}"
                    );
                }

                // Hover and active primary CTA stops must be strictly distinct.
                assert_ne!(pal.accent_solid, pal.accent_hover);
                assert_ne!(pal.accent_hover, pal.accent_active);
                assert_ne!(pal.bg_control, pal.bg_control_hover);
                assert_ne!(pal.bg_control_hover, pal.bg_control_active);

                // Every modal/popover/card shadow stack must include at least one native inset specular layer.
                assert!(shadow_card_rest(&pal).iter().any(|s| s.inset));
                assert!(shadow_card_focus(&pal).iter().any(|s| s.inset));
                assert!(shadow_popover(&pal).iter().any(|s| s.inset));
                assert!(shadow_modal(&pal).iter().any(|s| s.inset));
                assert!(shadow_primary_cta(&pal, pal.accent_solid).iter().any(|s| s.inset));

                // Light-mode modal scrim stays airy (< 25% alpha), never muddy 38%+.
                if !is_dark {
                    assert!(pal.scrim.a <= 0.25, "light scrim too heavy: {}", pal.scrim.a);
                }
            }
        }
    }

    #[test]
    fn control_sizes_maintain_comfortable_desktop_hit_heights_independent_of_rem() {
        assert!(ControlSize::Compact.height() >= 26.0);
        assert!(ControlSize::Medium.height() >= 28.0);
        assert!(ControlSize::Large.height() >= 34.0);
        assert!(R_MODAL > R_CARD && R_CARD > R_POPOVER && R_POPOVER > R_INSET);
    }
}
