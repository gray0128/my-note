//! Overlay, modal, find bar, appearance popover, onboarding, and Vault dialog state & renderers.
//!
//! All surfaces use [`EditorialPalette::from_cx`] and [`crate::i18n::t`] (zero raw RGB hexes,
//! zero raw emojis, zero developer jargon) and never depend on `gpui_kit::base::Root` so both
//! desktop windows (`gpui_kit::open_window`) and headless `#[gpui_kit::test]` suites render
//! deterministically.

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputContentType, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext, Context, Entity, FontWeight, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Window, div, linear_color_stop, linear_gradient, px, transparent_black,
};
use mynote_core::plugin::PluginSlot;

use crate::actions::format_shortcut;
use crate::buffer_match::{match_buffer_name, split_highlight_segments};
use crate::i18n::{format_count, format_placeholders, t};
use crate::platform_shell::{DesktopOs, GlobalHotkeyBinding, GlobalHotkeySlot, HotkeyPreset};
use crate::prefs::{DesktopPrefs, Locale, ThemePalette, ThemePreference};
use crate::protocol::{BlockedTier2OpDto, BufferDto};
use crate::sync_engine::UpgradeGateState;
use crate::theme::{EditorialPalette, tnum_features};
use crate::ui::{
    ActionTone, R_MODAL, UiButton, shadow_card_focus, shadow_popover, shadow_status_dot,
    ui_close_button, ui_keycap, ui_modal_surface, ui_popover_surface, ui_segmented_item,
    ui_segmented_item_with_dot, ui_segmented_track,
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
    AppearancePopover,
    VaultDialog,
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandPaletteAction {
    NewBlock,
    NewBuffer,
    OpenBufferSwitcher,
    ToggleFindBar,
    ToggleSidebar,
    ToggleClipboard,
    OpenHistory,
    OpenTrash,
    OpenDevices,
    OpenPlugins,
    OpenShortcuts,
    ToggleVault,
    FormatFocusedBlock,
    CopyFocusedBlock,
    CycleViewMode,
    ToggleBlockSplitMode,
    SetBlockModeSource,
    SetBlockModeSplit,
    SetBlockModePreview,
    ToggleReaderMode,
    ToggleQuickCapture,
    AddSelectionToDefaultBuffer,
    OpenLanguagePicker,
    TriggerSyncNow,
    SwitchTheme(ThemePreference),
    SwitchPalette(ThemePalette),
    ToggleLocale,
    ToggleVimMode,
    InvokePlugin {
        plugin_id: String,
        slot: PluginSlot,
        action_id: String,
        requires_vault: bool,
    },
}

#[derive(Clone, Debug)]
pub struct CommandPaletteEntry {
    pub id: String,
    pub group: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub plugin_tag: Option<String>,
    pub search_keywords: String,
    pub shortcut: Option<String>,
    pub badge: Option<String>,
    pub disabled_reason: Option<String>,
    pub action: CommandPaletteAction,
}

#[derive(Clone, Debug, Default)]
pub struct CommandPaletteState {
    pub query: String,
    pub selected_index: usize,
    pub entries: Vec<CommandPaletteEntry>,
}

impl CommandPaletteState {
    pub fn filtered_entries(&self) -> Vec<(usize, &CommandPaletteEntry)> {
        let q = self.query.trim();
        let mut ranked: Vec<(u32, usize, &CommandPaletteEntry)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(ix, entry)| {
                if q.is_empty() {
                    return Some((1000u32.saturating_sub(ix as u32), ix, entry));
                }
                let title_m = match_buffer_name(&entry.title, q);
                let tag_m = entry
                    .plugin_tag
                    .as_deref()
                    .and_then(|tag| match_buffer_name(tag, q));
                let kw_m = (!entry.search_keywords.is_empty())
                    .then(|| match_buffer_name(&entry.search_keywords, q))
                    .flatten();
                let group_m = match_buffer_name(&entry.group, q);
                let sub_m = entry
                    .subtitle
                    .as_deref()
                    .and_then(|s| match_buffer_name(s, q));
                let best = [
                    title_m.map(|m| m.score + 50),
                    tag_m.map(|m| m.score + 30),
                    kw_m.map(|m| m.score + 20),
                    sub_m.map(|m| m.score + 10),
                    group_m.map(|m| m.score),
                ]
                .into_iter()
                .flatten()
                .max()?;
                Some((best, ix, entry))
            })
            .collect();
        if !q.is_empty() {
            ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        }
        ranked.into_iter().map(|(_, ix, entry)| (ix, entry)).collect()
    }

    pub fn clamp_selection(&mut self) {
        let filtered = self.filtered_entries();
        let len = filtered.len();
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        if self.selected_index >= len
            || filtered[self.selected_index].1.disabled_reason.is_some()
        {
            self.selected_index = filtered
                .iter()
                .position(|(_, e)| e.disabled_reason.is_none())
                .unwrap_or(0);
        }
    }

    pub fn step_selection(&mut self, dir: isize) {
        let filtered = self.filtered_entries();
        let len = filtered.len();
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        let mut idx = self.selected_index.min(len - 1);
        for _ in 0..len {
            idx = if dir >= 0 {
                (idx + 1) % len
            } else if idx == 0 {
                len - 1
            } else {
                idx - 1
            };
            if filtered[idx].1.disabled_reason.is_none() {
                self.selected_index = idx;
                return;
            }
        }
        self.selected_index = idx;
    }
}

pub(crate) const COMMAND_TOOLTIP_SHOW_DELAY: Duration = Duration::from_millis(220);
pub(crate) const COMMAND_TOOLTIP_MAX_WIDTH: f32 = 300.0;

struct CommandDescriptionTooltip {
    title: SharedString,
    description: SharedString,
    disabled_reason: Option<SharedString>,
}

impl Render for CommandDescriptionTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let has_title = !self.title.trim().is_empty();
        let has_desc = !self.description.trim().is_empty();
        let disabled_reason = self
            .disabled_reason
            .as_ref()
            .filter(|r| !r.trim().is_empty() && r.as_ref() != self.description.as_ref())
            .cloned();

        div().child(
            gpui_kit::base::Tooltip::new("cmd-desc-tooltip")
                .m_2()
                .max_w(px(COMMAND_TOOLTIP_MAX_WIDTH))
                .flex()
                .flex_col()
                .px_2p5()
                .py_2()
                .rounded(px(9.0))
                .bg(pal.glass_surface)
                .shadow(shadow_popover(&pal))
                .font_family(cx.theme().font_family.clone())
                .text_xs()
                .child(
                    div()
                        .debug_selector(|| "cmd-desc-tooltip".to_string())
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .when(has_title, |el| {
                            el.child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .child(self.title.clone()),
                            )
                        })
                        .when(has_desc, |el| {
                            el.child(
                                div()
                                    .text_color(pal.text_secondary)
                                    .child(self.description.clone()),
                            )
                        })
                        .when_some(disabled_reason, |el, reason| {
                            el.child(div().pt(px(1.0)).text_color(pal.amber).child(reason))
                        }),
                ),
        )
    }
}

pub(crate) fn build_command_description_tooltip(
    title: SharedString,
    description: SharedString,
    disabled_reason: Option<SharedString>,
    _window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|_| CommandDescriptionTooltip {
        title,
        description,
        disabled_reason,
    })
    .into()
}

