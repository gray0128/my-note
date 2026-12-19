//! Cross-platform desktop shell lifecycle, single-instance window activation, hotkey policy
//! (including Wayland fallback), safe existing-daemon autostart, and OS delivery helpers.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::sync_engine::ExitGuard;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopOs {
    MacOs,
    Windows,
    Linux,
}

impl DesktopOs {
    pub fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            Self::Linux
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyPreset {
    CtrlOptSpace,
    OptSpace,
    OptCmdN,
    CtrlOptN,
    Disabled,
}

impl HotkeyPreset {
    pub fn default_for_os() -> Self {
        Self::CtrlOptSpace
    }

    pub fn all_macos() -> [Self; 5] {
        [
            Self::CtrlOptSpace,
            Self::OptSpace,
            Self::OptCmdN,
            Self::CtrlOptN,
            Self::Disabled,
        ]
    }

    pub fn macos_label(self) -> &'static str {
        self.macos_label_for(crate::prefs::Locale::En)
    }

    pub fn macos_label_for(self, locale: crate::prefs::Locale) -> &'static str {
        match self {
            Self::CtrlOptSpace => "⌃⌥Space",
            Self::OptSpace => "⌥Space",
            Self::OptCmdN => "⌥⌘N",
            Self::CtrlOptN => "⌃⌥N",
            Self::Disabled => {
                if locale == crate::prefs::Locale::ZhCn {
                    "已关闭"
                } else {
                    "Off"
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlobalHotkeySlot {
    ToggleWindow,
    QuickCapture,
    QuickExcerpt,
}

impl GlobalHotkeySlot {
    pub const fn all() -> [Self; 3] {
        [Self::ToggleWindow, Self::QuickCapture, Self::QuickExcerpt]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyKey {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    Space,
    Enter,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Minus,
    Equal,
    LeftBracket,
    RightBracket,
    Backslash,
    Semicolon,
    Quote,
    Backquote,
    Comma,
    Period,
    Slash,
}

impl HotkeyKey {
    pub const fn is_function_key(self) -> bool {
        matches!(
            self,
            Self::F1
                | Self::F2
                | Self::F3
                | Self::F4
                | Self::F5
                | Self::F6
                | Self::F7
                | Self::F8
                | Self::F9
                | Self::F10
                | Self::F11
                | Self::F12
                | Self::F13
                | Self::F14
                | Self::F15
                | Self::F16
                | Self::F17
                | Self::F18
                | Self::F19
                | Self::F20
        )
    }

    pub const fn display_name(self, os: DesktopOs) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::E => "E",
            Self::F => "F",
            Self::G => "G",
            Self::H => "H",
            Self::I => "I",
            Self::J => "J",
            Self::K => "K",
            Self::L => "L",
            Self::M => "M",
            Self::N => "N",
            Self::O => "O",
            Self::P => "P",
            Self::Q => "Q",
            Self::R => "R",
            Self::S => "S",
            Self::T => "T",
            Self::U => "U",
            Self::V => "V",
            Self::W => "W",
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
            Self::Digit0 => "0",
            Self::Digit1 => "1",
            Self::Digit2 => "2",
            Self::Digit3 => "3",
            Self::Digit4 => "4",
            Self::Digit5 => "5",
            Self::Digit6 => "6",
            Self::Digit7 => "7",
            Self::Digit8 => "8",
            Self::Digit9 => "9",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::F11 => "F11",
            Self::F12 => "F12",
            Self::F13 => "F13",
            Self::F14 => "F14",
            Self::F15 => "F15",
            Self::F16 => "F16",
            Self::F17 => "F17",
            Self::F18 => "F18",
            Self::F19 => "F19",
            Self::F20 => "F20",
            Self::Space => "Space",
            Self::Enter => match os {
                DesktopOs::MacOs => "↩",
                DesktopOs::Windows | DesktopOs::Linux => "Enter",
            },
            Self::Tab => match os {
                DesktopOs::MacOs => "⇥",
                DesktopOs::Windows | DesktopOs::Linux => "Tab",
            },
            Self::Up => match os {
                DesktopOs::MacOs => "↑",
                DesktopOs::Windows | DesktopOs::Linux => "Up",
            },
            Self::Down => match os {
                DesktopOs::MacOs => "↓",
                DesktopOs::Windows | DesktopOs::Linux => "Down",
            },
            Self::Left => match os {
                DesktopOs::MacOs => "←",
                DesktopOs::Windows | DesktopOs::Linux => "Left",
            },
            Self::Right => match os {
                DesktopOs::MacOs => "→",
                DesktopOs::Windows | DesktopOs::Linux => "Right",
            },
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PgUp",
            Self::PageDown => "PgDn",
            Self::Minus => "-",
            Self::Equal => "=",
            Self::LeftBracket => "[",
            Self::RightBracket => "]",
            Self::Backslash => "\\",
            Self::Semicolon => ";",
            Self::Quote => "'",
            Self::Backquote => "`",
            Self::Comma => ",",
            Self::Period => ".",
            Self::Slash => "/",
        }
    }

    pub const fn carbon_keycode(self) -> u32 {
        match self {
            Self::A => 0x00,
            Self::S => 0x01,
            Self::D => 0x02,
            Self::F => 0x03,
            Self::H => 0x04,
            Self::G => 0x05,
            Self::Z => 0x06,
            Self::X => 0x07,
            Self::C => 0x08,
            Self::V => 0x09,
            Self::B => 0x0B,
            Self::Q => 0x0C,
            Self::W => 0x0D,
            Self::E => 0x0E,
            Self::R => 0x0F,
            Self::Y => 0x10,
            Self::T => 0x11,
            Self::Digit1 => 0x12,
            Self::Digit2 => 0x13,
            Self::Digit3 => 0x14,
            Self::Digit4 => 0x15,
            Self::Digit6 => 0x16,
            Self::Digit5 => 0x17,
            Self::Equal => 0x18,
            Self::Digit9 => 0x19,
            Self::Digit7 => 0x1A,
            Self::Minus => 0x1B,
            Self::Digit8 => 0x1C,
            Self::Digit0 => 0x1D,
            Self::RightBracket => 0x1E,
            Self::O => 0x1F,
            Self::U => 0x20,
            Self::LeftBracket => 0x21,
            Self::I => 0x22,
            Self::P => 0x23,
            Self::Enter => 0x24,
            Self::L => 0x25,
            Self::J => 0x26,
            Self::Quote => 0x27,
            Self::K => 0x28,
            Self::Semicolon => 0x29,
            Self::Backslash => 0x2A,
            Self::Comma => 0x2B,
            Self::Slash => 0x2C,
            Self::N => 0x2D,
            Self::M => 0x2E,
            Self::Period => 0x2F,
            Self::Tab => 0x30,
            Self::Space => 0x31,
            Self::Backquote => 0x32,
            Self::F17 => 0x40,
            Self::F18 => 0x4F,
            Self::F19 => 0x50,
            Self::F20 => 0x5A,
            Self::F5 => 0x60,
            Self::F6 => 0x61,
            Self::F7 => 0x62,
            Self::F3 => 0x63,
            Self::F8 => 0x64,
            Self::F9 => 0x65,
            Self::F11 => 0x67,
            Self::F13 => 0x69,
            Self::F16 => 0x6A,
            Self::F14 => 0x6B,
            Self::F10 => 0x6D,
            Self::F12 => 0x6F,
            Self::F15 => 0x71,
            Self::Home => 0x73,
            Self::PageUp => 0x74,
            Self::F4 => 0x76,
            Self::End => 0x77,
            Self::F2 => 0x78,
            Self::PageDown => 0x79,
            Self::F1 => 0x7A,
            Self::Left => 0x7B,
            Self::Right => 0x7C,
            Self::Down => 0x7D,
            Self::Up => 0x7E,
        }
    }

    pub const fn win32_vk(self) -> u32 {
        match self {
            Self::A => 0x41,
            Self::B => 0x42,
            Self::C => 0x43,
            Self::D => 0x44,
            Self::E => 0x45,
            Self::F => 0x46,
            Self::G => 0x47,
            Self::H => 0x48,
            Self::I => 0x49,
            Self::J => 0x4A,
            Self::K => 0x4B,
            Self::L => 0x4C,
            Self::M => 0x4D,
            Self::N => 0x4E,
            Self::O => 0x4F,
            Self::P => 0x50,
            Self::Q => 0x51,
            Self::R => 0x52,
            Self::S => 0x53,
            Self::T => 0x54,
            Self::U => 0x55,
            Self::V => 0x56,
            Self::W => 0x57,
            Self::X => 0x58,
            Self::Y => 0x59,
            Self::Z => 0x5A,
            Self::Digit0 => 0x30,
            Self::Digit1 => 0x31,
            Self::Digit2 => 0x32,
            Self::Digit3 => 0x33,
            Self::Digit4 => 0x34,
            Self::Digit5 => 0x35,
            Self::Digit6 => 0x36,
            Self::Digit7 => 0x37,
            Self::Digit8 => 0x38,
            Self::Digit9 => 0x39,
            Self::F1 => 0x70,
            Self::F2 => 0x71,
            Self::F3 => 0x72,
            Self::F4 => 0x73,
            Self::F5 => 0x74,
            Self::F6 => 0x75,
            Self::F7 => 0x76,
            Self::F8 => 0x77,
            Self::F9 => 0x78,
            Self::F10 => 0x79,
            Self::F11 => 0x7A,
            Self::F12 => 0x7B,
            Self::F13 => 0x7C,
            Self::F14 => 0x7D,
            Self::F15 => 0x7E,
            Self::F16 => 0x7F,
            Self::F17 => 0x80,
            Self::F18 => 0x81,
            Self::F19 => 0x82,
            Self::F20 => 0x83,
            Self::Space => 0x20,
            Self::Enter => 0x0D,
            Self::Tab => 0x09,
            Self::Left => 0x25,
            Self::Up => 0x26,
            Self::Right => 0x27,
            Self::Down => 0x28,
            Self::Home => 0x24,
            Self::End => 0x23,
            Self::PageUp => 0x21,
            Self::PageDown => 0x22,
            Self::Minus => 0xBD,
            Self::Equal => 0xBB,
            Self::LeftBracket => 0xDB,
            Self::RightBracket => 0xDD,
            Self::Backslash => 0xDC,
            Self::Semicolon => 0xBA,
            Self::Quote => 0xDE,
            Self::Backquote => 0xC0,
            Self::Comma => 0xBC,
            Self::Period => 0xBE,
            Self::Slash => 0xBF,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HotkeyChord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub key: HotkeyKey,
}

impl HotkeyChord {
    pub const fn is_valid_global(self) -> bool {
        self.ctrl || self.alt || self.meta || self.key.is_function_key()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum GlobalHotkeyBinding {
    Disabled,
    Chord(HotkeyChord),
}

impl GlobalHotkeyBinding {
    pub const fn default_toggle_window() -> Self {
        Self::Chord(HotkeyChord {
            ctrl: true,
            alt: true,
            shift: false,
            meta: false,
            key: HotkeyKey::Space,
        })
    }

    pub const fn default_quick_capture() -> Self {
        Self::Chord(HotkeyChord {
            ctrl: true,
            alt: true,
            shift: false,
            meta: false,
            key: HotkeyKey::N,
        })
    }

    pub const fn default_quick_excerpt() -> Self {
        Self::Chord(HotkeyChord {
            ctrl: true,
            alt: true,
            shift: false,
            meta: false,
            key: HotkeyKey::D,
        })
    }

    pub const fn default_for_slot(slot: GlobalHotkeySlot) -> Self {
        match slot {
            GlobalHotkeySlot::ToggleWindow => Self::default_toggle_window(),
            GlobalHotkeySlot::QuickCapture => Self::default_quick_capture(),
            GlobalHotkeySlot::QuickExcerpt => Self::default_quick_excerpt(),
        }
    }

    pub const fn is_disabled(self) -> bool {
        matches!(self, Self::Disabled)
    }

    pub const fn from_preset(preset: HotkeyPreset) -> Self {
        match preset {
            HotkeyPreset::CtrlOptSpace => Self::Chord(HotkeyChord {
                ctrl: true,
                alt: true,
                shift: false,
                meta: false,
                key: HotkeyKey::Space,
            }),
            HotkeyPreset::OptSpace => Self::Chord(HotkeyChord {
                ctrl: false,
                alt: true,
                shift: false,
                meta: false,
                key: HotkeyKey::Space,
            }),
            HotkeyPreset::OptCmdN => Self::Chord(HotkeyChord {
                ctrl: false,
                alt: true,
                shift: false,
                meta: true,
                key: HotkeyKey::N,
            }),
            HotkeyPreset::CtrlOptN => Self::Chord(HotkeyChord {
                ctrl: true,
                alt: true,
                shift: false,
                meta: false,
                key: HotkeyKey::N,
            }),
            HotkeyPreset::Disabled => Self::Disabled,
        }
    }

    pub const fn matching_preset(self) -> Option<HotkeyPreset> {
        match self {
            Self::Disabled => Some(HotkeyPreset::Disabled),
            Self::Chord(HotkeyChord {
                ctrl: true,
                alt: true,
                shift: false,
                meta: false,
                key: HotkeyKey::Space,
            }) => Some(HotkeyPreset::CtrlOptSpace),
            Self::Chord(HotkeyChord {
                ctrl: false,
                alt: true,
                shift: false,
                meta: false,
                key: HotkeyKey::Space,
            }) => Some(HotkeyPreset::OptSpace),
            Self::Chord(HotkeyChord {
                ctrl: false,
                alt: true,
                shift: false,
                meta: true,
                key: HotkeyKey::N,
            }) => Some(HotkeyPreset::OptCmdN),
            Self::Chord(HotkeyChord {
                ctrl: true,
                alt: true,
                shift: false,
                meta: false,
                key: HotkeyKey::N,
            }) => Some(HotkeyPreset::CtrlOptN),
            Self::Chord(_) => None,
        }
    }

    pub fn display_label(self, os: DesktopOs, locale: crate::prefs::Locale) -> String {
        match self {
            Self::Disabled => {
                if locale == crate::prefs::Locale::ZhCn {
                    "已关闭".to_string()
                } else {
                    "Off".to_string()
                }
            }
            Self::Chord(c) => {
                let mut out = String::new();
                match os {
                    DesktopOs::MacOs => {
                        if c.ctrl {
                            out.push('⌃');
                        }
                        if c.alt {
                            out.push('⌥');
                        }
                        if c.shift {
                            out.push('⇧');
                        }
                        if c.meta {
                            out.push('⌘');
                        }
                    }
                    DesktopOs::Windows => {
                        if c.ctrl {
                            out.push_str("Ctrl+");
                        }
                        if c.alt {
                            out.push_str("Alt+");
                        }
                        if c.shift {
                            out.push_str("Shift+");
                        }
                        if c.meta {
                            out.push_str("Win+");
                        }
                    }
                    DesktopOs::Linux => {
                        if c.ctrl {
                            out.push_str("Ctrl+");
                        }
                        if c.alt {
                            out.push_str("Alt+");
                        }
                        if c.shift {
                            out.push_str("Shift+");
                        }
                        if c.meta {
                            out.push_str("Super+");
                        }
                    }
                }
                out.push_str(c.key.display_name(os));
                out
            }
        }
    }

    pub const fn carbon_keycode_and_modifiers(self) -> Option<(u32, u32)> {
        const CMD_KEY: u32 = 1 << 8;
        const SHIFT_KEY: u32 = 1 << 9;
        const OPTION_KEY: u32 = 1 << 11;
        const CONTROL_KEY: u32 = 1 << 12;

        match self {
            Self::Disabled => None,
            Self::Chord(c) => {
                if !c.is_valid_global() {
                    return None;
                }
                let mut mods = 0u32;
                if c.ctrl {
                    mods |= CONTROL_KEY;
                }
                if c.alt {
                    mods |= OPTION_KEY;
                }
                if c.shift {
                    mods |= SHIFT_KEY;
                }
                if c.meta {
                    mods |= CMD_KEY;
                }
                Some((c.key.carbon_keycode(), mods))
            }
        }
    }

    pub const fn win32_modifiers_and_vk(self) -> Option<(u32, u32)> {
        const MOD_ALT: u32 = 0x0001;
        const MOD_CONTROL: u32 = 0x0002;
        const MOD_SHIFT: u32 = 0x0004;
        const MOD_WIN: u32 = 0x0008;
        const MOD_NOREPEAT: u32 = 0x4000;

        match self {
            Self::Disabled => None,
            Self::Chord(c) => {
                if !c.is_valid_global() {
                    return None;
                }
                let mut mods = MOD_NOREPEAT;
                if c.ctrl {
                    mods |= MOD_CONTROL;
                }
                if c.alt {
                    mods |= MOD_ALT;
                }
                if c.shift {
                    mods |= MOD_SHIFT;
                }
                if c.meta {
                    mods |= MOD_WIN;
                }
                Some((mods, c.key.win32_vk()))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKeyOutcome {
    IgnoreModifierOnly,
    Cancel,
    ClearToDisabled,
    RejectedNeedsModifier,
    UnsupportedKey,
    Recorded(GlobalHotkeyBinding),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalHotkeyError {
    DuplicateInApp(GlobalHotkeySlot),
    InvalidChord,
    OsConflictOrRejected { os_code: i32 },
}

fn parse_hotkey_key(raw_lower: &str) -> Option<(HotkeyKey, bool)> {
    match raw_lower {
        "a" => Some((HotkeyKey::A, false)),
        "b" => Some((HotkeyKey::B, false)),
        "c" => Some((HotkeyKey::C, false)),
        "d" => Some((HotkeyKey::D, false)),
        "e" => Some((HotkeyKey::E, false)),
        "f" => Some((HotkeyKey::F, false)),
        "g" => Some((HotkeyKey::G, false)),
        "h" => Some((HotkeyKey::H, false)),
        "i" => Some((HotkeyKey::I, false)),
        "j" => Some((HotkeyKey::J, false)),
        "k" => Some((HotkeyKey::K, false)),
        "l" => Some((HotkeyKey::L, false)),
        "m" => Some((HotkeyKey::M, false)),
        "n" => Some((HotkeyKey::N, false)),
        "o" => Some((HotkeyKey::O, false)),
        "p" => Some((HotkeyKey::P, false)),
        "q" => Some((HotkeyKey::Q, false)),
        "r" => Some((HotkeyKey::R, false)),
        "s" => Some((HotkeyKey::S, false)),
        "t" => Some((HotkeyKey::T, false)),
        "u" => Some((HotkeyKey::U, false)),
        "v" => Some((HotkeyKey::V, false)),
        "w" => Some((HotkeyKey::W, false)),
        "x" => Some((HotkeyKey::X, false)),
        "y" => Some((HotkeyKey::Y, false)),
        "z" => Some((HotkeyKey::Z, false)),
        "0" => Some((HotkeyKey::Digit0, false)),
        "1" => Some((HotkeyKey::Digit1, false)),
        "2" => Some((HotkeyKey::Digit2, false)),
        "3" => Some((HotkeyKey::Digit3, false)),
        "4" => Some((HotkeyKey::Digit4, false)),
        "5" => Some((HotkeyKey::Digit5, false)),
        "6" => Some((HotkeyKey::Digit6, false)),
        "7" => Some((HotkeyKey::Digit7, false)),
        "8" => Some((HotkeyKey::Digit8, false)),
        "9" => Some((HotkeyKey::Digit9, false)),
        ")" => Some((HotkeyKey::Digit0, true)),
        "!" => Some((HotkeyKey::Digit1, true)),
        "@" => Some((HotkeyKey::Digit2, true)),
        "#" => Some((HotkeyKey::Digit3, true)),
        "$" => Some((HotkeyKey::Digit4, true)),
        "%" => Some((HotkeyKey::Digit5, true)),
        "^" => Some((HotkeyKey::Digit6, true)),
        "&" => Some((HotkeyKey::Digit7, true)),
        "*" => Some((HotkeyKey::Digit8, true)),
        "(" => Some((HotkeyKey::Digit9, true)),
        "f1" => Some((HotkeyKey::F1, false)),
        "f2" => Some((HotkeyKey::F2, false)),
        "f3" => Some((HotkeyKey::F3, false)),
        "f4" => Some((HotkeyKey::F4, false)),
        "f5" => Some((HotkeyKey::F5, false)),
        "f6" => Some((HotkeyKey::F6, false)),
        "f7" => Some((HotkeyKey::F7, false)),
        "f8" => Some((HotkeyKey::F8, false)),
        "f9" => Some((HotkeyKey::F9, false)),
        "f10" => Some((HotkeyKey::F10, false)),
        "f11" => Some((HotkeyKey::F11, false)),
        "f12" => Some((HotkeyKey::F12, false)),
        "f13" => Some((HotkeyKey::F13, false)),
        "f14" => Some((HotkeyKey::F14, false)),
        "f15" => Some((HotkeyKey::F15, false)),
        "f16" => Some((HotkeyKey::F16, false)),
        "f17" => Some((HotkeyKey::F17, false)),
        "f18" => Some((HotkeyKey::F18, false)),
        "f19" => Some((HotkeyKey::F19, false)),
        "f20" => Some((HotkeyKey::F20, false)),
        "space" => Some((HotkeyKey::Space, false)),
        "enter" | "return" => Some((HotkeyKey::Enter, false)),
        "tab" => Some((HotkeyKey::Tab, false)),
        "up" => Some((HotkeyKey::Up, false)),
        "down" => Some((HotkeyKey::Down, false)),
        "left" => Some((HotkeyKey::Left, false)),
        "right" => Some((HotkeyKey::Right, false)),
        "home" => Some((HotkeyKey::Home, false)),
        "end" => Some((HotkeyKey::End, false)),
        "pageup" => Some((HotkeyKey::PageUp, false)),
        "pagedown" => Some((HotkeyKey::PageDown, false)),
        "-" => Some((HotkeyKey::Minus, false)),
        "_" => Some((HotkeyKey::Minus, true)),
        "=" => Some((HotkeyKey::Equal, false)),
        "+" => Some((HotkeyKey::Equal, true)),
        "[" => Some((HotkeyKey::LeftBracket, false)),
        "{" => Some((HotkeyKey::LeftBracket, true)),
        "]" => Some((HotkeyKey::RightBracket, false)),
        "}" => Some((HotkeyKey::RightBracket, true)),
        "\\" => Some((HotkeyKey::Backslash, false)),
        "|" => Some((HotkeyKey::Backslash, true)),
        ";" => Some((HotkeyKey::Semicolon, false)),
        ":" => Some((HotkeyKey::Semicolon, true)),
        "'" => Some((HotkeyKey::Quote, false)),
        "\"" => Some((HotkeyKey::Quote, true)),
        "`" => Some((HotkeyKey::Backquote, false)),
        "~" => Some((HotkeyKey::Backquote, true)),
        "," => Some((HotkeyKey::Comma, false)),
        "<" => Some((HotkeyKey::Comma, true)),
        "." => Some((HotkeyKey::Period, false)),
        ">" => Some((HotkeyKey::Period, true)),
        "/" => Some((HotkeyKey::Slash, false)),
        "?" => Some((HotkeyKey::Slash, true)),
        _ => None,
    }
}

/// Convert a GPUI `Keystroke` received during shortcut recording into a validated binding outcome.
pub fn record_hotkey_from_keystroke(ks: &gpui_kit::Keystroke) -> RecordKeyOutcome {
    let key_lower = ks.key.to_ascii_lowercase();
    if matches!(
        key_lower.as_str(),
        "shift"
            | "control"
            | "ctrl"
            | "alt"
            | "option"
            | "opt"
            | "platform"
            | "cmd"
            | "command"
            | "super"
            | "win"
            | "meta"
            | "function"
            | "fn"
            | "capslock"
    ) {
        return RecordKeyOutcome::IgnoreModifierOnly;
    }

    let m = &ks.modifiers;
    if !m.control && !m.alt && !m.platform && !m.shift {
        if matches!(key_lower.as_str(), "escape" | "esc") {
            return RecordKeyOutcome::Cancel;
        }
        if matches!(key_lower.as_str(), "backspace" | "delete" | "forwarddelete") {
            return RecordKeyOutcome::ClearToDisabled;
        }
    }

    let Some((key, implied_shift)) = parse_hotkey_key(&key_lower) else {
        return RecordKeyOutcome::UnsupportedKey;
    };

    let chord = HotkeyChord {
        ctrl: m.control,
        alt: m.alt,
        shift: m.shift || implied_shift,
        meta: m.platform,
        key,
    };
    if !chord.is_valid_global() {
        return RecordKeyOutcome::RejectedNeedsModifier;
    }
    RecordKeyOutcome::Recorded(GlobalHotkeyBinding::Chord(chord))
}

#[cfg(windows)]
mod win_hotkeys {
    use std::sync::{Mutex, OnceLock};
    use std::sync::mpsc as std_mpsc;
    use std::thread;

    use tokio::sync::mpsc::UnboundedSender;
    use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, WPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetMessageW, HWND_MESSAGE, MSG, PostMessageW, WM_APP,
        WM_HOTKEY,
    };

    use super::{GlobalHotkeyBinding, GlobalHotkeyError, GlobalHotkeySlot, ShellCommand};

    const HOTKEY_ID_WINDOW: i32 = 1;
    const HOTKEY_ID_QUICK_CAPTURE: i32 = 2;
    const HOTKEY_ID_QUICK_EXCERPT: i32 = 3;
    const WM_REBIND: u32 = WM_APP + 1;

    enum WinHotkeyRequest {
        Rebind {
            slot: GlobalHotkeySlot,
            binding: GlobalHotkeyBinding,
            reply: std_mpsc::Sender<Result<(), GlobalHotkeyError>>,
        },
        Shutdown,
    }

    struct WinHotkeyHost {
        hwnd: isize,
        req_tx: std_mpsc::Sender<WinHotkeyRequest>,
    }

    static WIN_HOTKEY_HOST: OnceLock<Mutex<Option<WinHotkeyHost>>> = OnceLock::new();

    fn host_slot() -> &'static Mutex<Option<WinHotkeyHost>> {
        WIN_HOTKEY_HOST.get_or_init(|| Mutex::new(None))
    }

    fn slot_id(slot: GlobalHotkeySlot) -> i32 {
        match slot {
            GlobalHotkeySlot::ToggleWindow => HOTKEY_ID_WINDOW,
            GlobalHotkeySlot::QuickCapture => HOTKEY_ID_QUICK_CAPTURE,
            GlobalHotkeySlot::QuickExcerpt => HOTKEY_ID_QUICK_EXCERPT,
        }
    }

    unsafe fn register_slot(
        hwnd: HWND,
        slot: GlobalHotkeySlot,
        binding: GlobalHotkeyBinding,
    ) -> Result<(), GlobalHotkeyError> {
        let Some((mods, vk)) = binding.win32_modifiers_and_vk() else {
            return match binding {
                GlobalHotkeyBinding::Disabled => Ok(()),
                GlobalHotkeyBinding::Chord(_) => Err(GlobalHotkeyError::InvalidChord),
            };
        };
        let ok = unsafe { RegisterHotKey(hwnd, slot_id(slot), mods, vk) };
        if ok != 0 {
            Ok(())
        } else {
            let code = unsafe { GetLastError() as i32 };
            Err(GlobalHotkeyError::OsConflictOrRejected { os_code: code })
        }
    }

    pub fn install(
        tx: UnboundedSender<ShellCommand>,
        initial_window: GlobalHotkeyBinding,
        initial_quick_capture: GlobalHotkeyBinding,
        initial_quick_excerpt: GlobalHotkeyBinding,
    ) {
        let (req_tx, req_rx) = std_mpsc::channel::<WinHotkeyRequest>();
        let (ready_tx, ready_rx) = std_mpsc::channel::<isize>();

        let spawned = thread::Builder::new()
            .name("gpui-win-hotkeys".to_string())
            .spawn(move || {
                let class_w: Vec<u16> = "STATIC".encode_utf16().chain(core::iter::once(0)).collect();
                let hwnd = unsafe {
                    CreateWindowExW(
                        0,
                        class_w.as_ptr(),
                        std::ptr::null(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null(),
                    )
                };
                if hwnd.is_null() {
                    let _ = ready_tx.send(0);
                    return;
                }

                let mut cur_window = GlobalHotkeyBinding::Disabled;
                if unsafe { register_slot(hwnd, GlobalHotkeySlot::ToggleWindow, initial_window) }
                    .is_ok()
                {
                    cur_window = initial_window;
                }
                let mut cur_qc = GlobalHotkeyBinding::Disabled;
                if unsafe {
                    register_slot(
                        hwnd,
                        GlobalHotkeySlot::QuickCapture,
                        initial_quick_capture,
                    )
                }
                .is_ok()
                {
                    cur_qc = initial_quick_capture;
                }
                let mut cur_qe = GlobalHotkeyBinding::Disabled;
                if unsafe {
                    register_slot(
                        hwnd,
                        GlobalHotkeySlot::QuickExcerpt,
                        initial_quick_excerpt,
                    )
                }
                .is_ok()
                {
                    cur_qe = initial_quick_excerpt;
                }

                let _ = ready_tx.send(hwnd as isize);

                let mut msg = MSG::default();
                loop {
                    let res = unsafe { GetMessageW(&mut msg, hwnd, 0, 0) };
                    if res <= 0 {
                        break;
                    }
                    match msg.message {
                        WM_HOTKEY => {
                            let id = msg.wParam as i32;
                            if id == HOTKEY_ID_WINDOW {
                                let _ = tx.send(ShellCommand::ToggleWindow);
                            } else if id == HOTKEY_ID_QUICK_CAPTURE {
                                let _ = tx.send(ShellCommand::ToggleQuickCapture);
                            } else if id == HOTKEY_ID_QUICK_EXCERPT {
                                let _ = tx.send(ShellCommand::TriggerGlobalQuickExcerpt);
                            }
                        }
                        WM_REBIND => {
                            let mut should_exit = false;
                            while let Ok(req) = req_rx.try_recv() {
                                match req {
                                    WinHotkeyRequest::Rebind {
                                        slot,
                                        binding,
                                        reply,
                                    } => {
                                        let prev = match slot {
                                            GlobalHotkeySlot::ToggleWindow => cur_window,
                                            GlobalHotkeySlot::QuickCapture => cur_qc,
                                            GlobalHotkeySlot::QuickExcerpt => cur_qe,
                                        };
                                        unsafe {
                                            let _ = UnregisterHotKey(hwnd, slot_id(slot));
                                        }
                                        let outcome = unsafe { register_slot(hwnd, slot, binding) };
                                        if outcome.is_ok() {
                                            match slot {
                                                GlobalHotkeySlot::ToggleWindow => {
                                                    cur_window = binding;
                                                }
                                                GlobalHotkeySlot::QuickCapture => {
                                                    cur_qc = binding;
                                                }
                                                GlobalHotkeySlot::QuickExcerpt => {
                                                    cur_qe = binding;
                                                }
                                            }
                                        } else {
                                            let _ = unsafe { register_slot(hwnd, slot, prev) };
                                        }
                                        let _ = reply.send(outcome);
                                    }
                                    WinHotkeyRequest::Shutdown => {
                                        should_exit = true;
                                    }
                                }
                            }
                            if should_exit {
                                break;
                            }
                        }
                        _ => {}
                    }
                }

                unsafe {
                    let _ = UnregisterHotKey(hwnd, HOTKEY_ID_WINDOW);
                    let _ = UnregisterHotKey(hwnd, HOTKEY_ID_QUICK_CAPTURE);
                    let _ = UnregisterHotKey(hwnd, HOTKEY_ID_QUICK_EXCERPT);
                    let _ = DestroyWindow(hwnd);
                }
            });

        if spawned.is_ok()
            && let Ok(hwnd_raw) = ready_rx.recv()
            && hwnd_raw != 0
            && let Ok(mut guard) = host_slot().lock()
        {
            *guard = Some(WinHotkeyHost {
                hwnd: hwnd_raw,
                req_tx,
            });
        }
    }

    pub fn update(
        slot: GlobalHotkeySlot,
        binding: GlobalHotkeyBinding,
    ) -> Result<(), GlobalHotkeyError> {
        let (hwnd_raw, req_tx) = {
            let Ok(guard) = host_slot().lock() else {
                return Ok(());
            };
            let Some(host) = guard.as_ref() else {
                return Ok(());
            };
            (host.hwnd, host.req_tx.clone())
        };
        let (reply_tx, reply_rx) = std_mpsc::channel();
        if req_tx
            .send(WinHotkeyRequest::Rebind {
                slot,
                binding,
                reply: reply_tx,
            })
            .is_err()
        {
            return Ok(());
        }
        unsafe {
            let _ = PostMessageW(hwnd_raw as HWND, WM_REBIND, 0 as WPARAM, 0 as LPARAM);
        }
        reply_rx.recv().unwrap_or(Ok(()))
    }

    pub fn teardown() {
        let host = host_slot().lock().ok().and_then(|mut g| g.take());
        if let Some(host) = host {
            let _ = host.req_tx.send(WinHotkeyRequest::Shutdown);
            unsafe {
                let _ = PostMessageW(host.hwnd as HWND, WM_REBIND, 0 as WPARAM, 0 as LPARAM);
            }
        }
    }
}

#[cfg(windows)]
pub fn install_windows_hotkey_hooks(
    tx: tokio::sync::mpsc::UnboundedSender<ShellCommand>,
    initial_window: GlobalHotkeyBinding,
    initial_quick_capture: GlobalHotkeyBinding,
    initial_quick_excerpt: GlobalHotkeyBinding,
) {
    win_hotkeys::install(tx, initial_window, initial_quick_capture, initial_quick_excerpt);
}

#[cfg(windows)]
pub fn synthesize_windows_ctrl_c() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_CONTROL,
        VK_MENU, VK_SHIFT,
    };
    let make_key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [
        make_key(VK_MENU, true),
        make_key(VK_SHIFT, true),
        make_key(VK_CONTROL, false),
        make_key(b'C' as u16, false),
        make_key(b'C' as u16, true),
        make_key(VK_CONTROL, true),
    ];
    unsafe {
        let _ = SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

#[cfg(windows)]
pub fn update_windows_global_hotkey(
    slot: GlobalHotkeySlot,
    binding: GlobalHotkeyBinding,
) -> Result<(), GlobalHotkeyError> {
    win_hotkeys::update(slot, binding)
}

#[cfg(windows)]
pub fn teardown_windows_hotkey_hooks() {
    win_hotkeys::teardown();
}

/// Apply a global hotkey update through the active OS backend.
/// Returns `Ok(())` on Linux or in headless unit-test runs with no installed native shell.
pub fn apply_os_global_hotkey(
    slot: GlobalHotkeySlot,
    binding: GlobalHotkeyBinding,
) -> Result<(), GlobalHotkeyError> {
    #[cfg(target_os = "macos")]
    {
        crate::macos_shell::update_global_hotkey(slot, binding)
    }
    #[cfg(windows)]
    {
        update_windows_global_hotkey(slot, binding)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (slot, binding);
        Ok(())
    }
}

/// Visual status tone for the non-activating floating HUD pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudTone {
    Success,
    Warning,
    Error,
}

/// Commands dispatched from OS-level hooks (Carbon hotkey, NSStatusItem, UDS/Named Pipe activator)
/// across an async MPSC bus to the GPUI main thread without ever touching `AppCell` from callbacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellCommand {
    ActivateWindow,
    ToggleWindow,
    ToggleQuickCapture,
    TriggerGlobalQuickExcerpt,
    ShowFloatingHud {
        tone: HudTone,
        message: String,
    },
    QuickExcerpt(String),
    NewBlock,
    OpenClipboard,
    LockVault,
    SetHotkeyPreset(HotkeyPreset),
    SetGlobalHotkey {
        slot: GlobalHotkeySlot,
        binding: GlobalHotkeyBinding,
    },
    SetHideDockIcon(bool),
    RequestQuit,
}

/// Wire command exchanged over the single-instance activation UDS / Named Pipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationCommand {
    Activate,
    QuickCapture,
    QuickExcerpt,
}

impl ActivationCommand {
    pub const fn wire_line(self) -> &'static [u8] {
        match self {
            Self::Activate => b"ACTIVATE\n",
            Self::QuickCapture => b"QUICK_CAPTURE\n",
            Self::QuickExcerpt => b"QUICK_EXCERPT\n",
        }
    }

    pub fn parse_wire(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ACTIVATE" => Some(Self::Activate),
            "QUICK_CAPTURE" => Some(Self::QuickCapture),
            "QUICK_EXCERPT" => Some(Self::QuickExcerpt),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyCapability {
    /// Global OS shortcut available (macOS Cocoa/Carbon hotkey / Windows RegisterHotKey / Linux X11).
    NativeGlobalShortcut {
        backend: &'static str,
        default_chord: &'static str,
    },
    /// Wayland session without compositor-independent global hotkey API: never crashes,
    /// preserves explicit `mynote-desktop --activate` command, desktop launcher, and tray entry.
    UnavailableWaylandFallback {
        activate_command: String,
        tray_supported: bool,
        compositor_hint: &'static str,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopPlatformPolicy {
    pub os: DesktopOs,
    pub is_wayland: bool,
    pub hotkey: HotkeyCapability,
    pub hide_keeps_process_resident: bool,
    pub supports_system_tray: bool,
    pub daemon_transport_kind: &'static str,
}

impl DesktopPlatformPolicy {
    pub fn detect_current() -> Self {
        let wayland_display = std::env::var("WAYLAND_DISPLAY").ok();
        let xdg_session = std::env::var("XDG_SESSION_TYPE").ok();
        Self::detect_from_env(
            DesktopOs::current(),
            wayland_display.as_deref(),
            xdg_session.as_deref(),
        )
    }

    pub fn detect_from_env(
        os: DesktopOs,
        wayland_display: Option<&str>,
        xdg_session_type: Option<&str>,
    ) -> Self {
        match os {
            DesktopOs::MacOs => Self {
                os,
                is_wayland: false,
                hotkey: HotkeyCapability::NativeGlobalShortcut {
                    backend: "macos-carbon-hotkey",
                    default_chord: "Ctrl+Option+Space",
                },
                hide_keeps_process_resident: true,
                supports_system_tray: true,
                daemon_transport_kind: "unix-domain-socket-0600",
            },
            DesktopOs::Windows => Self {
                os,
                is_wayland: false,
                hotkey: HotkeyCapability::NativeGlobalShortcut {
                    backend: "win32-register-hotkey",
                    default_chord: "Ctrl+Alt+Space",
                },
                hide_keeps_process_resident: true,
                supports_system_tray: true,
                daemon_transport_kind: "windows-named-pipe-owner-sddl",
            },
            DesktopOs::Linux => {
                let is_wayland = wayland_display
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
                    || xdg_session_type
                        .map(|s| s.eq_ignore_ascii_case("wayland"))
                        .unwrap_or(false);
                if is_wayland {
                    Self {
                        os,
                        is_wayland: true,
                        hotkey: HotkeyCapability::UnavailableWaylandFallback {
                            activate_command: "mynote-desktop --activate".to_string(),
                            tray_supported: true,
                            compositor_hint: "Wayland has no compositor-independent global hotkey protocol; use the system tray, desktop launcher, or bind `mynote-desktop --activate` in your compositor (e.g. Hyprland/Sway).",
                        },
                        hide_keeps_process_resident: true,
                        supports_system_tray: true,
                        daemon_transport_kind: "unix-domain-socket-0600",
                    }
                } else {
                    Self {
                        os,
                        is_wayland: false,
                        hotkey: HotkeyCapability::NativeGlobalShortcut {
                            backend: "x11-xgrabkey",
                            default_chord: "Alt+Space",
                        },
                        hide_keeps_process_resident: true,
                        supports_system_tray: true,
                        daemon_transport_kind: "unix-domain-socket-0600",
                    }
                }
            }
        }
    }
}

/// Distinct window lifecycle decision distinguishing Hide (resident hot-wake) from Quit (process exit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifecycleDecision {
    /// Hide the main window after flushing Tier 1 drafts and executing the 4-step Vault atomic lock.
    HideWindowAndKeepResident,
    /// Safe to terminate process immediately.
    QuitAllowed,
    /// Block silent exit and prompt user to wait or explicitly discard unsaved work.
    QuitBlocked { guard: ExitGuard, message: String },
}

pub fn evaluate_window_close(quit_requested: bool, guard: ExitGuard) -> LifecycleDecision {
    evaluate_window_close_localized(quit_requested, guard, crate::prefs::Locale::En)
}

pub fn evaluate_window_close_localized(
    quit_requested: bool,
    guard: ExitGuard,
    locale: crate::prefs::Locale,
) -> LifecycleDecision {
    if !quit_requested {
        return LifecycleDecision::HideWindowAndKeepResident;
    }
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    match guard {
        ExitGuard::Clean => LifecycleDecision::QuitAllowed,
        ExitGuard::PendingInFlight { count } => LifecycleDecision::QuitBlocked {
            guard: ExitGuard::PendingInFlight { count },
            message: if is_zh {
                format!("仍有 {count} 个在途保存请求，请等待完成或明确放弃")
            } else {
                format!("{count} save request(s) still in flight; wait for completion or discard explicitly")
            },
        },
        ExitGuard::PendingSealedCommits { count } => LifecycleDecision::QuitBlocked {
            guard: ExitGuard::PendingSealedCommits { count },
            message: if is_zh {
                format!("仍有 {count} 份未送达本机服务的密文草稿，禁止静默退出")
            } else {
                format!("{count} encrypted draft(s) have not yet reached the local service; silent quit is blocked")
            },
        },
        ExitGuard::UnsavedDrafts { ref block_ids } => {
            let n = block_ids.len();
            LifecycleDecision::QuitBlocked {
                guard,
                message: if is_zh {
                    format!("仍有 {n} 个块存在未落盘草稿或未决冲突，禁止静默退出")
                } else {
                    format!("{n} block(s) have unsaved drafts or unresolved conflicts; silent quit is blocked")
                },
            }
        }
    }
}

/// Deterministic cross-platform desktop single-instance activation endpoint.
pub fn activation_socket_path(data_dir: &Path) -> PathBuf {
    let candidate = data_dir.join("desktop-activate.sock");
    if candidate.as_os_str().len() < 96 {
        return candidate;
    }
    let mut hasher = Sha256::new();
    hasher.update(data_dir.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    PathBuf::from("/tmp").join(format!("mn-desk-{hex}.sock"))
}

/// Deterministic Windows single-instance named pipe endpoint matching Owner-SDDL naming convention.
pub fn windows_activation_pipe_name(data_dir: &Path) -> String {
    let digest = blake3::hash(data_dir.to_string_lossy().as_bytes());
    let hex: String = digest.as_bytes()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!(r"\\.\pipe\mynote-desktop-{hex}")
}

/// Generate Linux XDG `.desktop` launcher entry for Wayland/X11 explicit activation.
pub fn render_linux_desktop_entry(bin_path: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=my-note\n\
         Comment=Local-first E2EE scratchpad workbench\n\
         Exec={bin_path} --activate\n\
         Icon=dev.mynote.desktop\n\
         StartupWMClass=dev.mynote.desktop\n\
         Terminal=false\n\
         Categories=Utility;Office;TextEditor;\n\
         StartupNotify=true\n"
    )
}

/// Generate macOS LaunchAgent / upgrade handoff metadata descriptor.
pub fn render_macos_activation_spec(bin_path: &str) -> String {
    format!(
        "label=dev.mynote.desktop\n\
         program={bin_path}\n\
         activate_arg=--activate\n\
         hide_keeps_resident=true\n\
         daemon_ipc=unix-domain-socket-0600\n"
    )
}

/// Single-instance activation server on Unix (`0600` UDS) so repeated invocations focus the
/// existing GPUI window instead of spawning duplicate processes.
#[cfg(unix)]
pub struct SingleInstanceActivator {
    socket_path: PathBuf,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

#[cfg(unix)]
impl SingleInstanceActivator {
    /// Try to activate an already-running desktop instance for `data_dir`.
    /// Returns `Ok(true)` if an existing instance acknowledged `ACTIVATE`, `Ok(false)` if none is running.
    pub fn try_activate_existing(data_dir: &Path) -> std::io::Result<bool> {
        Self::try_send_command(data_dir, ActivationCommand::Activate)
    }

    /// Try to send an `ActivationCommand` (`ACTIVATE` or `QUICK_CAPTURE`) to an existing instance.
    pub fn try_send_command(data_dir: &Path, cmd: ActivationCommand) -> std::io::Result<bool> {
        use std::os::unix::net::UnixStream;
        let path = activation_socket_path(data_dir);
        let Ok(mut stream) = UnixStream::connect(&path) else {
            return Ok(false);
        };
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        stream.write_all(cmd.wire_line())?;
        stream.flush()?;
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        Ok(n > 0 && line.trim() == "OK")
    }

    /// Bind the single-instance activation socket with strict `0600` permissions and invoke
    /// `on_activate` whenever a secondary launch requests window focus.
    pub fn bind<F>(data_dir: &Path, on_activate: F) -> std::io::Result<Self>
    where
        F: Fn() + Send + Sync + 'static,
    {
        Self::bind_command(data_dir, move |_cmd| on_activate())
    }

    /// Bind the single-instance activation socket and dispatch parsed `ActivationCommand` frames.
    pub fn bind_command<F>(data_dir: &Path, on_cmd: F) -> std::io::Result<Self>
    where
        F: Fn(ActivationCommand) + Send + Sync + 'static,
    {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;

        let socket_path = activation_socket_path(data_dir);
        if let Some(parent) = socket_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let _ = std::fs::remove_file(&socket_path);
        let listener = UnixListener::bind(&socket_path)?;
        std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let cb = Arc::new(on_cmd);
        let handle = thread::Builder::new()
            .name("gpui-single-instance".to_string())
            .spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                            let mut line = String::new();
                            let mut reader = BufReader::new(&stream);
                            if reader.read_line(&mut line).is_ok() {
                                if let Some(parsed) = ActivationCommand::parse_wire(&line) {
                                    cb(parsed);
                                    let _ = stream.write_all(b"OK\n");
                                    let _ = stream.flush();
                                }
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(25));
                        }
                        Err(_) => break,
                    }
                }
            })
            .expect("spawn single-instance activation thread");

        Ok(Self {
            socket_path,
            stop,
            handle: Some(handle),
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

#[cfg(unix)]
impl Drop for SingleInstanceActivator {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

/// Cross-platform helper: try waking an already-running `mynote-desktop` for `data_dir`.
pub fn try_activate_existing_any(data_dir: &Path) -> std::io::Result<bool> {
    try_send_activation_command_any(data_dir, ActivationCommand::Activate)
}

/// Cross-platform helper: send `ACTIVATE` or `QUICK_CAPTURE` to an already-running desktop instance.
pub fn try_send_activation_command_any(
    data_dir: &Path,
    cmd: ActivationCommand,
) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        SingleInstanceActivator::try_send_command(data_dir, cmd)
    }
    #[cfg(windows)]
    {
        use std::fs::OpenOptions;
        use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
        let pipe_name = windows_activation_pipe_name(data_dir);
        let pipe_w: Vec<u16> = pipe_name.encode_utf16().chain(core::iter::once(0)).collect();
        let ready = unsafe { WaitNamedPipeW(pipe_w.as_ptr(), 150) };
        if ready == 0 {
            return Ok(false);
        }
        let Ok(mut pipe) = OpenOptions::new().read(true).write(true).open(&pipe_name) else {
            return Ok(false);
        };
        pipe.write_all(cmd.wire_line())?;
        pipe.flush()?;
        let mut reader = BufReader::new(pipe);
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        Ok(n > 0 && line.trim() == "OK")
    }
}

#[cfg(windows)]
pub struct WindowsSingleInstanceActivator {
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl WindowsSingleInstanceActivator {
    pub fn bind<F>(data_dir: &Path, on_activate: F) -> std::io::Result<Self>
    where
        F: Fn() + Send + Sync + 'static,
    {
        Self::bind_command(data_dir, move |_cmd| on_activate())
    }

    pub fn bind_command<F>(data_dir: &Path, on_cmd: F) -> std::io::Result<Self>
    where
        F: Fn(ActivationCommand) + Send + Sync + 'static,
    {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::Foundation::{
            CloseHandle, LocalFree, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
        };
        use windows_sys::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_TYPE_BYTE, PIPE_WAIT,
        };

        let pipe_name = windows_activation_pipe_name(data_dir);
        let pipe_w: Vec<u16> = pipe_name.encode_utf16().chain(core::iter::once(0)).collect();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let cb = Arc::new(on_cmd);

        let create_pipe = move |first: bool| -> std::io::Result<windows_sys::Win32::Foundation::HANDLE> {
            let sddl_w: Vec<u16> = "D:P(A;;GA;;;OW)"
                .encode_utf16()
                .chain(core::iter::once(0))
                .collect();
            let mut psd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl_w.as_ptr(),
                    SDDL_REVISION_1,
                    &mut psd,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let sa = SECURITY_ATTRIBUTES {
                nLength: core::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: psd,
                bInheritHandle: 0,
            };
            let open_mode = if first {
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                PIPE_ACCESS_DUPLEX
            };
            let handle = unsafe {
                CreateNamedPipeW(
                    pipe_w.as_ptr(),
                    open_mode,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    1,
                    512,
                    512,
                    50,
                    &sa,
                )
            };
            unsafe {
                let _ = LocalFree(psd.cast());
            }
            if handle == INVALID_HANDLE_VALUE {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(handle)
            }
        };

        let first_handle = create_pipe(true)?;

        let raw_first = first_handle as usize;
        let handle = thread::Builder::new()
            .name("gpui-win-single-instance".to_string())
            .spawn(move || {
                let mut current = raw_first as windows_sys::Win32::Foundation::HANDLE;
                while !stop_bg.load(Ordering::Relaxed) {
                    if current == INVALID_HANDLE_VALUE {
                        match create_pipe(false) {
                            Ok(h) => current = h,
                            Err(_) => {
                                thread::sleep(Duration::from_millis(50));
                                continue;
                            }
                        }
                    }
                    let connected = unsafe { ConnectNamedPipe(current, std::ptr::null_mut()) } != 0
                        || std::io::Error::last_os_error().raw_os_error()
                            == Some(ERROR_PIPE_CONNECTED as i32);
                    if connected && !stop_bg.load(Ordering::Relaxed) {
                        let mut file = unsafe { std::fs::File::from_raw_handle(current as *mut _) };
                        let mut reader = BufReader::new(&file);
                        let mut line = String::new();
                        if reader.read_line(&mut line).is_ok()
                            && let Some(parsed) = ActivationCommand::parse_wire(&line)
                        {
                            cb(parsed);
                            let _ = file.write_all(b"OK\n");
                            let _ = file.flush();
                        }
                        drop(file);
                        current = INVALID_HANDLE_VALUE;
                    } else {
                        unsafe {
                            CloseHandle(current);
                        }
                        current = INVALID_HANDLE_VALUE;
                    }
                }
                if current != INVALID_HANDLE_VALUE {
                    unsafe {
                        CloseHandle(current);
                    }
                }
            })
            .expect("spawn windows single-instance thread");

        Ok(Self {
            stop,
            handle: Some(handle),
        })
    }
}

#[cfg(windows)]
impl Drop for WindowsSingleInstanceActivator {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.handle.take();
    }
}

pub enum SingleInstanceGuard {
    #[cfg(unix)]
    Unix(SingleInstanceActivator),
    #[cfg(windows)]
    Windows(WindowsSingleInstanceActivator),
}

pub fn bind_single_instance<F>(data_dir: &Path, on_activate: F) -> std::io::Result<SingleInstanceGuard>
where
    F: Fn() + Send + Sync + 'static,
{
    bind_single_instance_command(data_dir, move |_cmd| on_activate())
}

pub fn bind_single_instance_command<F>(
    data_dir: &Path,
    on_cmd: F,
) -> std::io::Result<SingleInstanceGuard>
where
    F: Fn(ActivationCommand) + Send + Sync + 'static,
{
    #[cfg(unix)]
    {
        SingleInstanceActivator::bind_command(data_dir, on_cmd).map(SingleInstanceGuard::Unix)
    }
    #[cfg(windows)]
    {
        WindowsSingleInstanceActivator::bind_command(data_dir, on_cmd)
            .map(SingleInstanceGuard::Windows)
    }
}

/// Locate the `mynote` CLI binary for auto-starting an ALREADY-INITIALIZED local daemon.
pub fn resolve_mynote_cli_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let bin_name = if cfg!(windows) { "mynote.exe" } else { "mynote" };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    for fixed in [
        "/opt/homebrew/bin/mynote",
        "/usr/local/bin/mynote",
        "/usr/bin/mynote",
    ] {
        let p = PathBuf::from(fixed);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(bin_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonAutostartOutcome {
    AlreadyRunning,
    SpawnedAndReady,
    FreshUninitialized,
    DaemonBinaryNotFound,
    SpawnFailed(String),
}

/// Safely ensure the local daemon is running WITHOUT ever creating an orphan `mynote.db` on fresh machines:
/// - If `ping(data_dir)` already succeeds, returns `AlreadyRunning`.
/// - If `<data_dir>/mynote.db` does NOT exist yet, returns `FreshUninitialized` without spawning anything.
/// - Only when `mynote.db` ALREADY exists and the daemon is stopped, spawns `mynote daemon --data-dir <dir>`
///   detached and waits briefly for `ping` readiness.
pub fn ensure_existing_daemon_running(data_dir: &Path) -> DaemonAutostartOutcome {
    if crate::local_ipc_client::ping(data_dir).is_ok() {
        return DaemonAutostartOutcome::AlreadyRunning;
    }
    if !data_dir.join("mynote.db").is_file() {
        return DaemonAutostartOutcome::FreshUninitialized;
    }
    let Some(cli_bin) = resolve_mynote_cli_binary() else {
        return DaemonAutostartOutcome::DaemonBinaryNotFound;
    };

    let mut cmd = Command::new(&cli_bin);
    cmd.arg("--data-dir")
        .arg(data_dir)
        .arg("daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }

    if let Err(err) = cmd.spawn() {
        return DaemonAutostartOutcome::SpawnFailed(err.to_string());
    }

    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        if crate::local_ipc_client::ping(data_dir).is_ok() {
            return DaemonAutostartOutcome::SpawnedAndReady;
        }
        thread::sleep(Duration::from_millis(50));
    }
    DaemonAutostartOutcome::SpawnFailed(
        "Local service startup timed out; check logs or run `mynote daemon` manually".to_string(),
    )
}

#[cfg(test)]
mod global_hotkey_tests {
    use super::*;
    use crate::prefs::Locale;

    #[test]
    fn preset_conversion_and_labels_match_legacy_macos_strings() {
        for preset in HotkeyPreset::all_macos() {
            let binding = GlobalHotkeyBinding::from_preset(preset);
            assert_eq!(binding.matching_preset(), Some(preset));
            assert_eq!(
                binding.display_label(DesktopOs::MacOs, Locale::En),
                preset.macos_label_for(Locale::En)
            );
            assert_eq!(
                binding.display_label(DesktopOs::MacOs, Locale::ZhCn),
                preset.macos_label_for(Locale::ZhCn)
            );
        }

        let custom = GlobalHotkeyBinding::Chord(HotkeyChord {
            ctrl: false,
            alt: false,
            shift: true,
            meta: true,
            key: HotkeyKey::K,
        });
        assert_eq!(custom.matching_preset(), None);
        assert_eq!(custom.display_label(DesktopOs::MacOs, Locale::En), "⇧⌘K");
        assert_eq!(
            custom.display_label(DesktopOs::Windows, Locale::En),
            "Shift+Win+K"
        );
        let json = serde_json::to_string(&custom).expect("serialize custom chord");
        let back: GlobalHotkeyBinding =
            serde_json::from_str(&json).expect("deserialize custom chord");
        assert_eq!(back, custom);
    }

    #[test]
    fn carbon_and_win32_keycode_mappings_and_validation_rules() {
        let win_default = GlobalHotkeyBinding::default_toggle_window();
        let (ck, cm) = win_default.carbon_keycode_and_modifiers().expect("carbon");
        assert_eq!(ck, 0x31); // kVK_Space
        assert_eq!(cm, (1 << 12) | (1 << 11)); // controlKey | optionKey

        let (wm, wvk) = win_default.win32_modifiers_and_vk().expect("win32");
        assert_eq!(wm, 0x4000 | 0x0002 | 0x0001); // MOD_NOREPEAT | MOD_CONTROL | MOD_ALT
        assert_eq!(wvk, 0x20); // VK_SPACE

        let f13 = GlobalHotkeyBinding::Chord(HotkeyChord {
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
            key: HotkeyKey::F13,
        });
        assert_eq!(f13.carbon_keycode_and_modifiers(), Some((0x69, 0)));
        assert_eq!(f13.win32_modifiers_and_vk(), Some((0x4000, 0x7C)));

        let bare_letter = GlobalHotkeyBinding::Chord(HotkeyChord {
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
            key: HotkeyKey::A,
        });
        assert_eq!(bare_letter.carbon_keycode_and_modifiers(), None);
        assert_eq!(bare_letter.win32_modifiers_and_vk(), None);
    }

    #[test]
    fn record_hotkey_from_gpui_keystroke_handles_edge_cases() {
        let ks = |s: &'static str| gpui_kit::Keystroke::parse(s).expect("parse keystroke");

        assert_eq!(
            record_hotkey_from_keystroke(&ks("shift")),
            RecordKeyOutcome::IgnoreModifierOnly
        );
        assert_eq!(
            record_hotkey_from_keystroke(&ks("ctrl")),
            RecordKeyOutcome::IgnoreModifierOnly
        );
        assert_eq!(
            record_hotkey_from_keystroke(&ks("escape")),
            RecordKeyOutcome::Cancel
        );
        assert_eq!(
            record_hotkey_from_keystroke(&ks("backspace")),
            RecordKeyOutcome::ClearToDisabled
        );
        assert_eq!(
            record_hotkey_from_keystroke(&ks("a")),
            RecordKeyOutcome::RejectedNeedsModifier
        );
        assert_eq!(
            record_hotkey_from_keystroke(&ks("shift-a")),
            RecordKeyOutcome::RejectedNeedsModifier
        );
        assert_eq!(
            record_hotkey_from_keystroke(&ks("space")),
            RecordKeyOutcome::RejectedNeedsModifier
        );
        assert_eq!(
            record_hotkey_from_keystroke(&ks("f12")),
            RecordKeyOutcome::Recorded(GlobalHotkeyBinding::Chord(HotkeyChord {
                ctrl: false,
                alt: false,
                shift: false,
                meta: false,
                key: HotkeyKey::F12,
            }))
        );
        assert_eq!(
            record_hotkey_from_keystroke(&ks("ctrl-@")),
            RecordKeyOutcome::Recorded(GlobalHotkeyBinding::Chord(HotkeyChord {
                ctrl: true,
                alt: false,
                shift: true,
                meta: false,
                key: HotkeyKey::Digit2,
            }))
        );
        assert_eq!(
            record_hotkey_from_keystroke(&ks("cmd-shift-k")),
            RecordKeyOutcome::Recorded(GlobalHotkeyBinding::Chord(HotkeyChord {
                ctrl: false,
                alt: false,
                shift: true,
                meta: true,
                key: HotkeyKey::K,
            }))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_carbon_dual_registration_and_conflict_detection() {
        let first = GlobalHotkeyBinding::Chord(HotkeyChord {
            ctrl: true,
            alt: true,
            shift: true,
            meta: true,
            key: HotkeyKey::F19,
        });
        let second = GlobalHotkeyBinding::Chord(HotkeyChord {
            ctrl: true,
            alt: true,
            shift: true,
            meta: true,
            key: HotkeyKey::F18,
        });
        let (s1, s2, s_dup) =
            crate::macos_shell::probe_dual_carbon_hotkeys(first, second).expect("probe dual");
        assert_eq!(s1, 0, "slot 1 registration should succeed");
        assert_eq!(s2, 0, "slot 2 registration should succeed");
        assert_ne!(s_dup, 0, "duplicate chord registration must report OSStatus conflict");
    }
}
