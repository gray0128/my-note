//! Overlay, modal, find bar, appearance popover, onboarding, and Vault dialog state & renderers.
//!
//! All surfaces use [`EditorialPalette::from_cx`] and [`crate::i18n::t`] (zero raw RGB hexes,
//! zero raw emojis, zero developer jargon) and never depend on `gpui_kit::base::Root` so both
//! desktop windows (`gpui_kit::open_window`) and headless `#[gpui_kit::test]` suites render
//! deterministically.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputContentType, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div,
    linear_color_stop, linear_gradient, px, relative, transparent_black,
};
use mynote_core::plugin::PluginSlot;

use crate::actions::format_shortcut;
use crate::buffer_match::{match_buffer_name, split_highlight_segments};
use crate::i18n::{format_count, format_placeholders, t};
use crate::platform_shell::{DesktopOs, GlobalHotkeyBinding, GlobalHotkeySlot, HotkeyPreset};
use crate::prefs::{DesktopPrefs, LineNumberMode, Locale, ThemePalette, ThemePreference};
use crate::protocol::{BlockedTier2OpDto, BufferDto};
use crate::sync_engine::UpgradeGateState;
use crate::theme::{EditorialPalette, tnum_features};
use crate::typography::{GAP_GROUP_PX, GAP_ROW_PX, LH_HEADING, LH_UI, SIZE_BODY, SIZE_CAPTION, SIZE_UI};
use crate::ui::{
    ActionTone, R_MODAL, UiButton, shadow_card_focus, shadow_popover, shadow_status_dot, ui_close_button,
    ui_keycap, ui_modal_surface, ui_popover_surface, ui_segmented_item, ui_segmented_item_with_dot,
    ui_segmented_track,
};
use crate::vault_biometric::BiometricAvailability;
use crate::workbench_panels::{PluginCatalogItem, VaultPanelState};

/// Canonical ordered languages supported by the GPUI scratchpad block header & tree-sitter pool.
pub const SUPPORTED_LANGUAGES: &[(&str, &str)] = &[
    ("markdown", "Markdown"),
    ("text", "Plain Text"),
    ("rust", "Rust"),
    ("typescript", "TypeScript"),
    ("javascript", "JavaScript"),
    ("python", "Python"),
    ("json", "JSON"),
    ("sql", "SQL"),
    ("bash", "Shell / Bash"),
    ("yaml", "YAML"),
    ("toml", "TOML"),
    ("html", "HTML"),
    ("css", "CSS"),
    ("go", "Go"),
    ("mermaid", "Mermaid"),
    ("calc", "Calc"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VaultDialogTab {
    #[default]
    UnlockOrStatus,
    Recovery,
    Passphrase,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultBlockHintMode {
    CreateNew { after_id: Option<String> },
    LockExisting { block_id: String },
    EditHint { block_id: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ActiveModal {
    #[default]
    None,
    CommandPalette,
    QuickCapture,
    BufferSwitcher,
    Shortcuts,
    PluginsManager,
    DevicesAndSpace,
    ShareBlock {
        block_id: String,
    },
    SharesManager,
    AppearancePopover,
    VaultDialog,
    VaultBlockHint {
        mode: VaultBlockHintMode,
    },
    NewBuffer,
    RenameBuffer {
        buffer_id: String,
        current_name: String,
    },
    ConfirmDeleteBuffer {
        buffer_id: String,
        name: String,
        block_count: usize,
    },
    LanguagePicker {
        block_id: String,
    },
    MoveBlockToBuffer {
        block_id: String,
    },
}

mod modals;
mod move_block_modal;
mod palette;
mod palette_entries;
mod popover;
mod quick_capture;
mod share_modal;

pub use modals::*;
pub use move_block_modal::*;
pub use palette::*;
pub use palette_entries::*;
pub use popover::*;
pub use quick_capture::*;
pub use share_modal::*;

#[derive(Clone, Default)]
pub struct OnboardingActions {
    pub on_start_local: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_open_pair: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_open_recover: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_retry_connect: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

pub fn render_modal_backdrop(
    id: &'static str,
    width_px: f32,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    content: AnyElement,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let close_bg = on_close.clone();
    div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .items_start()
        .justify_center()
        .pt(px(64.0))
        .px_6()
        .bg(pal.scrim)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if let Some(ref cb) = close_bg {
                cb(window, cx);
            }
        })
        .child(ui_modal_surface(width_px, &pal).child(content))
        .into_any_element()
}

pub fn render_upgrade_gate_banner(
    gate: &UpgradeGateState,
    locale: Locale,
    recommended_cmd: &str,
    on_copy_cmd: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    on_open_update_panel: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let cmd_str = if recommended_cmd.trim().is_empty() {
        crate::workbench_panels::desktop_fallback_upgrade_command().to_string()
    } else {
        recommended_cmd.to_string()
    };
    let msg = match gate.min_client_version.as_deref() {
        Some(min) => format_placeholders(s.sync_upgrade_body, &[("min", min)]),
        None => s.sync_upgrade_body_no_min.to_string(),
    };
    let copy_cmd = cmd_str.clone();
    div()
        .w_full()
        .px_4()
        .py_2()
        .bg(pal.red_soft)
        .border_b_1()
        .border_color(pal.red.opacity(0.45))
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(pal.red)
                .child(IconName::TriangleAlert)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(s.sync_upgrade_required_title),
                )
                .child(msg),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .when_some(on_open_update_panel, |row, cb| {
                    row.child(
                        UiButton::new("upgrade-open-panel")
                            .secondary()
                            .compact()
                            .label(s.sync_open_update_panel_btn)
                            .on_click(move |_, window, cx| cb(window, cx)),
                    )
                })
                .child(
                    UiButton::new("upgrade-copy-cmd")
                        .danger_solid()
                        .compact()
                        .icon(IconName::Copy)
                        .label(s.sync_copy_upgrade_cmd)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_copy_cmd {
                                cb(copy_cmd.clone(), window, cx);
                            }
                        }),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;