pub fn build_command_palette_entries(
    locale: Locale,
    focused_lang: Option<&str>,
    focused_block_locked: bool,
    vault_unlocked: bool,
    catalog: &[PluginCatalogItem],
) -> Vec<CommandPaletteEntry> {
    let s = t(locale);
    let builtin = |id: &str,
                   title: String,
                   shortcut: Option<&str>,
                   action: CommandPaletteAction| CommandPaletteEntry {
        id: id.into(),
        group: s.cmd_group_builtin.into(),
        title,
        subtitle: None,
        plugin_tag: None,
        search_keywords: String::new(),
        shortcut: shortcut.map(format_shortcut),
        badge: None,
        disabled_reason: None,
        action,
    };
    let entries = vec![
        builtin(
            "cmd-new-block",
            s.topbar_new_block.into(),
            Some("Mod+Enter"),
            CommandPaletteAction::NewBlock,
        ),
        builtin(
            "cmd-new-buffer",
            if locale == Locale::ZhCn {
                "新建笔记本"
            } else {
                "New Notebook"
            }
            .into(),
            Some("Mod+N"),
            CommandPaletteAction::NewBuffer,
        ),
        builtin(
            "cmd-switch-buffer",
            s.shortcuts_item_switch_buffer.into(),
            Some("Mod+P"),
            CommandPaletteAction::OpenBufferSwitcher,
        ),
        builtin(
            "cmd-find",
            s.topbar_find.into(),
            Some("Mod+F"),
            CommandPaletteAction::ToggleFindBar,
        ),
        builtin(
            "cmd-sidebar",
            if locale == Locale::ZhCn {
                "显示 / 隐藏侧边栏"
            } else {
                "Toggle Sidebar"
            }
            .into(),
            Some("Mod+B"),
            CommandPaletteAction::ToggleSidebar,
        ),
        builtin(
            "cmd-clip",
            s.clip_title.into(),
            Some("Mod+\\"),
            CommandPaletteAction::ToggleClipboard,
        ),
        builtin(
            "cmd-history",
            s.block_history.into(),
            None,
            CommandPaletteAction::OpenHistory,
        ),
        builtin(
            "cmd-trash",
            s.trash_title.into(),
            None,
            CommandPaletteAction::OpenTrash,
        ),
        builtin(
            "cmd-devices",
            s.devices_title.into(),
            None,
            CommandPaletteAction::OpenDevices,
        ),
        builtin(
            "cmd-plugins",
            s.plugins_title.into(),
            None,
            CommandPaletteAction::OpenPlugins,
        ),
        builtin(
            "cmd-vault",
            if vault_unlocked {
                s.vault_lock_now_btn.into()
            } else {
                s.vault_unlock_action.into()
            },
            Some("Mod+Shift+L"),
            CommandPaletteAction::ToggleVault,
        ),
        builtin(
            "cmd-format",
            s.block_format.into(),
            Some("Mod+Shift+F"),
            CommandPaletteAction::FormatFocusedBlock,
        ),
        builtin(
            "cmd-copy-block",
            s.block_copy.into(),
            Some("Mod+Shift+C"),
            CommandPaletteAction::CopyFocusedBlock,
        ),
        builtin(
            "cmd-quick-capture",
            s.shortcuts_item_quick_capture.into(),
            Some("Mod+Shift+N"),
            CommandPaletteAction::ToggleQuickCapture,
        ),
        builtin(
            "cmd-reader-mode",
            s.shortcuts_item_reader_mode.into(),
            Some("Mod+Shift+R"),
            CommandPaletteAction::ToggleReaderMode,
        ),
        builtin(
            "cmd-cycle-view",
            s.shortcuts_item_toggle_markdown.into(),
            Some("Mod+E"),
            CommandPaletteAction::CycleViewMode,
        ),
        builtin(
            "cmd-toggle-split-view",
            s.shortcuts_item_toggle_split.into(),
            Some("Mod+Shift+E"),
            CommandPaletteAction::ToggleBlockSplitMode,
        ),
        builtin(
            "cmd-mode-source",
            format!("{} · {}", s.shortcuts_item_toggle_markdown, s.block_mode_source),
            Some("Mod+Alt+1"),
            CommandPaletteAction::SetBlockModeSource,
        ),
        builtin(
            "cmd-mode-split",
            format!("{} · {}", s.shortcuts_item_toggle_markdown, s.block_mode_split),
            Some("Mod+Alt+2"),
            CommandPaletteAction::SetBlockModeSplit,
        ),
        builtin(
            "cmd-mode-preview",
            format!("{} · {}", s.shortcuts_item_toggle_markdown, s.block_mode_preview),
            Some("Mod+Alt+3"),
            CommandPaletteAction::SetBlockModePreview,
        ),
        builtin(
            "cmd-lang-picker",
            s.block_lang_label.into(),
            Some("Mod+L"),
            CommandPaletteAction::OpenLanguagePicker,
        ),
        builtin(
            "cmd-sync-now",
            s.devices_sync_now.into(),
            None,
            CommandPaletteAction::TriggerSyncNow,
        ),
        builtin(
            "cmd-theme-system",
            format!("{} · {}", s.theme_label, s.theme_system),
            None,
            CommandPaletteAction::SwitchTheme(ThemePreference::System),
        ),
        builtin(
            "cmd-theme-light",
            format!("{} · {}", s.theme_label, s.theme_light),
            None,
            CommandPaletteAction::SwitchTheme(ThemePreference::Light),
        ),
        builtin(
            "cmd-theme-dark",
            format!("{} · {}", s.theme_label, s.theme_dark),
            None,
            CommandPaletteAction::SwitchTheme(ThemePreference::Dark),
        ),
        builtin(
            "cmd-palette-warm",
            s.cmd_palette_warm.into(),
            None,
            CommandPaletteAction::SwitchPalette(ThemePalette::EditorialWarm),
        ),
        builtin(
            "cmd-palette-quartz",
            s.cmd_palette_quartz.into(),
            None,
            CommandPaletteAction::SwitchPalette(ThemePalette::QuartzCool),
        ),
        builtin(
            "cmd-locale",
            s.lang_switch_label.into(),
            None,
            CommandPaletteAction::ToggleLocale,
        ),
        builtin(
            "cmd-vim",
            s.topbar_vim.into(),
            None,
            CommandPaletteAction::ToggleVimMode,
        ),
        builtin(
            "cmd-shortcuts",
            s.topbar_shortcuts.into(),
            Some("Mod+/"),
            CommandPaletteAction::OpenShortcuts,
        ),
    ];

    let is_zh = locale == Locale::ZhCn;
    // Rank deduplicated plugin actions by enabled state + focused block language affinity and place them FIRST
    // (matching Web's Command Palette where plugin actions appear immediately above the fold).
    let mut plugin_entries: Vec<(bool, bool, CommandPaletteEntry)> = Vec::new();
    for item in catalog {
        if item.summary.id == "quick-excerpt" {
            continue;
        }
        let is_exec = item.summary.runtime.eq_ignore_ascii_case("exec");
        let is_tier2 = item.summary.tier2_capable && !is_exec;
        let badge = if is_tier2 {
            s.plugins_runtime_vault_safe.to_string()
        } else if is_exec {
            s.plugins_runtime_local_tool.to_string()
        } else {
            s.plugins_runtime_standard_sandbox.to_string()
        };
        let (loc_name, loc_desc) = crate::workbench_panels::localized_plugin_title_and_desc(
            &item.summary.id,
            &item.summary.name,
            item.summary.description.as_deref(),
            is_zh,
        );
        let short_name = crate::workbench_panels::localized_plugin_short_name(
            &item.summary.id,
            &item.summary.name,
            is_zh,
        );
        let deduped = crate::workbench_panels::deduplicated_plugin_actions(&item.actions);
        for act in deduped {
            let lang_matches = act.languages.is_empty()
                || focused_lang.is_some_and(|l| {
                    act.languages
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(l))
                });
            let is_lang_specific_match = !act.languages.is_empty() && lang_matches;
            let disabled_reason = if focused_block_locked {
                if !vault_unlocked {
                    Some(s.vault_locked.to_string())
                } else if !is_tier2 {
                    Some(s.plugins_runtime_standard_sandbox.to_string())
                } else if !lang_matches {
                    Some(crate::workbench_panels::format_required_languages_hint(
                        &act.languages,
                        is_zh,
                    ))
                } else {
                    None
                }
            } else if !lang_matches {
                Some(crate::workbench_panels::format_required_languages_hint(
                    &act.languages,
                    is_zh,
                ))
            } else if focused_lang.is_none() && act.slot != PluginSlot::Command {
                Some(
                    if is_zh {
                        "需先选中块"
                    } else {
                        "No active block"
                    }
                    .to_string(),
                )
            } else {
                None
            };
            let meta = crate::workbench_panels::localized_plugin_action_meta(
                &item.summary.id,
                act.slot,
                &act.action_id,
                &act.title,
                &act.languages,
                loc_desc.as_deref(),
                is_zh,
            );
            let is_enabled = disabled_reason.is_none();
            let search_keywords = format!(
                "{} {} {} {} {} {} {}",
                item.summary.id,
                loc_name,
                item.summary.name,
                act.action_id,
                act.title,
                act.slot.as_str(),
                act.languages.join(" "),
            );
            plugin_entries.push((
                is_enabled,
                is_lang_specific_match,
                CommandPaletteEntry {
                    id: format!(
                        "plugin-{}-{}-{}",
                        item.summary.id,
                        act.slot.as_str(),
                        act.action_id
                    ),
                    group: s.cmd_group_plugins.into(),
                    title: meta.title,
                    subtitle: Some(meta.description),
                    plugin_tag: Some(format!("{short_name} · {}", meta.slot_label)),
                    search_keywords,
                    shortcut: None,
                    badge: Some(badge.clone()),
                    disabled_reason,
                    action: CommandPaletteAction::InvokePlugin {
                        plugin_id: item.summary.id.clone(),
                        slot: act.slot,
                        action_id: act.action_id.clone(),
                        requires_vault: is_tier2,
                    },
                },
            ));
        }
    }
    plugin_entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut final_entries: Vec<CommandPaletteEntry> =
        plugin_entries.into_iter().map(|(_, _, entry)| entry).collect();
    final_entries.extend(entries);
    final_entries
}

#[derive(Clone, Debug, Default)]
pub struct BufferSwitcherState {
    pub query: String,
    pub selected_index: usize,
}

impl BufferSwitcherState {
    pub fn rank_buffers<'a>(&self, buffers: &'a [BufferDto]) -> Vec<(usize, &'a BufferDto)> {
        let q = self.query.trim();
        let mut matches: Vec<(u32, usize, &'a BufferDto)> = buffers
            .iter()
            .enumerate()
            .filter_map(|(ix, buf)| {
                if q.is_empty() {
                    return Some((1000u32.saturating_sub(ix as u32), ix, buf));
                }
                match_buffer_name(&buf.name, q).map(|m| (m.score, ix, buf))
            })
            .collect();
        if !q.is_empty() {
            matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        }
        matches.into_iter().map(|(_, ix, buf)| (ix, buf)).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindMatch {
    pub block_id: String,
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Clone, Debug, Default)]
pub struct FindBarState {
    pub open: bool,
    pub replace_open: bool,
    pub case_sensitive: bool,
    pub query: String,
    pub replace_text: String,
    pub matches: Vec<FindMatch>,
    pub current_idx: usize,
    pub has_jumped: bool,
}

impl FindBarState {
    /// Scrub search queries and cached byte-offsets when Vault locks.
    pub fn scrub_on_vault_lock(&mut self) {
        self.query.clear();
        self.replace_text.clear();
        self.matches.clear();
        self.current_idx = 0;
        self.has_jumped = false;
        self.open = false;
        self.replace_open = false;
    }

    pub fn recompute<'a>(&mut self, blocks: impl IntoIterator<Item = (&'a str, &'a str)>) {
        self.matches.clear();
        self.has_jumped = false;
        let needle = self.query.as_str();
        if needle.is_empty() {
            self.current_idx = 0;
            return;
        }
        if self.case_sensitive {
            for (bid, text) in blocks {
                let mut start = 0;
                while let Some(pos) = text[start..].find(needle) {
                    let abs = start + pos;
                    self.matches.push(FindMatch {
                        block_id: bid.to_string(),
                        byte_start: abs,
                        byte_end: abs + needle.len(),
                    });
                    start = abs + needle.len().max(1);
                }
            }
        } else {
            let needle_lower = needle.to_lowercase();
            for (bid, text) in blocks {
                // Build a char-aligned map from lowered byte indices back to original byte indices
                // so multi-byte case expansions (e.g. 'İ' -> "i\u{307}") never slice mid-char.
                let mut text_lower = String::with_capacity(text.len());
                let mut orig_start_by_lower_byte: Vec<usize> = Vec::with_capacity(text.len() + 1);
                let mut orig_end_by_lower_byte: Vec<usize> = Vec::with_capacity(text.len() + 1);
                for (orig_idx, ch) in text.char_indices() {
                    let orig_end = orig_idx + ch.len_utf8();
                    for lch in ch.to_lowercase() {
                        let start_len = text_lower.len();
                        text_lower.push(lch);
                        for _ in start_len..text_lower.len() {
                            orig_start_by_lower_byte.push(orig_idx);
                            orig_end_by_lower_byte.push(orig_end);
                        }
                    }
                }
                let mut start = 0;
                while let Some(pos) = text_lower[start..].find(&needle_lower) {
                    let abs = start + pos;
                    let end = abs + needle_lower.len();
                    if abs < orig_start_by_lower_byte.len()
                        && end > abs
                        && end <= orig_end_by_lower_byte.len()
                    {
                        let orig_start = orig_start_by_lower_byte[abs];
                        let orig_end = orig_end_by_lower_byte[end - 1];
                        self.matches.push(FindMatch {
                            block_id: bid.to_string(),
                            byte_start: orig_start,
                            byte_end: orig_end,
                        });
                    }
                    let step = needle_lower.len().max(1);
                    let mut next = abs + step;
                    while next < text_lower.len() && !text_lower.is_char_boundary(next) {
                        next += 1;
                    }
                    start = next;
                    if start >= text_lower.len() {
                        break;
                    }
                }
            }
        }
        if self.matches.is_empty() {
            self.current_idx = 0;
        } else if self.current_idx >= self.matches.len() {
            self.current_idx = 0;
        }
    }

    pub fn step_next(&mut self) -> Option<&FindMatch> {
        if self.matches.is_empty() {
            return None;
        }
        if !self.has_jumped {
            self.has_jumped = true;
            if self.current_idx >= self.matches.len() {
                self.current_idx = 0;
            }
            return self.matches.get(self.current_idx);
        }
        self.current_idx = (self.current_idx + 1) % self.matches.len();
        self.matches.get(self.current_idx)
    }

    pub fn step_prev(&mut self) -> Option<&FindMatch> {
        if self.matches.is_empty() {
            return None;
        }
        if !self.has_jumped {
            self.has_jumped = true;
            self.current_idx = self.matches.len() - 1;
            return self.matches.get(self.current_idx);
        }
        self.current_idx = if self.current_idx == 0 {
            self.matches.len() - 1
        } else {
            self.current_idx - 1
        };
        self.matches.get(self.current_idx)
    }
}

#[derive(Clone, Default)]
pub struct CommandPaletteActions {
    pub query_input: Option<Entity<InputState>>,
    pub plugin_count: usize,
    pub on_open_plugins: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_execute: Option<Rc<dyn Fn(CommandPaletteAction, &mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Clone, Default)]
pub struct BufferSwitcherActions {
    pub query_input: Option<Entity<InputState>>,
    pub on_select_buffer: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_create_buffer: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_rename_buffer: Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>>,
    pub on_move_buffer: Option<Rc<dyn Fn(String, isize, &mut Window, &mut App)>>,
    pub on_delete_buffer: Option<Rc<dyn Fn(String, String, usize, &mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Clone, Default)]
