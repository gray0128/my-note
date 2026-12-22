//! Desktop UI & shell preferences stored in the OS user-config directory.
//!
//! Strictly NEVER writes inside `MYNOTE_DATA_DIR` (`mynote.db` directory) so fresh
//! device onboarding (`UnclaimedFresh`) and empty-directory checks remain undisturbed.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::platform_shell::{GlobalHotkeyBinding, GlobalHotkeySlot, HotkeyPreset};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePalette {
    #[default]
    EditorialWarm,
    QuartzCool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Locale {
    #[serde(alias = "zh-CN", alias = "zh-cn", alias = "zh_CN", alias = "zh")]
    ZhCn,
    #[serde(alias = "en-US", alias = "en-us")]
    En,
}

impl Default for Locale {
    fn default() -> Self {
        Self::detect_system()
    }
}

impl Locale {
    pub fn detect_system() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var) {
                let lower = val.to_ascii_lowercase();
                if lower.starts_with("en") {
                    return Self::En;
                }
                if lower.starts_with("zh") {
                    return Self::ZhCn;
                }
            }
        }
        Self::ZhCn
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::En => "en",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LineNumberMode {
    #[default]
    CodeOnly,
    All,
    Off,
}

impl LineNumberMode {
    pub fn show_for_language(self, lang: &str) -> bool {
        match self {
            Self::CodeOnly => crate::editor_pool::is_code_language(lang),
            Self::All => true,
            Self::Off => false,
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::CodeOnly => Self::All,
            Self::All => Self::Off,
            Self::Off => Self::CodeOnly,
        }
    }

    pub fn tag(self) -> u8 {
        match self {
            Self::CodeOnly => 0,
            Self::All => 1,
            Self::Off => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopPrefs {
    pub theme: ThemePreference,
    #[serde(default)]
    pub palette: ThemePalette,
    pub locale: Locale,
    #[serde(default)]
    pub line_numbers: LineNumberMode,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub clip_sheet_width: f32,
    pub vim_enabled: bool,
    pub hotkey_preset: HotkeyPreset,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_hotkey: Option<GlobalHotkeyBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_capture_hotkey: Option<GlobalHotkeyBinding>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_excerpt_hotkey: Option<GlobalHotkeyBinding>,
    pub hide_dock_icon: bool,
    pub show_diagnostics: bool,
    pub default_buffer: String,
}

impl Default for DesktopPrefs {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            palette: ThemePalette::EditorialWarm,
            locale: Locale::detect_system(),
            line_numbers: LineNumberMode::CodeOnly,
            sidebar_collapsed: false,
            sidebar_width: 224.0,
            clip_sheet_width: 420.0,
            vim_enabled: false,
            hotkey_preset: HotkeyPreset::default_for_os(),
            window_hotkey: None,
            quick_capture_hotkey: None,
            quick_excerpt_hotkey: None,
            hide_dock_icon: false,
            show_diagnostics: false,
            default_buffer: "inbox".to_string(),
        }
    }
}

pub fn desktop_prefs_path() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_DESKTOP_PREFS_PATH") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
                .join("dev.mynote.desktop")
                .join("prefs.json")
        })
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("AppData").join("Roaming"))
            })
            .map(|base| base.join("mynote").join("desktop.json"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|base| base.join("mynote").join("desktop.json"))
    }
}

