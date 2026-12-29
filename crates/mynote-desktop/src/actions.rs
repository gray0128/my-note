//! Typed GPUI actions and cross-platform keybindings for `mynote-desktop`.

use gpui_kit::{Action, App, KeyBinding, actions};

actions!(
    mynote_desktop,
    [
        RequestQuit,
        HideWindow,
        ToggleCommandPalette,
        ToggleBufferSwitcher,
        ToggleSidebar,
        ToggleFindBar,
        FindNextMatch,
        FindPrevMatch,
        ToggleClipboardDrawer,
        ToggleShortcutsDialog,
        ToggleVaultDialog,
        NewBlockBelow,
        NewBuffer,
        SaveNow,
        FormatFocusedBlock,
        CopyFocusedBlock,
        CopyFocusedBlockId,
        CollapseAllBlocks,
        ExpandAllBlocks,
        CycleViewMode,
        ToggleBlockSplitMode,
        SetBlockModeSource,
        SetBlockModeSplit,
        SetBlockModePreview,
        ToggleReaderMode,
        ToggleQuickCapture,
        AddSelectionToDefaultBuffer,
        OpenLanguagePicker,
        FocusPrevBlock,
        FocusNextBlock,
        MoveBlockUp,
        MoveBlockDown,
        SelectAllOrBuffer,
        DismissTopOverlay,
        OpenHistorySheet,
        OpenTrashSheet,
        OpenDevicesDialog,
        OpenPluginsDialog,
        TriggerSyncNow,
        SwitchThemeSystem,
        SwitchThemeLight,
        SwitchThemeDark,
        SwitchPaletteWarm,
        SwitchPaletteQuartz,
        ToggleLocale,
        ToggleVimMode,
        PrevBuffer,
        NextBuffer,
    ]
);

fn bind<A: Action>(keystrokes: &str, action: A, context: Option<&str>, cx: &App) -> KeyBinding {
    KeyBinding::load(keystrokes, Box::new(action), None, false, None, cx).unwrap_or_else(|e| {
        let _ = context;
        panic!("invalid static keybinding `{keystrokes}`: {e}");
    })
}

/// Register all workbench and shell keybindings using `secondary-` (`Cmd` on macOS, `Ctrl` on Win/Linux).
pub fn register_default_keybindings(cx: &mut App) {
    let bindings = vec![
        bind("secondary-q", RequestQuit, None, cx),
        bind("secondary-w", HideWindow, None, cx),
        bind("secondary-k", ToggleCommandPalette, None, cx),
        bind("secondary-p", ToggleBufferSwitcher, None, cx),
        bind("secondary-b", ToggleSidebar, None, cx),
        bind("secondary-f", ToggleFindBar, None, cx),
        bind("secondary-\\", ToggleClipboardDrawer, None, cx),
        bind("secondary-/", ToggleShortcutsDialog, None, cx),
        bind("secondary-shift-l", ToggleVaultDialog, None, cx),
        bind("secondary-enter", NewBlockBelow, None, cx),
        bind("secondary-n", NewBuffer, None, cx),
        bind("secondary-s", SaveNow, None, cx),
        bind("secondary-shift-f", FormatFocusedBlock, None, cx),
        bind("secondary-shift-c", CopyFocusedBlock, None, cx),
        bind("secondary-alt-c", CopyFocusedBlockId, None, cx),
        bind("secondary-alt-[", CollapseAllBlocks, None, cx),
        bind("secondary-alt-]", ExpandAllBlocks, None, cx),
        bind("secondary-e", CycleViewMode, None, cx),
        bind("secondary-shift-e", ToggleBlockSplitMode, None, cx),
        bind("secondary-alt-1", SetBlockModeSource, None, cx),
        bind("secondary-alt-2", SetBlockModeSplit, None, cx),
        bind("secondary-alt-3", SetBlockModePreview, None, cx),
        bind("secondary-shift-r", ToggleReaderMode, None, cx),
        bind("secondary-shift-n", ToggleQuickCapture, None, cx),
        bind("secondary-l", OpenLanguagePicker, None, cx),
        bind("secondary-alt-up", FocusPrevBlock, None, cx),
        bind("secondary-alt-down", FocusNextBlock, None, cx),
        bind("secondary-alt-shift-up", MoveBlockUp, None, cx),
        bind("secondary-alt-shift-down", MoveBlockDown, None, cx),
        bind("secondary-[", PrevBuffer, None, cx),
        bind("secondary-]", NextBuffer, None, cx),
        bind("escape", DismissTopOverlay, None, cx),
    ];
    cx.bind_keys(bindings);
}

/// Platform-appropriate modifier prefix (`⌘` on macOS, `Ctrl+` on Windows/Linux).
pub fn mod_label() -> &'static str {
    if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" }
}

pub fn alt_label() -> &'static str {
    if cfg!(target_os = "macos") { "⌥" } else { "Alt+" }
}

pub fn shift_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "⇧"
    } else {
        "Shift+"
    }
}

/// Format a shortcut hint cleanly for UI badges and command palette rows.
pub fn format_shortcut(chord: &str) -> String {
    let base = if cfg!(target_os = "macos") {
        chord
            .replace("Mod+", "⌘")
            .replace("Shift+", "⇧")
            .replace("Alt+", "⌥")
            .replace("Ctrl+", "⌃")
    } else {
        chord.replace("Mod+", "Ctrl+")
    };
    base.replace("Up/Down", "↑/↓")
        .replace("Up", "↑")
        .replace("Down", "↓")
        .replace("Enter", "↵")
}