pub struct FindBarActions {
    pub find_input: Option<Entity<InputState>>,
    pub replace_input: Option<Entity<InputState>>,
    pub on_prev: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_next: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_case: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_replace: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_replace_all: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Clone, Default)]
pub struct VaultDialogActions {
    pub passphrase_input: Option<Entity<InputState>>,
    pub new_passphrase_input: Option<Entity<InputState>>,
    pub confirm_passphrase_input: Option<Entity<InputState>>,
    pub recovery_words_input: Option<Entity<InputState>>,
    pub on_select_tab: Option<Rc<dyn Fn(VaultDialogTab, &mut Window, &mut App)>>,
    pub on_biometric_unlock: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_passphrase_unlock: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_toggle_enroll_checkbox: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_init_vault: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_change_passphrase: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_recover_with_words: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_enroll_biometric: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_disable_biometric: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_lock_now: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_rekey_blocked_ops: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickCaptureHit {
    pub block_id: String,
    pub buffer_id: String,
    pub buffer_name: String,
    pub lang: String,
    pub preview: String,
}

#[derive(Clone, Debug, Default)]
pub struct QuickCaptureState {
    pub query: String,
    pub selected_index: usize,
    pub local_hits: Vec<QuickCaptureHit>,
    pub remote_hits: Vec<QuickCaptureHit>,
    pub search_req_seq: u64,
    pub summoned_from_hidden: bool,
}

impl QuickCaptureState {
    pub fn merged_hits(&self) -> Vec<QuickCaptureHit> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for hit in self.local_hits.iter().chain(self.remote_hits.iter()) {
            if seen.insert(hit.block_id.clone()) {
                out.push(hit.clone());
            }
            if out.len() >= 12 {
                break;
            }
        }
        out
    }

    pub fn scrub(&mut self) {
        self.query.clear();
        self.selected_index = 0;
        self.local_hits.clear();
        self.remote_hits.clear();
        self.summoned_from_hidden = false;
    }
}

#[derive(Clone, Default)]
pub struct QuickCaptureActions {
    pub input: Option<Entity<InputState>>,
    pub default_buffer: String,
    pub on_select_hit: Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>>,
    pub on_capture_new: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Clone, Default)]
pub struct AppearancePopoverActions {
    pub default_buffer_input: Option<Entity<InputState>>,
    pub on_save_default_buffer: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_set_theme: Option<Rc<dyn Fn(ThemePreference, &mut Window, &mut App)>>,
    pub on_set_palette: Option<Rc<dyn Fn(ThemePalette, &mut Window, &mut App)>>,
    pub on_set_locale: Option<Rc<dyn Fn(Locale, &mut Window, &mut App)>>,
    pub on_toggle_vim: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_set_hotkey: Option<Rc<dyn Fn(HotkeyPreset, &mut Window, &mut App)>>,
    pub recording_hotkey_slot: Option<GlobalHotkeySlot>,
    pub on_toggle_record_hotkey: Option<Rc<dyn Fn(GlobalHotkeySlot, &mut Window, &mut App)>>,
    pub on_set_global_hotkey:
        Option<Rc<dyn Fn(GlobalHotkeySlot, GlobalHotkeyBinding, &mut Window, &mut App)>>,
    pub on_copy_cli_command: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_toggle_hide_dock: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_diagnostics: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_open_shortcuts: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_open_plugins: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_open_devices: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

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

pub fn render_command_palette_modal(
    state: &CommandPaletteState,
    locale: Locale,
    actions: CommandPaletteActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let filtered = state.filtered_entries();

    let mut body = div().flex().flex_col().w_full();

    // Header search row
    let open_plugins_cb = actions.on_open_plugins.clone();
    let plugin_count = actions.plugin_count;
    let search_row = div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(
            div()
                .text_sm()
                .text_color(pal.text_muted)
                .child(IconName::Search),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when_some(actions.query_input.clone(), |el, input| {
                    el.child(Input::new(&input).appearance(false).cleanable(true))
                })
                .when(actions.query_input.is_none(), |el| {
                    el.child(
                        div()
                            .text_sm()
                            .text_color(pal.text_muted)
                            .child(s.cmd_filter_placeholder),
                    )
                }),
        )
        .when_some(open_plugins_cb, |el, cb| {
            let label = if locale == Locale::ZhCn {
                format!("插件管理 ({plugin_count})")
            } else {
                format!("Plugins ({plugin_count})")
            };
            el.child(
                UiButton::new("cmd-open-plugins")
                    .secondary()
                    .compact()
                    .label(label)
                    .on_click(move |_, window, cx| {
                        cb(window, cx);
                    }),
            )
        })
        .child(ui_keycap("Esc", &pal));
    body = body.child(search_row);

    let mut list = div()
        .id("command-palette-scroll")
        .flex()
        .flex_col()
        .max_h(px(364.0))
        .overflow_y_scrollbar()
        .px_2()
        .pt_2()
        .pb_3()
        .pr_3()
        .gap(px(2.0));

    let q_trimmed = state.query.trim();
    if filtered.is_empty() {
        list = list.child(
            div()
                .px_3()
                .py_6()
                .text_sm()
                .text_color(pal.text_muted)
                .child(s.cmd_empty_filter),
        );
    } else {
        let mut last_group: Option<&str> = None;
        for (pos, (orig_ix, entry)) in filtered.into_iter().enumerate() {
            if last_group != Some(entry.group.as_str()) {
                last_group = Some(entry.group.as_str());
                list = list.child(
                    div()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(entry.group.clone()),
                );
            }
            let selected = pos == state.selected_index;
            let disabled = entry.disabled_reason.is_some();
            let act_clone = entry.action.clone();
            let on_exec = actions.on_execute.clone();
            let is_vault_safe_badge = entry
                .badge
                .as_deref()
                .is_some_and(|b| b == s.plugins_runtime_vault_safe);

            let title_segments = if q_trimmed.is_empty() {
                vec![crate::buffer_match::HighlightSegment {
                    text: entry.title.clone(),
                    highlighted: false,
                }]
            } else if let Some(m) = match_buffer_name(&entry.title, q_trimmed) {
                split_highlight_segments(&entry.title, &m.ranges)
            } else {
                vec![crate::buffer_match::HighlightSegment {
                    text: entry.title.clone(),
                    highlighted: false,
                }]
            };
            let mut title_el = div()
                .flex()
                .items_center()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap();
            for seg in title_segments {
                title_el = title_el.child(
                    div()
                        .text_sm()
                        .font_weight(if seg.highlighted || selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if disabled {
                            pal.text_muted
                        } else if seg.highlighted {
                            pal.accent
                        } else {
                            pal.text
                        })
                        .child(seg.text),
                );
            }

            let row_debug_id = entry.id.clone();
            let row = div()
                .id(("cmd-row", orig_ix))
                .debug_selector(move || format!("cmd-row:{row_debug_id}"))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py(px(7.0))
                .rounded(px(8.0))
                .when(selected, |el| el.bg(pal.bg_active))
                .when(
                    entry.subtitle.is_some() || entry.disabled_reason.is_some(),
                    |el| {
                        let tip_title: SharedString = entry.title.clone().into();
                        let tip_desc: SharedString =
                            entry.subtitle.clone().unwrap_or_default().into();
                        let tip_disabled: Option<SharedString> =
                            entry.disabled_reason.clone().map(Into::into);
                        el.tooltip_show_delay(COMMAND_TOOLTIP_SHOW_DELAY)
                            .tooltip(move |window, cx| {
                                build_command_description_tooltip(
                                    tip_title.clone(),
                                    tip_desc.clone(),
                                    tip_disabled.clone(),
                                    window,
                                    cx,
                                )
                            })
                    },
                )
                .when(!disabled, |el| {
                    el.cursor_pointer()
                        .when(!selected, |r| r.hover(|h| h.bg(pal.bg_hover)))
                        .active(|a| a.bg(pal.bg_active))
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_exec {
                                cb(act_clone.clone(), window, cx);
                            }
                        })
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(title_el)
                                .when_some(entry.plugin_tag.clone(), |el, tag| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(pal.bg_elev)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .text_xs()
                                            .text_color(pal.text_secondary)
                                            .child(tag),
                                    )
                                })
                                .when_some(entry.badge.clone(), |el, badge| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(if is_vault_safe_badge {
                                                pal.amber_soft
                                            } else {
                                                pal.bg_inset
                                            })
                                            .text_xs()
                                            .text_color(if is_vault_safe_badge {
                                                pal.amber
                                            } else {
                                                pal.text_muted
                                            })
                                            .child(badge),
                                    )
                                }),
                        )
                        .when(
                            entry.subtitle.is_some() || entry.disabled_reason.is_some(),
                            |el| {
                                el.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .when_some(entry.subtitle.clone(), |row, sub| {
                                            row.child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .text_xs()
                                                    .text_color(pal.text_muted)
                                                    .child(sub),
                                            )
                                        })
                                        .when_some(entry.disabled_reason.clone(), |row, reason| {
                                            row.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.amber)
                                                    .child(reason),
                                            )
                                        }),
                                )
                            },
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(entry.shortcut.clone(), |el, sc| {
                            el.child(ui_keycap(sc, &pal))
                        }),
                );
            list = list.child(row);
        }
    }

    body = body.child(list).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .rounded_b(px(R_MODAL))
            .border_t_1()
            .border_color(pal.border_subtle)
            .bg(pal.bg_elev)
            .text_xs()
            .text_color(pal.text_muted)
            .child(if locale == Locale::ZhCn {
                "↑↓ 选择 · ↵ 执行 · Esc 关闭"
            } else {
                "↑↓ Select · ↵ Run · Esc Close"
            }),
    );
    render_modal_backdrop(
        "modal-command-palette",
        640.0,
        actions.on_close,
        body.into_any_element(),
        cx,
    )
}