impl DesktopPrefs {
    pub fn sanitize_default_buffer_name(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.chars().count() > 64
            || trimmed.starts_with('-')
            || trimmed.chars().any(|c| c.is_control())
        {
            "inbox".to_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn effective_default_buffer(&self) -> String {
        Self::sanitize_default_buffer_name(&self.default_buffer)
    }

    pub fn effective_window_hotkey(&self) -> GlobalHotkeyBinding {
        self.window_hotkey
            .unwrap_or_else(|| GlobalHotkeyBinding::from_preset(self.hotkey_preset))
    }

    pub fn effective_quick_capture_hotkey(&self) -> GlobalHotkeyBinding {
        let win_hk = self.effective_window_hotkey();
        match self.quick_capture_hotkey {
            Some(hk) => {
                if !hk.is_disabled() && hk == win_hk {
                    GlobalHotkeyBinding::Disabled
                } else {
                    hk
                }
            }
            None => {
                let default_qc = GlobalHotkeyBinding::default_quick_capture();
                if win_hk == default_qc {
                    GlobalHotkeyBinding::Disabled
                } else {
                    default_qc
                }
            }
        }
    }

    pub fn effective_quick_excerpt_hotkey(&self) -> GlobalHotkeyBinding {
        let win_hk = self.effective_window_hotkey();
        let qc_hk = self.effective_quick_capture_hotkey();
        match self.quick_excerpt_hotkey {
            Some(hk) => {
                if !hk.is_disabled() && (hk == win_hk || hk == qc_hk) {
                    GlobalHotkeyBinding::Disabled
                } else {
                    hk
                }
            }
            None => {
                let default_qe = GlobalHotkeyBinding::default_quick_excerpt();
                if default_qe == win_hk || default_qe == qc_hk {
                    GlobalHotkeyBinding::Disabled
                } else {
                    default_qe
                }
            }
        }
    }

    pub fn effective_hotkey(&self, slot: GlobalHotkeySlot) -> GlobalHotkeyBinding {
        match slot {
            GlobalHotkeySlot::ToggleWindow => self.effective_window_hotkey(),
            GlobalHotkeySlot::QuickCapture => self.effective_quick_capture_hotkey(),
            GlobalHotkeySlot::QuickExcerpt => self.effective_quick_excerpt_hotkey(),
        }
    }

    pub fn set_hotkey(&mut self, slot: GlobalHotkeySlot, binding: GlobalHotkeyBinding) {
        match slot {
            GlobalHotkeySlot::ToggleWindow => {
                self.window_hotkey = Some(binding);
                self.hotkey_preset = binding.matching_preset().unwrap_or(HotkeyPreset::Disabled);
            }
            GlobalHotkeySlot::QuickCapture => {
                self.quick_capture_hotkey = Some(binding);
            }
            GlobalHotkeySlot::QuickExcerpt => {
                self.quick_excerpt_hotkey = Some(binding);
            }
        }
    }

    pub fn load() -> Self {
        #[cfg(test)]
        if std::env::var_os("MYNOTE_DESKTOP_PREFS_PATH").is_none() {
            return Self::default();
        }
        let Some(path) = desktop_prefs_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        #[cfg(test)]
        if std::env::var_os("MYNOTE_DESKTOP_PREFS_PATH").is_none() {
            return;
        }
        let Some(path) = desktop_prefs_path() else {
            return;
        };
        if let Some(parent) = path.parent()
            && fs::create_dir_all(parent).is_err()
        {
            return;
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::rename(&tmp, &path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform_shell::{HotkeyChord, HotkeyKey};

    #[test]
    fn legacy_prefs_json_migrates_window_and_quick_capture_hotkeys() {
        let p1: DesktopPrefs =
            serde_json::from_str(r#"{"hotkey_preset":"opt_space"}"#).expect("parse legacy opt_space");
        assert_eq!(
            p1.effective_window_hotkey(),
            GlobalHotkeyBinding::from_preset(HotkeyPreset::OptSpace)
        );
        assert_eq!(
            p1.effective_quick_capture_hotkey(),
            GlobalHotkeyBinding::default_quick_capture()
        );

        let p2: DesktopPrefs =
            serde_json::from_str(r#"{"hotkey_preset":"ctrl_opt_n"}"#).expect("parse legacy ctrl_opt_n");
        assert_eq!(
            p2.effective_window_hotkey(),
            GlobalHotkeyBinding::from_preset(HotkeyPreset::CtrlOptN)
        );
        // Avoid colliding slot 1 and slot 2 after upgrade.
        assert_eq!(p2.effective_quick_capture_hotkey(), GlobalHotkeyBinding::Disabled);

        let mut p3 = DesktopPrefs::default();
        let custom = GlobalHotkeyBinding::Chord(HotkeyChord {
            ctrl: true,
            alt: true,
            shift: false,
            meta: false,
            key: HotkeyKey::K,
        });
        p3.set_hotkey(GlobalHotkeySlot::ToggleWindow, custom);
        assert_eq!(p3.effective_window_hotkey(), custom);
        assert_eq!(p3.hotkey_preset, HotkeyPreset::Disabled);
        let serialized = serde_json::to_string(&p3).expect("serialize");
        let reloaded: DesktopPrefs = serde_json::from_str(&serialized).expect("re-parse");
        assert_eq!(reloaded.effective_window_hotkey(), custom);
        assert_eq!(
            reloaded.effective_quick_excerpt_hotkey(),
            GlobalHotkeyBinding::default_quick_excerpt()
        );
    }

    #[test]
    fn quick_excerpt_hotkey_defaults_and_collision_fallback() {
        let p = DesktopPrefs::default();
        assert_eq!(
            p.effective_window_hotkey(),
            GlobalHotkeyBinding::default_toggle_window()
        );
        assert_eq!(
            p.effective_quick_capture_hotkey(),
            GlobalHotkeyBinding::default_quick_capture()
        );
        assert_eq!(
            p.effective_quick_excerpt_hotkey(),
            GlobalHotkeyBinding::default_quick_excerpt()
        );

        let mut collide = DesktopPrefs::default();
        collide.set_hotkey(
            GlobalHotkeySlot::QuickExcerpt,
            GlobalHotkeyBinding::default_quick_capture(),
        );
        assert_eq!(
            collide.effective_quick_excerpt_hotkey(),
            GlobalHotkeyBinding::Disabled
        );
    }

    #[test]
    fn palette_defaults_for_legacy_json_and_roundtrips() {
        let legacy: DesktopPrefs = serde_json::from_str(r#"{"theme":"light"}"#).expect("parse legacy prefs");
        assert_eq!(legacy.palette, ThemePalette::EditorialWarm);

        let cool = DesktopPrefs {
            palette: ThemePalette::QuartzCool,
            ..Default::default()
        };
        let json = serde_json::to_string(&cool).expect("serialize prefs");
        assert!(json.contains("\"quartz_cool\""));
        let decoded: DesktopPrefs = serde_json::from_str(&json).expect("re-parse prefs");
        assert_eq!(decoded.palette, ThemePalette::QuartzCool);
    }

    #[test]
    fn line_numbers_default_legacy_migration_and_helpers() {
        let def = DesktopPrefs::default();
        assert_eq!(def.line_numbers, LineNumberMode::CodeOnly);

        let legacy: DesktopPrefs = serde_json::from_str(r#"{"theme":"dark"}"#).expect("parse legacy prefs");
        assert_eq!(legacy.line_numbers, LineNumberMode::CodeOnly);

        assert!(LineNumberMode::CodeOnly.show_for_language("rust"));
        assert!(LineNumberMode::CodeOnly.show_for_language("json"));
        assert!(!LineNumberMode::CodeOnly.show_for_language("markdown"));
        assert!(!LineNumberMode::CodeOnly.show_for_language("text"));

        assert!(LineNumberMode::All.show_for_language("markdown"));
        assert!(LineNumberMode::All.show_for_language("rust"));
        assert!(!LineNumberMode::Off.show_for_language("markdown"));
        assert!(!LineNumberMode::Off.show_for_language("rust"));

        assert_eq!(LineNumberMode::CodeOnly.cycle(), LineNumberMode::All);
        assert_eq!(LineNumberMode::All.cycle(), LineNumberMode::Off);
        assert_eq!(LineNumberMode::Off.cycle(), LineNumberMode::CodeOnly);
    }
}
