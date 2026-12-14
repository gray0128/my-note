/// Vim modal state for the editor adapter layer.
///
/// Strictly mutually exclusive with active IME composition (`is_composing == true`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimMode {
    Normal,
    Insert,
    Visual { anchor: usize },
}

impl VimMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "NORMAL",
            Self::Insert => "INSERT",
            Self::Visual { .. } => "VISUAL",
        }
    }
}

/// Domain command emitted by the Vim modal adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VimCommand {
    /// Let the underlying editor / IME handle this keystroke untouched.
    PassThrough,
    /// Key consumed as the prefix of a two-key operator (`d`, `y`, `g`).
    ConsumePending,
    MoveLeft,
    MoveRight,
    MoveUp { cross_block: bool },
    MoveDown { cross_block: bool },
    MoveLineStart,
    MoveLineEnd,
    MoveWordForward,
    MoveWordBackward,
    MoveDocStart,
    MoveDocEnd,
    EnterInsertBefore,
    EnterInsertAfter,
    OpenLineBelow,
    OpenLineAbove,
    EnterVisual,
    ExitToNormal,
    DeleteChar,
    DeleteLine,
    DeleteSelection,
    YankLine,
    YankSelection,
    PasteAfter,
    Undo,
    Redo,
}

#[derive(Debug, Clone)]
pub struct VimState {
    pub enabled: bool,
    pub mode: VimMode,
    pending_operator: Option<char>,
    pub yank_register: String,
}

impl Default for VimState {
    fn default() -> Self {
        Self::new(false)
    }
}