pub fn render_buffer_switcher_modal(
    state: &BufferSwitcherState,
    buffers: &[BufferDto],
    active_buffer_id: Option<&str>,
    locale: Locale,
    actions: BufferSwitcherActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let ranked = state.rank_buffers(buffers);
    let total_buffers = buffers.len();

    let mut body = div().flex().flex_col().w_full();

    // Search header
    body = body.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(pal.border_subtle)
            .child(
                div()
                    .text_sm()
                    .text_color(pal.text_muted)
                    .child(IconName::BookOpen),
            )
            .child(
                div()
                    .flex_1()
                    .when_some(actions.query_input.clone(), |el, input| {
                        el.child(Input::new(&input).appearance(false).cleanable(true))
                    })
                    .when(actions.query_input.is_none(), |el| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.sidebar_filter_placeholder),
                        )
                    }),
            )
            .child(ui_keycap("Esc", &pal)),
    );

    let mut list = div()
        .id("buffer-switcher-scroll")
        .flex()
        .flex_col()
        .max_h(px(360.0))
        .overflow_y_scrollbar()
        .p_2()
        .gap(px(2.0));

    let q_trimmed = state.query.trim();
    if ranked.is_empty() && q_trimmed.is_empty() {
        list = list.child(
            div()
                .px_3()
                .py_6()
                .text_sm()
                .text_color(pal.text_muted)
                .child(s.sidebar_empty_filter),
        );
    } else {
        for (pos, (_ix, buf)) in ranked.iter().enumerate() {
            let is_active = active_buffer_id == Some(buf.id.as_str());
            let selected = pos == state.selected_index;
            let segments = if q_trimmed.is_empty() {
                vec![crate::buffer_match::HighlightSegment {
                    text: buf.name.clone(),
                    highlighted: false,
                }]
            } else if let Some(m) = match_buffer_name(&buf.name, q_trimmed) {
                split_highlight_segments(&buf.name, &m.ranges)
            } else {
                vec![crate::buffer_match::HighlightSegment {
                    text: buf.name.clone(),
                    highlighted: false,
                }]
            };
            let count = buf.block_count.unwrap_or(0);
            let count_label = if count == 1 {
                s.sidebar_block_count_one.to_string()
            } else {
                format_count(s.sidebar_block_count, count)
            };

            let bid_select = buf.id.clone();
            let bid_rename = buf.id.clone();
            let name_rename = buf.name.clone();
            let bid_up = buf.id.clone();
            let bid_dn = buf.id.clone();
            let bid_del = buf.id.clone();
            let name_del = buf.name.clone();
            let on_select = actions.on_select_buffer.clone();
            let on_rename = actions.on_rename_buffer.clone();
            let on_move_up = actions.on_move_buffer.clone();
            let on_move_dn = actions.on_move_buffer.clone();
            let on_del = actions.on_delete_buffer.clone();
            let can_reorder = q_trimmed.is_empty() && total_buffers > 1;
            let is_first = pos == 0;
            let is_last = pos + 1 >= ranked.len();

            let mut name_row = div().flex().items_center().min_w_0();
            for seg in segments {
                name_row = name_row.child(
                    div()
                        .text_sm()
                        .font_weight(if seg.highlighted || is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if seg.highlighted {
                            pal.accent
                        } else {
                            pal.text
                        })
                        .child(seg.text),
                );
            }

            let row = div()
                .id(("buf-switch-row", pos))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py(px(7.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .when(selected, |el| el.bg(pal.bg_active))
                .when(!selected, |el| el.hover(|h| h.bg(pal.bg_hover)))
                .active(|a| a.bg(pal.bg_active))
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_select {
                        cb(bid_select.clone(), window, cx);
                    }
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(name_row)
                        .when(is_active, |el| {
                            el.child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(pal.bg_inset)
                                    .text_xs()
                                    .text_color(pal.accent)
                                    .child(s.sidebar_current),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .font_features(tnum_features())
                                .child(count_label),
                        )
                        .when(can_reorder, |el| {
                            el.child(
                                UiButton::new(("buf-sw-up", pos))
                                    .ghost()
                                    .compact()
                                    .disabled(is_first)
                                    .icon(IconName::ArrowUp)
                                    .stop_propagation()
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(ref cb) = on_move_up {
                                            cb(bid_up.clone(), -1, window, cx);
                                        }
                                    }),
                            )
                            .child(
                                UiButton::new(("buf-sw-dn", pos))
                                    .ghost()
                                    .compact()
                                    .disabled(is_last)
                                    .icon(IconName::ArrowDown)
                                    .stop_propagation()
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(ref cb) = on_move_dn {
                                            cb(bid_dn.clone(), 1, window, cx);
                                        }
                                    }),
                            )
                        })
                        .child(
                            UiButton::new(("buf-sw-rename", pos))
                                .ghost()
                                .compact()
                                .icon(IconName::SquarePen)
                                .stop_propagation()
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(ref cb) = on_rename {
                                        cb(
                                            bid_rename.clone(),
                                            name_rename.clone(),
                                            window,
                                            cx,
                                        );
                                    }
                                }),
                        )
                        .when(total_buffers > 1, |el| {
                            el.child(
                                UiButton::new(("buf-sw-del", pos))
                                    .danger_ghost()
                                    .compact()
                                    .icon(IconName::Trash)
                                    .stop_propagation()
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(ref cb) = on_del {
                                            cb(
                                                bid_del.clone(),
                                                name_del.clone(),
                                                count,
                                                window,
                                                cx,
                                            );
                                        }
                                    }),
                            )
                        }),
                );
            list = list.child(row);
        }
    }

    let show_create_row =
        !q_trimmed.is_empty() && !buffers.iter().any(|b| b.name.eq_ignore_ascii_case(q_trimmed));
    if show_create_row {
        let create_name = q_trimmed.to_string();
        let on_create = actions.on_create_buffer.clone();
        let create_label = format_placeholders(s.sidebar_create_inline, &[("name", q_trimmed)]);
        let create_selected = state.selected_index == ranked.len();
        list = list.child(
            div()
                .id("buf-switch-inline-create")
                .mt_1()
                .px_3()
                .py(px(7.0))
                .rounded(px(8.0))
                .when(create_selected, |el| el.bg(pal.bg_active))
                .when(!create_selected, |el| el.bg(pal.accent_soft))
                .border_1()
                .border_color(if create_selected {
                    pal.border_focus
                } else {
                    pal.accent.alpha(0.24)
                })
                .cursor_pointer()
                .when(!create_selected, |el| el.hover(|h| h.bg(pal.accent_soft_hover)))
                .active(|a| a.bg(pal.accent_soft_active))
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_create {
                        cb(create_name.clone(), window, cx);
                    }
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .text_color(pal.accent)
                        .child(IconName::Plus)
                        .child(create_label),
                ),
        );
    }

    body = body.child(list).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .rounded_b(px(R_MODAL))
            .border_t_1()
            .border_color(pal.border_subtle)
            .bg(pal.bg_elev)
            .text_xs()
            .text_color(pal.text_muted)
            .font_features(tnum_features())
            .child(if locale == Locale::ZhCn {
                format!("共 {total_buffers} 个笔记本")
            } else {
                format!("{total_buffers} notebooks")
            })
            .child(if locale == Locale::ZhCn {
                "↑↓ 选择 · ⌥↑↓ 排序 · F2 重命名 · ↵ 切换"
            } else {
                "↑↓ Select · ⌥↑↓ Reorder · F2 Rename · ↵ Switch"
            }),
    );
    render_modal_backdrop(
        "modal-buffer-switcher",
        540.0,
        actions.on_close,
        body.into_any_element(),
        cx,
    )
}

pub fn render_find_bar(
    state: &FindBarState,
    locale: Locale,
    actions: FindBarActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let count_text = if state.query.is_empty() {
        String::new()
    } else if state.matches.is_empty() {
        format_count(s.find_matches, 0)
    } else {
        format!("{} / {}", state.current_idx + 1, state.matches.len())
    };

    let on_prev = actions.on_prev.clone();
    let on_next = actions.on_next.clone();
    let on_case = actions.on_toggle_case.clone();
    let on_toggle_rep = actions.on_toggle_replace.clone();
    let on_rep_all = actions.on_replace_all.clone();
    let on_close = actions.on_close.clone();

    let mut bar = div()
        .id("workbench-find-bar")
        .key_context("FindBar")
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_2()
        .bg(pal.bg_elev)
        .border_b_1()
        .border_color(pal.border_subtle);

    let find_row = div()
        .w_full()
        .max_w(px(960.0))
        .mx_auto()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w(px(220.0))
                .when_some(actions.find_input.clone(), |el, input| {
                    el.child(Input::new(&input).small().cleanable(true))
                })
                .when(actions.find_input.is_none(), |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(pal.text_muted)
                            .child(s.find_placeholder),
                    )
                }),
        )
        .when(!count_text.is_empty(), |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(pal.text_muted)
                    .font_features(tnum_features())
                    .child(count_text),
            )
        })
        .child(
            UiButton::new("find-case-toggle")
                .ghost()
                .medium()
                .selected(state.case_sensitive)
                .label("Aa")
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_case {
                        cb(window, cx);
                    }
                }),
        )
        .child(
            UiButton::new("find-prev-btn")
                .ghost()
                .medium()
                .icon(IconName::ArrowUp)
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_prev {
                        cb(window, cx);
                    }
                }),
        )
        .child(
            UiButton::new("find-next-btn")
                .ghost()
                .medium()
                .icon(IconName::ArrowDown)
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_next {
                        cb(window, cx);
                    }
                }),
        )
        .child(
            UiButton::new("find-toggle-replace")
                .ghost()
                .medium()
                .selected(state.replace_open)
                .label(if locale == Locale::ZhCn {
                    "替换"
                } else {
                    "Replace"
                })
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_toggle_rep {
                        cb(window, cx);
                    }
                }),
        )
        .child(ui_close_button(
            "find-close-btn",
            s.common_close,
            move |_, window, cx| {
                if let Some(ref cb) = on_close {
                    cb(window, cx);
                }
            },
        ));
    bar = bar.child(find_row);

    if state.replace_open {
        let replace_row = div()
            .w_full()
            .max_w(px(960.0))
            .mx_auto()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.0))
                    .when_some(actions.replace_input.clone(), |el, input| {
                        el.child(Input::new(&input).small().cleanable(true))
                    }),
            )
            .child(
                UiButton::new("find-replace-all-btn")
                    .primary()
                    .medium()
                    .label(s.find_replace_all)
                    .disabled(state.matches.is_empty())
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_rep_all {
                            cb(window, cx);
                        }
                    }),
            );
        bar = bar.child(replace_row);
    }

    bar.into_any_element()
}

