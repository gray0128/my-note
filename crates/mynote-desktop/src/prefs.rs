//! Desktop UI & shell preferences stored in the OS user-config directory.
//!
//! Strictly NEVER writes inside `MYNOTE_DATA_DIR` (`mynote.db` directory) so fresh
//! device onboarding (`UnclaimedFresh`) and empty-directory checks remain undisturbed.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::platform_shell::HotkeyPreset;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopPrefs {
    pub theme: ThemePreference,
    pub locale: Locale,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub clip_sheet_width: f32,
    pub vim_enabled: bool,
    pub hotkey_preset: HotkeyPreset,
    pub hide_dock_icon: bool,
    pub show_diagnostics: bool,
}

impl Default for DesktopPrefs {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            locale: Locale::detect_system(),
            sidebar_collapsed: false,
            sidebar_width: 224.0,
            clip_sheet_width: 420.0,
            vim_enabled: false,
            hotkey_preset: HotkeyPreset::default_for_os(),
            hide_dock_icon: false,
            show_diagnostics: false,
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
            .or_else(|| std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("AppData").join("Roaming")))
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
    pub fn load() -> Self {
        let Some(path) = desktop_prefs_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = desktop_prefs_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            if fs::create_dir_all(parent).is_err() {
                return;
            }
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, json).is_ok() {
                let _ = fs::rename(&tmp, &path);
            }
        }
    }
}