impl VimState {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            mode: if enabled {
                VimMode::Normal
            } else {
                VimMode::Insert
            },
            pending_operator: None,
            yank_register: String::new(),
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.pending_operator = None;
        self.mode = if enabled {
            VimMode::Normal
        } else {
            VimMode::Insert
        };
    }

    pub fn pending_operator(&self) -> Option<char> {
        self.pending_operator
    }

    /// Pure state transition for a keydown event.
    ///
    /// Contract: when `is_composing` is true (active IME preedit), this method
    /// NEVER intercepts keys or mutates modal state.
    pub fn handle_key(
        &mut self,
        key: &str,
        shift: bool,
        control: bool,
        platform: bool,
        alt: bool,
        is_composing: bool,
        cursor_offset: usize,
        at_first_line: bool,
        at_last_line: bool,
    ) -> VimCommand {
        if !self.enabled || is_composing {
            return VimCommand::PassThrough;
        }
        // Leave OS/platform shortcuts (Cmd+C, Cmd+V, Cmd+Z, Alt+...) untouched.
        if platform || alt {
            return VimCommand::PassThrough;
        }

        match self.mode {
            VimMode::Insert => {
                if key == "escape" && !control {
                    self.mode = VimMode::Normal;
                    self.pending_operator = None;
                    VimCommand::ExitToNormal
                } else if !control && !shift && key == "up" && at_first_line {
                    VimCommand::MoveUp { cross_block: true }
                } else if !control && !shift && key == "down" && at_last_line {
                    VimCommand::MoveDown { cross_block: true }
                } else {
                    VimCommand::PassThrough
                }
            }
            VimMode::Normal | VimMode::Visual { .. } => {
                if control {
                    return if key == "r" {
                        self.pending_operator = None;
                        VimCommand::Redo
                    } else {
                        VimCommand::PassThrough
                    };
                }

                if key == "escape" {
                    self.pending_operator = None;
                    if matches!(self.mode, VimMode::Visual { .. }) {
                        self.mode = VimMode::Normal;
                    }
                    return VimCommand::ExitToNormal;
                }

                if let Some(op) = self.pending_operator.take() {
                    return match (op, key, shift) {
                        ('d', "d", false) => VimCommand::DeleteLine,
                        ('y', "y", false) => VimCommand::YankLine,
                        ('g', "g", false) => VimCommand::MoveDocStart,
                        _ => VimCommand::ConsumePending,
                    };
                }

                match (key, shift) {
                    ("h", false) | ("left", false) => VimCommand::MoveLeft,
                    ("l", false) | ("right", false) => VimCommand::MoveRight,
                    ("k", false) | ("up", false) => VimCommand::MoveUp {
                        cross_block: at_first_line,
                    },
                    ("j", false) | ("down", false) => VimCommand::MoveDown {
                        cross_block: at_last_line,
                    },
                    ("0", false) => VimCommand::MoveLineStart,
                    ("$", _) | ("4", true) => VimCommand::MoveLineEnd,
                    ("w", false) => VimCommand::MoveWordForward,
                    ("b", false) => VimCommand::MoveWordBackward,
                    ("g", false) => {
                        self.pending_operator = Some('g');
                        VimCommand::ConsumePending
                    }
                    ("g", true) | ("G", _) => VimCommand::MoveDocEnd,
                    ("i", false) => {
                        self.mode = VimMode::Insert;
                        VimCommand::EnterInsertBefore
                    }
                    ("a", false) => {
                        self.mode = VimMode::Insert;
                        VimCommand::EnterInsertAfter
                    }
                    ("o", false) => {
                        self.mode = VimMode::Insert;
                        VimCommand::OpenLineBelow
                    }
                    ("o", true) | ("O", _) => {
                        self.mode = VimMode::Insert;
                        VimCommand::OpenLineAbove
                    }
                    ("v", false) => {
                        if matches!(self.mode, VimMode::Visual { .. }) {
                            self.mode = VimMode::Normal;
                            VimCommand::ExitToNormal
                        } else {
                            self.mode = VimMode::Visual {
                                anchor: cursor_offset,
                            };
                            VimCommand::EnterVisual
                        }
                    }
                    ("x", false) => VimCommand::DeleteChar,
                    ("d", false) => {
                        if matches!(self.mode, VimMode::Visual { .. }) {
                            self.mode = VimMode::Normal;
                            VimCommand::DeleteSelection
                        } else {
                            self.pending_operator = Some('d');
                            VimCommand::ConsumePending
                        }
                    }
                    ("y", false) => {
                        if matches!(self.mode, VimMode::Visual { .. }) {
                            self.mode = VimMode::Normal;
                            VimCommand::YankSelection
                        } else {
                            self.pending_operator = Some('y');
                            VimCommand::ConsumePending
                        }
                    }
                    ("p", false) => VimCommand::PasteAfter,
                    ("u", false) => VimCommand::Undo,
                    // Block unmapped editing/printable keys in Normal & Visual mode so they
                    // never leak into the underlying editor buffer.
                    ("backspace", _)
                    | ("delete", _)
                    | ("enter", _)
                    | ("tab", _)
                    | ("space", _) => VimCommand::ConsumePending,
                    (k, _) if k.chars().count() == 1 => VimCommand::ConsumePending,
                    _ => VimCommand::PassThrough,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_yank_and_delete_exit_visual_mode() {
        let mut vim = VimState::new(true);
        assert_eq!(
            vim.handle_key("v", false, false, false, false, false, 2, false, false),
            VimCommand::EnterVisual
        );
        assert_eq!(vim.mode, VimMode::Visual { anchor: 2 });
        assert_eq!(
            vim.handle_key("y", false, false, false, false, false, 5, false, false),
            VimCommand::YankSelection
        );
        assert_eq!(vim.mode, VimMode::Normal);

        assert_eq!(
            vim.handle_key("v", false, false, false, false, false, 1, false, false),
            VimCommand::EnterVisual
        );
        assert_eq!(
            vim.handle_key("d", false, false, false, false, false, 4, false, false),
            VimCommand::DeleteSelection
        );
        assert_eq!(vim.mode, VimMode::Normal);
    }

    #[test]
    fn normal_motions_and_gg_g_work() {
        let mut vim = VimState::new(true);
        assert_eq!(
            vim.handle_key("0", false, false, false, false, false, 3, false, false),
            VimCommand::MoveLineStart
        );
        assert_eq!(
            vim.handle_key("$", true, false, false, false, false, 0, false, false),
            VimCommand::MoveLineEnd
        );
        assert_eq!(
            vim.handle_key("w", false, false, false, false, false, 0, false, false),
            VimCommand::MoveWordForward
        );
        assert_eq!(
            vim.handle_key("b", false, false, false, false, false, 4, false, false),
            VimCommand::MoveWordBackward
        );
        assert_eq!(
            vim.handle_key("g", false, false, false, false, false, 4, false, false),
            VimCommand::ConsumePending
        );
        assert_eq!(vim.pending_operator(), Some('g'));
        assert_eq!(
            vim.handle_key("g", false, false, false, false, false, 4, false, false),
            VimCommand::MoveDocStart
        );
        assert_eq!(vim.pending_operator(), None);
        assert_eq!(
            vim.handle_key("g", true, false, false, false, false, 0, false, false),
            VimCommand::MoveDocEnd
        );
    }

    #[test]
    fn insert_mode_allows_cross_block_up_and_down_at_boundaries() {
        let mut vim = VimState::new(true);
        vim.handle_key("i", false, false, false, false, false, 0, true, false);
        assert_eq!(vim.mode, VimMode::Insert);

        assert_eq!(
            vim.handle_key("up", false, false, false, false, false, 0, true, false),
            VimCommand::MoveUp { cross_block: true }
        );
        assert_eq!(
            vim.handle_key("up", false, false, false, false, false, 5, false, false),
            VimCommand::PassThrough
        );
        assert_eq!(
            vim.handle_key("down", false, false, false, false, false, 5, false, true),
            VimCommand::MoveDown { cross_block: true }
        );
        assert_eq!(
            vim.handle_key("down", false, false, false, false, false, 5, false, false),
            VimCommand::PassThrough
        );
    }
}