pub fn render_shortcuts_modal(
    prefs: &DesktopPrefs,
    on_open_prefs: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let locale = prefs.locale;
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let os = DesktopOs::current();
    let win_hk_label = prefs.effective_window_hotkey().display_label(os, locale);
    let qc_hk_label = prefs
        .effective_quick_capture_hotkey()
        .display_label(os, locale);
    let qe_hk_label = prefs
        .effective_quick_excerpt_hotkey()
        .display_label(os, locale);

    let row = |label: &'static str, chord: &'static str| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py(px(5.0))
            .child(div().text_sm().text_color(pal.text_secondary).child(label))
            .child(ui_keycap(format_shortcut(chord), &pal))
    };

    let row_dyn = |label: &'static str, chord: String| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py(px(5.0))
            .child(div().text_sm().text_color(pal.text_secondary).child(label))
            .child(ui_keycap(chord, &pal))
    };

    let section = |title: &'static str, rows: Vec<(&'static str, &'static str)>| {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .pb_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(title),
            )
            .children(rows.into_iter().map(|(l, c)| row(l, c)))
    };

    let global_section = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .pb_1()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_muted)
                        .child(s.shortcuts_group_global),
                )
                .when_some(on_open_prefs, |el, cb| {
                    el.child(
                        UiButton::new("shortcuts-open-prefs")
                            .debug_selector(|| "shortcuts-open-prefs-hotkeys".to_string())
                            .soft_accent()
                            .compact()
                            .trailing_icon(IconName::ChevronRight)
                            .label(s.shortcuts_customize_in_prefs)
                            .on_click(move |_, window, cx| {
                                cb(window, cx);
                            }),
                    )
                }),
        )
        .child(row_dyn(s.prefs_global_hotkey, win_hk_label))
        .child(row_dyn(s.prefs_quick_capture_hotkey, qc_hk_label))
        .child(row_dyn(s.prefs_quick_excerpt_hotkey, qe_hk_label));

    let close_btn = on_close.clone();
    let content = div()
        .flex()
        .flex_col()
        .gap_4()
        .p_5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(IconName::Keyboard)
                        .child(s.shortcuts_modal_title),
                )
                .child(ui_close_button("shortcuts-close", s.common_close, move |_, window, cx| {
                    if let Some(ref cb) = close_btn {
                        cb(window, cx);
                    }
                })),
        )
        .child(
            div()
                .grid()
                .grid_cols(2)
                .gap_6()
                .child(section(
                    s.shortcuts_group_blocks,
                    vec![
                        (s.shortcuts_item_new_block, "Mod+Enter"),
                        (s.shortcuts_item_switch_block, "Mod+Alt+Up/Down"),
                        (s.shortcuts_item_move_block, "Mod+Alt+Shift+Up/Down"),
                        (s.shortcuts_item_focus_lang, "Mod+L"),
                        (s.shortcuts_item_toggle_markdown, "Mod+E"),
                        (s.shortcuts_item_toggle_split, "Mod+Shift+E"),
                        (s.shortcuts_item_direct_modes, "Mod+Alt+1/2/3"),
                        (s.shortcuts_item_format_block, "Mod+Shift+F"),
                        (s.shortcuts_item_copy_block, "Mod+Shift+C"),
                    ],
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_5()
                        .child(section(
                            s.shortcuts_group_navigation,
                            vec![
                                (s.shortcuts_item_quick_capture, "Mod+Shift+N"),
                                (s.shortcuts_item_reader_mode, "Mod+Shift+R"),
                                (s.shortcuts_item_command_palette, "Mod+K"),
                                (s.shortcuts_item_switch_buffer, "Mod+P"),
                                (
                                    if locale == Locale::ZhCn {
                                        "切换上/下一个笔记本"
                                    } else {
                                        "Previous / Next notebook"
                                    },
                                    "Mod+[/]",
                                ),
                                (
                                    if locale == Locale::ZhCn {
                                        "折叠 / 展开侧边栏"
                                    } else {
                                        "Toggle sidebar"
                                    },
                                    "Mod+B",
                                ),
                                (s.shortcuts_item_find, "Mod+F"),
                                (s.shortcuts_item_toggle_clip, "Mod+\\"),
                                (s.shortcuts_item_show_shortcuts, "Mod+/"),
                                (s.shortcuts_item_close, "Esc"),
                            ],
                        ))
                        .child(global_section)
                        .child(section(
                            s.shortcuts_group_vault,
                            vec![(s.shortcuts_item_lock_vault, "Mod+Shift+L")],
                        )),
                ),
        )
        .child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .justify_end()
                .gap_1p5()
                .text_xs()
                .text_color(pal.text_muted)
                .child(ui_keycap("Esc", &pal))
                .child(s.shortcuts_item_close),
        );

    render_modal_backdrop(
        "modal-shortcuts",
        700.0,
        on_close,
        content.into_any_element(),
        cx,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_vault_dialog(
    is_locked: bool,
    has_header: bool,
    active_tab: VaultDialogTab,
    vault_panel: &VaultPanelState,
    blocked_ops: &[BlockedTier2OpDto],
    locale: Locale,
    actions: VaultDialogActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let avail: &BiometricAvailability = &vault_panel.availability;
    let enrolled = vault_panel.enrolled;
    let auth_loading = vault_panel.auth_in_flight.is_some();

    let close_top = actions.on_close.clone();
    let mut box_col = div().flex().flex_col().gap_3().p_5();

    box_col = box_col.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .child(if is_locked {
                        IconName::Lock
                    } else {
                        IconName::LockOpen
                    })
                    .child(if !has_header {
                        s.vault_init_title
                    } else if is_locked {
                        s.vault_unlock_title
                    } else {
                        s.vault_unlocked_title
                    }),
            )
            .child(ui_close_button("vault-dlg-close", s.common_close, move |_, window, cx| {
                if let Some(ref cb) = close_top {
                    cb(window, cx);
                }
            })),
    );

    if has_header {
        let on_tab_1 = actions.on_select_tab.clone();
        let on_tab_2 = actions.on_select_tab.clone();
        let on_tab_3 = actions.on_select_tab.clone();
        box_col = box_col.child(
            div()
                .flex()
                .items_center()
                .pb_2p5()
                .border_b_1()
                .border_color(pal.border_subtle)
                .child(
                    ui_segmented_track(false, &pal)
                        .child(
                            ui_segmented_item(
                                "vault-tab-main",
                                s.vault_tab_unlock,
                                active_tab == VaultDialogTab::UnlockOrStatus,
                                false,
                                &pal,
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_tab_1 {
                                    cb(VaultDialogTab::UnlockOrStatus, window, cx);
                                }
                            }),
                        )
                        .child(
                            ui_segmented_item(
                                "vault-tab-recover",
                                s.vault_forgot_btn,
                                active_tab == VaultDialogTab::Recovery,
                                false,
                                &pal,
                            )
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_tab_2 {
                                    cb(VaultDialogTab::Recovery, window, cx);
                                }
                            }),
                        )
                        .when(!is_locked, |el| {
                            el.child(
                                ui_segmented_item(
                                    "vault-tab-pass",
                                    s.vault_tab_change_pass,
                                    active_tab == VaultDialogTab::Passphrase,
                                    false,
                                    &pal,
                                )
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_tab_3 {
                                        cb(VaultDialogTab::Passphrase, window, cx);
                                    }
                                }),
                            )
                        }),
                ),
        );
    }

    if !blocked_ops.is_empty() {
        let on_rekey = actions.on_rekey_blocked_ops.clone();
        box_col = box_col.child(
            div()
                .p_3()
                .rounded(px(10.0))
                .bg(pal.amber_soft)
                .border_1()
                .border_color(pal.vault_border)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.amber)
                        .child(s.alert_needs_vault_rekey),
                )
                .when(!is_locked, |el| {
                    el.child(
                        UiButton::new("vault-rekey-rescue")
                            .primary()
                            .compact()
                            .label(s.alert_unlock_rekey)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_rekey {
                                    cb(window, cx);
                                }
                            }),
                    )
                }),
        );
    }

    if !has_header {
        let on_init = actions.on_init_vault.clone();
        box_col = box_col
            .child(
                div()
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .child(s.vault_init_note),
            )
            .when_some(actions.passphrase_input.clone(), |el, input| {
                el.child(
                    Input::new(&input)
                        .mask_toggle()
                        .content_type(InputContentType::Password),
                )
            })
            .when_some(actions.confirm_passphrase_input.clone(), |el, input| {
                el.child(
                    Input::new(&input)
                        .mask_toggle()
                        .content_type(InputContentType::Password),
                )
            })
            .child(
                div().flex().justify_end().child(
                    UiButton::new("vault-init-submit")
                        .primary()
                        .medium()
                        .label(s.vault_init_submit)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_init {
                                cb(window, cx);
                            }
                        }),
                ),
            );
    } else {
        match active_tab {
            VaultDialogTab::UnlockOrStatus => {
                if is_locked {
                    let on_bio = actions.on_biometric_unlock.clone();
                    let on_pass = actions.on_passphrase_unlock.clone();
                    let on_toggle_enroll = actions.on_toggle_enroll_checkbox.clone();
                    let enroll_after = vault_panel.enroll_on_passphrase_unlock;
                    let bio_primary = avail.available && enrolled;

                    box_col = box_col.child(
                        div()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(s.vault_unlock_note),
                    );

                    if bio_primary {
                        box_col = box_col.child(
                            UiButton::new("vault-dlg-bio-unlock")
                                .primary()
                                .large()
                                .w_full()
                                .icon(IconName::ShieldCheck)
                                .label(avail.unlock_label_for(locale))
                                .loading(auth_loading)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_bio {
                                        cb(window, cx);
                                    }
                                }),
                        );
                    }

                    box_col = box_col.when_some(actions.passphrase_input.clone(), |el, input| {
                        el.child(
                            Input::new(&input)
                                .mask_toggle()
                                .content_type(InputContentType::Password),
                        )
                    });

                    if avail.available && !enrolled {
                        box_col = box_col.child(
                            Checkbox::new("vault-dlg-enroll-check")
                                .checked(enroll_after)
                                .label(s.vault_touch_id_enable)
                                .on_click(move |checked, window, cx| {
                                    if let Some(ref cb) = on_toggle_enroll {
                                        cb(*checked, window, cx);
                                    }
                                }),
                        );
                    }

                    box_col = box_col.child(
                        div().flex().justify_end().gap_2().child(
                            UiButton::new("vault-dlg-pass-unlock")
                                .tone(if bio_primary {
                                    ActionTone::Secondary
                                } else {
                                    ActionTone::Primary
                                })
                                .medium()
                                .label(s.vault_unlock_submit)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_pass {
                                        cb(enroll_after, window, cx);
                                    }
                                }),
                        ),
                    );
                } else {
                    let on_lock = actions.on_lock_now.clone();
                    let on_disable_bio = actions.on_disable_biometric.clone();
                    let on_enroll_bio = actions.on_enroll_biometric.clone();

                    box_col = box_col.child(
                        div()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(s.vault_unlocked_note),
                    );

                    if avail.available {
                        if enrolled {
                            box_col = box_col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .py_2()
                                    .rounded(px(10.0))
                                    .bg(pal.bg_inset)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.green)
                                            .child(IconName::ShieldCheck)
                                            .child(s.vault_touch_id_enabled),
                                    )
                                    .child(
                                        UiButton::new("vault-dlg-bio-disable")
                                            .danger_ghost()
                                            .compact()
                                            .label(s.vault_touch_id_disable)
                                            .on_click(move |_, window, cx| {
                                                if let Some(ref cb) = on_disable_bio {
                                                    cb(window, cx);
                                                }
                                            }),
                                    ),
                            );
                        } else {
                            box_col = box_col
                                .when_some(actions.passphrase_input.clone(), |el, input| {
                                    el.child(
                                        Input::new(&input)
                                            .mask_toggle()
                                            .content_type(InputContentType::Password),
                                    )
                                })
                                .child(
                                    UiButton::new("vault-dlg-bio-enable")
                                        .secondary()
                                        .medium()
                                        .label(s.vault_touch_id_enable)
                                        .on_click(move |_, window, cx| {
                                            if let Some(ref cb) = on_enroll_bio {
                                                cb(window, cx);
                                            }
                                        }),
                                );
                        }
                    }

                    box_col = box_col.child(
                        div().flex().justify_end().child(
                            UiButton::new("vault-dlg-lock-now")
                                .danger()
                                .medium()
                                .label(s.vault_lock_now_btn)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_lock {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                    );
                }
            }
            VaultDialogTab::Recovery => {
                let on_recover = actions.on_recover_with_words.clone();
                box_col = box_col
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(s.vault_recover_note),
                    )
                    .when_some(actions.recovery_words_input.clone(), |el, input| {
                        el.child(Input::new(&input))
                    })
                    .child(
                        div().flex().justify_end().child(
                            UiButton::new("vault-dlg-recover-submit")
                                .primary()
                                .medium()
                                .label(s.vault_recover_submit)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_recover {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                    );
            }
            VaultDialogTab::Passphrase => {
                let on_change = actions.on_change_passphrase.clone();
                box_col = box_col
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(s.vault_change_pass_note),
                    )
                    .when_some(actions.new_passphrase_input.clone(), |el, input| {
                        el.child(
                            Input::new(&input)
                                .mask_toggle()
                                .content_type(InputContentType::Password),
                        )
                    })
                    .when_some(actions.confirm_passphrase_input.clone(), |el, input| {
                        el.child(
                            Input::new(&input)
                                .mask_toggle()
                                .content_type(InputContentType::Password),
                        )
                    })
                    .child(
                        div().flex().justify_end().child(
                            UiButton::new("vault-dlg-change-pass")
                                .primary()
                                .medium()
                                .label(s.vault_update_pass_btn)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_change {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                    );
            }
        }
    }

    if let Some(err) = &vault_panel.error_message {
        box_col = box_col.child(div().text_xs().text_color(pal.red).child(err.clone()));
    } else if let Some(info) = &vault_panel.info_message {
        box_col = box_col.child(div().text_xs().text_color(pal.green).child(info.clone()));
    }

    render_modal_backdrop(
        "modal-vault-dialog",
        460.0,
        actions.on_close,
        box_col.into_any_element(),
        cx,
    )
}

pub fn render_fresh_onboarding_view(
    data_dir: &str,
    locale: Locale,
    actions: OnboardingActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let on_local = actions.on_start_local.clone();
    let on_pair = actions.on_open_pair.clone();
    let on_recover = actions.on_open_recover.clone();
    let on_retry = actions.on_retry_connect.clone();

    div()
        .w_full()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            div()
                .w_full()
                .max_w(px(620.0))
                .flex()
                .flex_col()
                .gap_4()
                .p_6()
                .rounded(px(R_MODAL))
                .bg(pal.bg_card)
                .border_1()
                .border_color(pal.border)
                .shadow(shadow_card_focus(&pal))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text)
                                .child(s.onboard_title),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(pal.text_secondary)
                                .child(s.onboard_subtitle),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .child(data_dir.to_string()),
                        ),
                )
                .child(
                    div()
                        .p_4()
                        .rounded(px(10.0))
                        .bg(pal.bg_elev)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text)
                                .child(s.onboard_local_only_title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(s.onboard_local_only_body),
                        )
                        .child(
                            div().flex().items_center().gap_2().child(
                                UiButton::new("onboard-start-local")
                                    .primary()
                                    .large()
                                    .label(s.onboard_local_only_btn)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = on_local {
                                            cb(window, cx);
                                        }
                                    }),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    UiButton::new("onboard-open-pair")
                                        .secondary()
                                        .medium()
                                        .label(s.onboard_tab_join)
                                        .on_click(move |_, window, cx| {
                                            if let Some(ref cb) = on_pair {
                                                cb(window, cx);
                                            }
                                        }),
                                )
                                .child(
                                    UiButton::new("onboard-open-recover")
                                        .secondary()
                                        .medium()
                                        .label(s.onboard_tab_recover)
                                        .on_click(move |_, window, cx| {
                                            if let Some(ref cb) = on_recover {
                                                cb(window, cx);
                                            }
                                        }),
                                ),
                        )
                        .child(
                            UiButton::new("onboard-retry")
                                .ghost()
                                .compact()
                                .icon(IconName::RefreshCw)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_retry {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                ),
        )
        .into_any_element()
}

pub fn render_upgrade_gate_banner(
    gate: &UpgradeGateState,
    locale: Locale,
    on_copy_cmd: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let cmd_str = "brew upgrade mynote || cargo install mynote-cli".to_string();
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
        )
        .into_any_element()
}

pub fn render_appearance_popover(
    prefs: &DesktopPrefs,
    actions: AppearancePopoverActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(prefs.locale);

    let on_sys = actions.on_set_theme.clone();
    let on_light = actions.on_set_theme.clone();
    let on_dark = actions.on_set_theme.clone();
    let on_warm = actions.on_set_palette.clone();
    let on_quartz = actions.on_set_palette.clone();
    let on_zh = actions.on_set_locale.clone();
    let on_en = actions.on_set_locale.clone();
    let on_vim = actions.on_toggle_vim.clone();
    let on_dock = actions.on_toggle_hide_dock.clone();
    let _ = (
        &actions.on_set_hotkey,
        &actions.on_toggle_diagnostics,
        &actions.on_open_shortcuts,
        &actions.on_open_plugins,
        &actions.on_open_devices,
    );
    let on_close = actions.on_close.clone();
    let close_bg = actions.on_close.clone();

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(s.prefs_title),
                )
                .child(ui_close_button("pop-close", s.common_close, move |_, window, cx| {
                    if let Some(ref cb) = on_close {
                        cb(window, cx);
                    }
                })),
        )
        // Theme segmented row (inset pill track, right-aligned)
        .child(
            div()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(s.theme_label),
                )
                .child({
                    let seg = |id: &'static str,
                               label: &'static str,
                               active: bool,
                               target: ThemePreference,
                               cb: Option<Rc<dyn Fn(ThemePreference, &mut Window, &mut App)>>| {
                        ui_segmented_item(id, label, active, true, &pal).on_click(
                            move |_, window, cx| {
                                if let Some(ref f) = cb {
                                    f(target, window, cx);
                                }
                            },
                        )
                    };
                    ui_segmented_track(true, &pal)
                        .child(seg(
                            "theme-sys",
                            s.theme_system,
                            prefs.theme == ThemePreference::System,
                            ThemePreference::System,
                            on_sys,
                        ))
                        .child(seg(
                            "theme-light",
                            s.theme_light,
                            prefs.theme == ThemePreference::Light,
                            ThemePreference::Light,
                            on_light,
                        ))
                        .child(seg(
                            "theme-dark",
                            s.theme_dark,
                            prefs.theme == ThemePreference::Dark,
                            ThemePreference::Dark,
                            on_dark,
                        ))
                }),
        )
        // Color tone palette segmented row (Warm Alabaster vs Cool Quartz)
        .child(
            div()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(s.palette_label),
                )
                .child({
                    let p_seg = |id: &'static str,
                                 label: &'static str,
                                 dot_color: gpui_kit::Hsla,
                                 active: bool,
                                 target: ThemePalette,
                                 cb: Option<Rc<dyn Fn(ThemePalette, &mut Window, &mut App)>>| {
                        ui_segmented_item_with_dot(id, dot_color, label, active, true, &pal)
                            .on_click(move |_, window, cx| {
                                if let Some(ref f) = cb {
                                    f(target, window, cx);
                                }
                            })
                    };
                    let warm_dot = gpui_kit::Hsla::from(gpui_kit::rgb(0x8F5100));
                    let quartz_dot = gpui_kit::Hsla::from(gpui_kit::rgb(0x2563EB));
                    ui_segmented_track(true, &pal)
                        .child(p_seg(
                            "palette-warm",
                            s.palette_warm,
                            warm_dot,
                            prefs.palette == ThemePalette::EditorialWarm,
                            ThemePalette::EditorialWarm,
                            on_warm,
                        ))
                        .child(p_seg(
                            "palette-quartz",
                            s.palette_quartz,
                            quartz_dot,
                            prefs.palette == ThemePalette::QuartzCool,
                            ThemePalette::QuartzCool,
                            on_quartz,
                        ))
                }),
        )
        // Language row (matching inset pill track)
        .child(
            div()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(div().text_xs().text_color(pal.text_secondary).child(s.lang_label))
                .child({
                    let seg = |id: &'static str,
                               label: &'static str,
                               active: bool,
                               target: Locale,
                               cb: Option<Rc<dyn Fn(Locale, &mut Window, &mut App)>>| {
                        ui_segmented_item(id, label, active, true, &pal).on_click(
                            move |_, window, cx| {
                                if let Some(ref f) = cb {
                                    f(target, window, cx);
                                }
                            },
                        )
                    };
                    ui_segmented_track(true, &pal)
                        .child(seg(
                            "locale-zh",
                            "中文",
                            prefs.locale == Locale::ZhCn,
                            Locale::ZhCn,
                            on_zh,
                        ))
                        .child(seg(
                            "locale-en",
                            "English",
                            prefs.locale == Locale::En,
                            Locale::En,
                            on_en,
                        ))
                }),
        )
        // Vim mode
        .child(
            div()
                .min_h(px(26.0))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(s.topbar_vim),
                )
                .child(
                    Switch::new("prefs-vim-switch")
                        .checked(prefs.vim_enabled)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_vim {
                                cb(window, cx);
                            }
                        }),
                ),
        )
        // Subtle divider before Quick Capture & Global Hotkeys group
        .child(div().w_full().h(px(1.0)).bg(pal.border_subtle))
        // Default Quick-Capture / Excerpt Notebook (compact inline row)
        .child({
            let on_save_buf = actions.on_save_default_buffer.clone();
            div()
                .min_h(px(28.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(s.prefs_default_buffer_label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .debug_selector(|| "prefs-default-buffer-input".to_string())
                                .w(px(124.0))
                                .when_some(actions.default_buffer_input.clone(), |el, inp| {
                                    el.child(Input::new(&inp).small().cleanable(false))
                                })
                                .when(actions.default_buffer_input.is_none(), |el| {
                                    el.child(
                                        div()
                                            .text_xs()
                                            .text_color(pal.text)
                                            .child(prefs.effective_default_buffer()),
                                    )
                                }),
                        )
                        .child(
                            UiButton::new("prefs-save-default-buf")
                                .debug_selector(|| "prefs-default-buffer-save".to_string())
                                .secondary()
                                .compact()
                                .label(s.common_save)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_save_buf {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                )
        })
        // Global hotkeys: interactive click-to-record on macOS/Windows; copyable CLI commands on Linux/Wayland.
        .when(cfg!(any(target_os = "macos", target_os = "windows")), |el| {
            let render_hotkey_row = |slot: GlobalHotkeySlot,
                                     label: &'static str,
                                     rec_id: &'static str,
                                     clear_id: &'static str,
                                     reset_id: &'static str| {
                let binding = prefs.effective_hotkey(slot);
                let default_binding = GlobalHotkeyBinding::default_for_slot(slot);
                let is_recording = actions.recording_hotkey_slot == Some(slot);
                let on_toggle = actions.on_toggle_record_hotkey.clone();
                let on_clear = actions.on_set_global_hotkey.clone();
                let on_reset = actions.on_set_global_hotkey.clone();
                let rec_label = if is_recording {
                    s.prefs_hotkey_recording.to_string()
                } else {
                    binding.display_label(DesktopOs::current(), prefs.locale)
                };

                div()
                    .min_h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(binding != default_binding, |row| {
                                row.child(
                                    UiButton::new(reset_id)
                                        .ghost()
                                        .compact()
                                        .label(s.prefs_hotkey_reset)
                                        .on_click(move |_, window, cx| {
                                            if let Some(ref cb) = on_reset {
                                                cb(slot, default_binding, window, cx);
                                            }
                                        }),
                                )
                            })
                            .child(
                                UiButton::new(rec_id)
                                    .debug_selector(move || format!("prefs-{rec_id}"))
                                    .tone(if is_recording {
                                        ActionTone::Primary
                                    } else {
                                        ActionTone::Secondary
                                    })
                                    .compact()
                                    .label(rec_label)
                                    .tooltip(s.prefs_hotkey_click_hint)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = on_toggle {
                                            cb(slot, window, cx);
                                        }
                                    }),
                            )
                            .when(!binding.is_disabled(), |row| {
                                row.child(
                                    div().mr(px(-5.0)).child(
                                        UiButton::new(clear_id)
                                            .ghost()
                                            .compact()
                                            .icon(IconName::X)
                                            .tooltip(s.prefs_hotkey_disable)
                                            .on_click(move |_, window, cx| {
                                                if let Some(ref cb) = on_clear {
                                                    cb(slot, GlobalHotkeyBinding::Disabled, window, cx);
                                                }
                                            }),
                                    ),
                                )
                            }),
                    )
            };

            el.child(render_hotkey_row(
                GlobalHotkeySlot::ToggleWindow,
                s.prefs_global_hotkey,
                "hk-rec-window",
                "hk-clear-window",
                "hk-reset-window",
            ))
            .child(render_hotkey_row(
                GlobalHotkeySlot::QuickCapture,
                s.prefs_quick_capture_hotkey,
                "hk-rec-qc",
                "hk-clear-qc",
                "hk-reset-qc",
            ))
            .child(render_hotkey_row(
                GlobalHotkeySlot::QuickExcerpt,
                s.prefs_quick_excerpt_hotkey,
                "hk-rec-qe",
                "hk-clear-qe",
                "hk-reset-qe",
            ))
        })
        .when(cfg!(not(any(target_os = "macos", target_os = "windows"))), |el| {
            let on_copy_win = actions.on_copy_cli_command.clone();
            let on_copy_qc = actions.on_copy_cli_command.clone();
            let on_copy_qe = actions.on_copy_cli_command.clone();
            el.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(s.prefs_global_hotkey),
                    )
                    .child(
                        UiButton::new("hk-copy-activate-cmd")
                            .debug_selector(|| "prefs-hk-copy-window".to_string())
                            .secondary()
                            .compact()
                            .icon(IconName::Copy)
                            .label("--activate")
                            .tooltip(s.prefs_hotkey_linux_copy_hint)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_copy_win {
                                    cb("mynote-desktop --activate".to_string(), window, cx);
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(s.prefs_quick_capture_hotkey),
                    )
                    .child(
                        UiButton::new("hk-copy-qc-cmd")
                            .debug_selector(|| "prefs-hk-copy-qc".to_string())
                            .secondary()
                            .compact()
                            .icon(IconName::Copy)
                            .label("--quick-capture")
                            .tooltip(s.prefs_hotkey_linux_copy_hint)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_copy_qc {
                                    cb("mynote-desktop --quick-capture".to_string(), window, cx);
                                }
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(s.prefs_quick_excerpt_hotkey),
                    )
                    .child(
                        UiButton::new("hk-copy-qe-cmd")
                            .debug_selector(|| "prefs-hk-copy-qe".to_string())
                            .secondary()
                            .compact()
                            .icon(IconName::Copy)
                            .label("--quick-excerpt")
                            .tooltip(s.prefs_hotkey_linux_copy_hint)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = on_copy_qe {
                                    cb("mynote-desktop --quick-excerpt".to_string(), window, cx);
                                }
                            }),
                    ),
            )
        })
        // macOS-only Dock visibility
        .when(cfg!(target_os = "macos"), |el| {
            el.child(div().w_full().h(px(1.0)).bg(pal.border_subtle))
                .child(
                    div()
                        .min_h(px(26.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.text_secondary)
                                .child(s.prefs_hide_dock),
                        )
                        .child(
                            Switch::new("prefs-dock-switch")
                                .checked(prefs.hide_dock_icon)
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = on_dock {
                                        cb(window, cx);
                                    }
                                }),
                        ),
                )
        });

    // Top-right anchored popover directly beneath the toolbar button (no heavy backdrop wash)
    div()
        .id("modal-appearance-popover")
        .absolute()
        .inset_0()
        .flex()
        .items_start()
        .justify_end()
        .pt(px(46.0))
        .pr_3()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if let Some(ref cb) = close_bg {
                cb(window, cx);
            }
        })
        .child(
            ui_popover_surface("appearance-popover-surface", 14.0, &pal)
                .debug_selector(|| "appearance-popover".to_string())
                .w(px(368.0))
                .child(body),
        )
        .into_any_element()
}

pub fn render_buffer_name_modal(
    is_rename: bool,
    input: &Entity<InputState>,
    locale: Locale,
    on_submit: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let close_top = on_close.clone();
    let close_cancel = on_close.clone();
    let title = if is_rename {
        s.sidebar_rename
    } else {
        s.sidebar_create
    };
    let prompt = if is_rename {
        s.sidebar_rename_prompt
    } else {
        s.sidebar_new_placeholder
    };

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(title),
                )
                .child(ui_close_button("buf-name-close", s.common_close, move |_, window, cx| {
                    if let Some(ref cb) = close_top {
                        cb(window, cx);
                    }
                })),
        )
        .child(div().text_xs().text_color(pal.text_secondary).child(prompt))
        .child(Input::new(input).cleanable(true))
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    UiButton::new("buf-name-cancel")
                        .secondary()
                        .medium()
                        .label(s.common_cancel)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = close_cancel {
                                cb(window, cx);
                            }
                        }),
                )
                .child(
                    UiButton::new("buf-name-submit")
                        .primary()
                        .medium()
                        .label(s.common_save)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_submit {
                                cb(window, cx);
                            }
                        }),
                ),
        );

    render_modal_backdrop(
        "modal-buffer-name",
        400.0,
        on_close,
        body.into_any_element(),
        cx,
    )
}

pub fn render_confirm_delete_buffer_modal(
    name: &str,
    block_count: usize,
    locale: Locale,
    on_confirm: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let title = format_placeholders(s.sidebar_delete_dialog_title, &[("name", name)]);
    let count_str = block_count.to_string();
    let desc = if block_count > 0 {
        format_placeholders(
            s.sidebar_delete_dialog_body_with_blocks,
            &[("name", name), ("count", &count_str)],
        )
    } else {
        format_placeholders(s.sidebar_delete_dialog_body_empty, &[("name", name)])
    };
    let close_top = on_close.clone();
    let close_cancel = on_close.clone();

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .p_5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_base()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .text_color(pal.red)
                                .child(IconName::TriangleAlert),
                        )
                        .child(title),
                )
                .child(ui_close_button("del-buf-close", s.common_close, move |_, window, cx| {
                    if let Some(ref cb) = close_top {
                        cb(window, cx);
                    }
                })),
        )
        .child(div().text_sm().text_color(pal.text_secondary).child(desc))
        .child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    UiButton::new("del-buf-cancel")
                        .secondary()
                        .medium()
                        .label(s.common_cancel)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = close_cancel {
                                cb(window, cx);
                            }
                        }),
                )
                .child(
                    UiButton::new("del-buf-confirm")
                        .danger_solid()
                        .medium()
                        .label(s.sidebar_delete_dialog_confirm)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_confirm {
                                cb(window, cx);
                            }
                        }),
                ),
        );

    render_modal_backdrop(
        "modal-confirm-delete-buffer",
        440.0,
        on_close,
        body.into_any_element(),
        cx,
    )
}

pub fn render_language_picker_modal(
    current_lang: &str,
    locale: Locale,
    on_select: Option<Rc<dyn Fn(&'static str, &mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let close_top = on_close.clone();

    let body = div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(IconName::Code)
                        .child(s.block_lang_label),
                )
                .child(ui_close_button("lang-pick-close", s.common_close, move |_, window, cx| {
                    if let Some(ref cb) = close_top {
                        cb(window, cx);
                    }
                })),
        )
        .child(
            div().grid().grid_cols(3).gap_2().children(
                SUPPORTED_LANGUAGES.iter().enumerate().map(|(ix, (id, label))| {
                    let active = current_lang.eq_ignore_ascii_case(id);
                    let on_sel = on_select.clone();
                    let lang_id = *id;
                    UiButton::new(("lang-opt", ix))
                        .tone(if active {
                            ActionTone::SoftAccent
                        } else {
                            ActionTone::Secondary
                        })
                        .medium()
                        .w_full()
                        .label(*label)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_sel {
                                cb(lang_id, window, cx);
                            }
                        })
                }),
            ),
        );

    render_modal_backdrop(
        "modal-language-picker",
        420.0,
        on_close,
        body.into_any_element(),
        cx,
    )
}


pub fn render_quick_capture_modal(
    state: &QuickCaptureState,
    locale: Locale,
    actions: QuickCaptureActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let parsed = crate::reader_capture::parse_quick_capture_input(&state.query);
    let force_capture = parsed.as_ref().is_some_and(|p| p.force_capture);
    let hits = if force_capture {
        Vec::new()
    } else {
        state.merged_hits()
    };
    let has_capture_row = parsed.is_some();
    let target_chip = format_placeholders(
        s.quick_capture_target_chip,
        &[("buffer", actions.default_buffer.as_str())],
    );

    let mut body = div().flex().flex_col().w_full();
    body = body.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2p5()
            .border_b_1()
            .border_color(pal.border_subtle)
            .child(
                div()
                    .text_sm()
                    .text_color(pal.accent)
                    .child(IconName::Plus),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(actions.input.clone(), |el, input| {
                        el.child(Input::new(&input).appearance(false).cleanable(true))
                    })
                    .when(actions.input.is_none(), |el| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.quick_capture_placeholder),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(pal.bg_inset)
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .child(target_chip),
            )
            .child(ui_keycap("Esc", &pal)),
    );

    let mut list = div()
        .id("quick-capture-results-scroll")
        .flex()
        .flex_col()
        .max_h(px(340.0))
        .overflow_y_scrollbar()
        .p_2()
        .gap(px(2.0));

    if hits.is_empty() && !has_capture_row {
        list = list.child(
            div()
                .px_3()
                .py_5()
                .text_xs()
                .text_color(pal.text_muted)
                .child(s.quick_capture_empty_hint),
        );
    } else {
        for (pos, hit) in hits.iter().enumerate() {
            let selected = pos == state.selected_index;
            let on_sel = actions.on_select_hit.clone();
            let bid = hit.block_id.clone();
            let buf_id = hit.buffer_id.clone();
            list = list.child(
                div()
                    .id(("qc-hit-row", pos))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if selected {
                        pal.bg_active
                    } else {
                        transparent_black()
                    })
                    .hover(move |h| h.bg(if selected { pal.bg_active } else { pal.bg_hover }))
                    .active(|a| a.bg(pal.bg_active))
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_sel {
                            cb(buf_id.clone(), bid.clone(), window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .text_color(pal.text)
                            .child(hit.preview.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.5))
                                    .rounded(px(5.0))
                                    .bg(pal.bg_inset)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent)
                                    .child(hit.buffer_name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .child(hit.lang.clone()),
                            ),
                    ),
            );
        }

        if let Some(payload) = parsed {
            let create_selected = state.selected_index >= hits.len();
            let on_cap = actions.on_capture_new.clone();
            let create_label = format_placeholders(
                s.quick_capture_create_row,
                &[
                    ("lang", payload.lang.as_str()),
                    ("buffer", actions.default_buffer.as_str()),
                ],
            );
            list = list.child(
                div()
                    .id("qc-create-row")
                    .mt_1()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if create_selected {
                        pal.accent_soft
                    } else {
                        pal.bg_elev
                    })
                    .border_1()
                    .border_color(if create_selected {
                        pal.border_focus
                    } else {
                        pal.border_subtle
                    })
                    .hover(move |h| {
                        h.bg(if create_selected {
                            pal.accent_soft_hover
                        } else {
                            pal.bg_hover
                        })
                    })
                    .active(|a| a.bg(pal.accent_soft_active))
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_cap {
                            cb(window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.accent)
                            .child(IconName::Plus)
                            .child(create_label),
                    )
                    .child(ui_keycap(format_shortcut("Mod+Enter"), &pal)),
            );
        }
    }

    body = body.child(list).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .rounded_b(px(R_MODAL))
            .border_t_1()
            .border_color(pal.border_subtle)
            .bg(pal.bg_elev)
            .text_xs()
            .text_color(pal.text_muted)
            .child(s.quick_capture_footer),
    );

    render_modal_backdrop(
        "modal-quick-capture",
        620.0,
        actions.on_close,
        body.into_any_element(),
        cx,
    )
}

/// Render a borderless, transparent-backed standalone floating Quick Capture bar (Spotlight-style).
/// When the input is empty, only the compact input header renders; results expand smoothly downward.
pub fn render_quick_capture_floating_card(
    state: &QuickCaptureState,
    locale: Locale,
    actions: QuickCaptureActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let parsed = crate::reader_capture::parse_quick_capture_input(&state.query);
    let force_capture = parsed.as_ref().is_some_and(|p| p.force_capture);
    let hits = if force_capture {
        Vec::new()
    } else {
        state.merged_hits()
    };
    let show_dropdown = !state.query.trim().is_empty();
    let target_chip = format_placeholders(
        s.quick_capture_target_chip,
        &[("buffer", actions.default_buffer.as_str())],
    );
    let close_bg = actions.on_close.clone();

    let mut card_body = div().flex().flex_col().w_full();
    card_body = card_body.child(
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_2p5()
            .px_4()
            .py(px(12.0))
            .when(show_dropdown, |el| {
                el.border_b_1().border_color(pal.border_subtle)
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_base()
                    .text_color(pal.accent)
                    .child(if force_capture {
                        IconName::Plus
                    } else {
                        IconName::Search
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(actions.input.clone(), |el, input| {
                        el.child(Input::new(&input).appearance(false).cleanable(true))
                    })
                    .when(actions.input.is_none(), |el| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.quick_capture_placeholder),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_2()
                    .py(px(2.0))
                    .rounded(px(5.0))
                    .bg(pal.bg_inset)
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .child(target_chip),
            )
            .child(ui_keycap("Esc", &pal)),
    );

    if show_dropdown {
        let mut list = div()
            .id("qc-floating-results-scroll")
            .flex()
            .flex_col()
            .max_h(px(268.0))
            .overflow_y_scrollbar()
            .p_2()
            .gap(px(2.0));

        for (pos, hit) in hits.iter().enumerate() {
            let selected = pos == state.selected_index;
            let on_sel = actions.on_select_hit.clone();
            let bid = hit.block_id.clone();
            let buf_id = hit.buffer_id.clone();
            list = list.child(
                div()
                    .id(("qc-flt-hit-row", pos))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if selected {
                        pal.bg_active
                    } else {
                        transparent_black()
                    })
                    .hover(move |h| h.bg(if selected { pal.bg_active } else { pal.bg_hover }))
                    .active(|a| a.bg(pal.bg_active))
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_sel {
                            cb(buf_id.clone(), bid.clone(), window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_sm()
                            .text_color(pal.text)
                            .child(hit.preview.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.5))
                                    .rounded(px(5.0))
                                    .bg(pal.bg_inset)
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent)
                                    .child(hit.buffer_name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .child(hit.lang.clone()),
                            ),
                    ),
            );
        }

        if let Some(payload) = parsed {
            let create_selected = state.selected_index >= hits.len();
            let on_cap = actions.on_capture_new.clone();
            let create_label = format_placeholders(
                s.quick_capture_create_row,
                &[
                    ("lang", payload.lang.as_str()),
                    ("buffer", actions.default_buffer.as_str()),
                ],
            );
            list = list.child(
                div()
                    .id("qc-flt-create-row")
                    .when(!hits.is_empty(), |el| el.mt_1())
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if create_selected {
                        pal.accent_soft
                    } else {
                        pal.bg_elev
                    })
                    .border_1()
                    .border_color(if create_selected {
                        pal.border_focus
                    } else {
                        pal.border_subtle
                    })
                    .hover(move |h| {
                        h.bg(if create_selected {
                            pal.accent_soft_hover
                        } else {
                            pal.bg_hover
                        })
                    })
                    .active(|a| a.bg(pal.accent_soft_active))
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_cap {
                            cb(window, cx);
                        }
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.accent)
                            .child(IconName::Plus)
                            .child(create_label),
                    )
                    .child(ui_keycap(format_shortcut("Mod+Enter"), &pal)),
            );
        }

        card_body = card_body.child(list).child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .px_4()
                .py_1p5()
                .rounded_b(px(R_MODAL))
                .border_t_1()
                .border_color(pal.border_subtle)
                .bg(pal.bg_elev)
                .text_xs()
                .text_color(pal.text_muted)
                .child(s.quick_capture_footer),
        );
    }

    div()
        .id("qc-floating-root")
        .size_full()
        .p(px(14.0))
        .flex()
        .flex_col()
        .items_center()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if let Some(ref cb) = close_bg {
                cb(window, cx);
            }
        })
        .child(
            ui_modal_surface(9999.0, &pal)
                .debug_selector(|| "qc-floating-card".to_string())
                .child(card_body),
        )
        .into_any_element()
}

/// Compact non-activating floating HUD pill used to confirm background global quick-excerpt results.
pub fn render_floating_hud_pill(
    tone: crate::platform_shell::HudTone,
    message: &str,
    cx: &App,
) -> AnyElement {
    use crate::platform_shell::HudTone;
    let pal = EditorialPalette::from_cx(cx);
    let (dot_color, border_color) = match tone {
        HudTone::Success => (pal.green, pal.green),
        HudTone::Warning => (pal.amber, pal.amber),
        HudTone::Error => (pal.red, pal.red),
    };
    div()
        .size_full()
        .pt(px(8.0))
        .px_3()
        .flex()
        .items_start()
        .justify_center()
        .child(
            div()
                .debug_selector(|| "qe-hud-pill".to_string())
                .relative()
                .max_w(px(440.0))
                .px_3p5()
                .py(px(9.0))
                .rounded(px(999.0))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(pal.glass_surface_top, 0.0),
                    linear_color_stop(pal.glass_surface, 1.0),
                ))
                .border_1()
                .border_color(border_color.alpha(0.45))
                .shadow(shadow_popover(&pal))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(9.0))
                .child(
                    div()
                        .debug_selector(move || {
                            match tone {
                                HudTone::Success => "qe-hud-dot-success",
                                HudTone::Warning => "qe-hud-dot-warning",
                                HudTone::Error => "qe-hud-dot-error",
                            }
                            .to_string()
                        })
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded(px(999.0))
                        .flex_shrink_0()
                        .bg(dot_color)
                        .shadow(shadow_status_dot(dot_color.alpha(0.28))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text)
                        .child(message.to_string()),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::Root;
    use gpui_kit::{Modifiers, point, size};

    struct PaletteHoverHarness {
        state: CommandPaletteState,
    }

    impl Render for PaletteHoverHarness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(render_command_palette_modal(
                &self.state,
                Locale::ZhCn,
                CommandPaletteActions::default(),
                cx,
            ))
        }
    }

    struct SingleLineTooltipHarness;

    impl Render for SingleLineTooltipHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(
                div()
                    .id("short-tip-trigger")
                    .debug_selector(|| "short-tip-trigger".to_string())
                    .w(px(120.0))
                    .h(px(32.0))
                    .tooltip_show_delay(COMMAND_TOOLTIP_SHOW_DELAY)
                    .tooltip(|window, cx| {
                        build_command_description_tooltip("".into(), "短".into(), None, window, cx)
                    }),
            )
        }
    }

    #[gpui_kit::test]
    async fn command_tooltip_wraps_long_cjk_description_and_command_palette_attaches_only_to_described_rows(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            crate::theme::apply_editorial_theme(ThemePreference::Light, None, cx);
        });

        // Measure a 1-line compact tooltip first to establish baseline height.
        let (_, short_vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|_| SingleLineTooltipHarness);
            Root::new(v, window, cx)
        });
        short_vcx.simulate_resize(size(px(800.0), px(600.0)));
        short_vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let short_pt = short_vcx
            .debug_bounds("short-tip-trigger")
            .expect("short trigger bounds")
            .center();
        short_vcx.simulate_mouse_move(short_pt, None, Modifiers::default());
        short_vcx
            .executor()
            .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(30));
        short_vcx.run_until_parked();
        short_vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let short_bounds = short_vcx
            .debug_bounds("cmd-desc-tooltip")
            .expect("short tooltip bounds");

        // Now render CommandPalette with a long CJK plugin entry + a builtin entry without subtitle.
        let entries = vec![
            CommandPaletteEntry {
                id: "plugin-query-runner-command-run-http".into(),
                group: "插件".into(),
                title: "发送 HTTP 请求并在下方插入响应".into(),
                subtitle: Some(
                    "执行块内 HTTP 请求（默认防 SSRF 拦截内网）并在当前块下方插入响应结果块。"
                        .into(),
                ),
                plugin_tag: Some("查询执行器 · 命令".into()),
                search_keywords: String::new(),
                shortcut: None,
                badge: None,
                disabled_reason: None,
                action: CommandPaletteAction::InvokePlugin {
                    plugin_id: "query-runner".into(),
                    slot: PluginSlot::Command,
                    action_id: "run-http".into(),
                    requires_vault: false,
                },
            },
            CommandPaletteEntry {
                id: "plugin-calc-command-eval-replace".into(),
                group: "插件".into(),
                title: "求值并写回表达式结果".into(),
                subtitle: Some(
                    "计算当前块中的变量与表达式，并在行尾写回/更新求值结果。".into(),
                ),
                plugin_tag: Some("计算器 · 改写".into()),
                search_keywords: String::new(),
                shortcut: None,
                badge: None,
                disabled_reason: Some("Vault 已锁定".into()),
                action: CommandPaletteAction::InvokePlugin {
                    plugin_id: "calc".into(),
                    slot: PluginSlot::Command,
                    action_id: "eval-replace".into(),
                    requires_vault: true,
                },
            },
            CommandPaletteEntry {
                id: "cmd-new-block".into(),
                group: "内置".into(),
                title: "新建块".into(),
                subtitle: None,
                plugin_tag: None,
                search_keywords: String::new(),
                shortcut: Some("⌘↵".into()),
                badge: None,
                disabled_reason: None,
                action: CommandPaletteAction::NewBlock,
            },
        ];

        let (_, vcx) = cx.add_window_view(|window, cx| {
            let v = cx.new(|_| PaletteHoverHarness {
                state: CommandPaletteState {
                    query: String::new(),
                    selected_index: 0,
                    entries,
                },
            });
            Root::new(v, window, cx)
        });
        vcx.simulate_resize(size(px(900.0), px(680.0)));
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let plugin_pt = vcx
            .debug_bounds("cmd-row:plugin-query-runner-command-run-http")
            .expect("plugin command row bounds")
            .center();
        vcx.simulate_mouse_move(plugin_pt, None, Modifiers::default());
        vcx.executor()
            .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(30));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let long_bounds = vcx
            .debug_bounds("cmd-desc-tooltip")
            .expect("plugin command tooltip should appear in command palette");
        assert!(
            long_bounds.size.width <= px(COMMAND_TOOLTIP_MAX_WIDTH),
            "long tooltip width must stay within max width, got {:?}",
            long_bounds.size
        );
        assert!(
            long_bounds.size.height > short_bounds.size.height * 1.8,
            "long CJK tooltip should wrap across multiple lines: long={:?} vs short={:?}",
            long_bounds.size,
            short_bounds.size
        );

        // Move to builtin row without subtitle: tooltip must disappear and stay absent
        vcx.simulate_mouse_move(point(px(4.0), px(4.0)), None, Modifiers::default());
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let builtin_pt = vcx
            .debug_bounds("cmd-row:cmd-new-block")
            .expect("builtin row bounds")
            .center();
        vcx.simulate_mouse_move(builtin_pt, None, Modifiers::default());
        vcx.executor()
            .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(50));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            vcx.debug_bounds("cmd-desc-tooltip").is_none(),
            "builtin row without subtitle must not show a redundant tooltip"
        );

        // Disabled plugin row still reveals its full tooltip (including disabled reason) on hover
        let disabled_pt = vcx
            .debug_bounds("cmd-row:plugin-calc-command-eval-replace")
            .expect("disabled plugin row bounds")
            .center();
        vcx.simulate_mouse_move(disabled_pt, None, Modifiers::default());
        vcx.executor()
            .advance_clock(COMMAND_TOOLTIP_SHOW_DELAY + Duration::from_millis(30));
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            vcx.debug_bounds("cmd-desc-tooltip").is_some(),
            "disabled plugin row with subtitle/reason must still show tooltip on hover"
        );
    }
}
