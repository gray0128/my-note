use std::collections::{HashMap, VecDeque};

use gpui_kit::base::Side;
use gpui_kit::component::input::EditorState;
use gpui_kit::{App, AppContext, Entity, SharedString, Subscription, Window};

use crate::corpus::{BlockId, BlockRecord};
use crate::prefs::LineNumberMode;

/// Default upper bound for clean, unfocused `Entity<EditorState>` entries kept warm in LRU.
pub const DEFAULT_EDITOR_LRU_CAPACITY: usize = 16;

/// Skip tree-sitter syntax highlighting above this threshold to keep keystroke latency
/// within a 60 Hz frame budget on 1 MiB blocks.
pub const SYNTAX_HIGHLIGHT_MAX_BYTES: usize = 256 * 1024;

/// Return `true` for code block languages that should display line numbers,
/// and `false` for prose / Markdown / plain text blocks.
pub fn is_code_language(lang: &str) -> bool {
    !matches!(
        lang.trim().to_ascii_lowercase().as_str(),
        "" | "markdown" | "md" | "text" | "txt" | "plain" | "plaintext" | "note"
    )
}

/// Return `true` for languages whose focused `EditorState` enables structural folding.
pub fn supports_source_folding(lang: &str) -> bool {
    let lower = lang.trim().to_ascii_lowercase();
    matches!(lower.as_str(), "markdown" | "md") || is_code_language(&lower)
}

/// Place prose fold chevrons on the right edge when line numbers are off so focusing
/// Markdown keeps `text_origin_x == 0` (0.0px horizontal text shift vs. reading view).
pub fn editor_gutter_side(language: &str, show_line_numbers: bool, enable_folding: bool) -> Side {
    if !is_code_language(language) && !show_line_numbers && enable_folding {
        Side::Right
    } else {
        Side::Left
    }
}

/// Per-block initialization options applied when creating or refreshing a pooled `EditorState`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditorInitOptions {
    pub show_line_numbers: bool,
    pub enable_folding: bool,
    pub initial_folded_lines: Vec<usize>,
}

struct PooledEditor {
    entity: Entity<EditorState>,
    language: &'static str,
    _change_sub: Subscription,
    _observe_sub: Option<Subscription>,
}

/// Two-tier editing state pool required by `.ael/system.k`.
///
/// - Tier 1 (always resident): lightweight `BlockRecord` text snapshots for every block.
/// - Tier 2 (bounded LRU): heavy `Entity<EditorState>` instances retained only for
///   the focused block, dirty blocks, and the most recently edited blocks.
///
/// Off-screen blocks stay lightweight until focused, while focused/dirty/recent blocks
/// retain their full selection and undo history even after scrolling out of the viewport.
pub struct EditorPool {
    capacity: usize,
    entries: HashMap<BlockId, PooledEditor>,
    lru_order: VecDeque<BlockId>,
    total_created: u64,
    total_evicted: u64,
}

impl EditorPool {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: HashMap::new(),
            lru_order: VecDeque::new(),
            total_created: 0,
            total_evicted: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn active_count(&self) -> usize {
        self.entries.len()
    }

    pub fn total_created(&self) -> u64 {
        self.total_created
    }

    pub fn total_evicted(&self) -> u64 {
        self.total_evicted
    }

    pub fn get(&self, id: BlockId) -> Option<&Entity<EditorState>> {
        self.entries.get(&id).map(|e| &e.entity)
    }

    pub fn contains(&self, id: BlockId) -> bool {
        self.entries.contains_key(&id)
    }

    pub fn touch(&mut self, id: BlockId) {
        if self.entries.contains_key(&id) {
            self.lru_order.retain(|existing| *existing != id);
            self.lru_order.push_back(id);
        }
    }

    /// Materialize or retrieve the `Entity<EditorState>` for `block`.
    ///
    /// `register_sub` lets the owning view subscribe to `InputEvent` so edits sync
    /// back into the lightweight `BlockRecord` snapshot and mark the block dirty.
    pub fn ensure_editor<F>(
        &mut self,
        block: &BlockRecord,
        window: &mut Window,
        cx: &mut App,
        register_sub: F,
    ) -> Entity<EditorState>
    where
        F: FnOnce(&Entity<EditorState>, &mut App) -> Subscription,
    {
        self.ensure_editor_with_placeholder(block, "Click to write...", window, cx, register_sub)
    }

    /// Materialize or retrieve the `Entity<EditorState>` for `block` with a localized placeholder.
    pub fn ensure_editor_with_placeholder<F>(
        &mut self,
        block: &BlockRecord,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
        register_sub: F,
    ) -> Entity<EditorState>
    where
        F: FnOnce(&Entity<EditorState>, &mut App) -> Subscription,
    {
        let opts = EditorInitOptions {
            show_line_numbers: is_code_language(block.language),
            enable_folding: supports_source_folding(block.language),
            initial_folded_lines: Vec::new(),
        };
        self.ensure_editor_configured(block, placeholder, opts, window, cx, register_sub, |_, _| None)
    }

    /// Materialize or retrieve the `Entity<EditorState>` for `block` with explicit line-number,
    /// folding, and optional state-observer configuration.
    #[allow(clippy::too_many_arguments)]
    pub fn ensure_editor_configured<F, O>(
        &mut self,
        block: &BlockRecord,
        placeholder: impl Into<SharedString>,
        opts: EditorInitOptions,
        window: &mut Window,
        cx: &mut App,
        register_sub: F,
        register_observe: O,
    ) -> Entity<EditorState>
    where
        F: FnOnce(&Entity<EditorState>, &mut App) -> Subscription,
        O: FnOnce(&Entity<EditorState>, &mut App) -> Option<Subscription>,
    {
        let placeholder: SharedString = placeholder.into();
        let language = block.language;
        let gutter_side = editor_gutter_side(language, opts.show_line_numbers, opts.enable_folding);
        if let Some(existing) = self.entries.get(&block.id) {
            let entity = existing.entity.clone();
            entity.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
                state.set_line_number(opts.show_line_numbers, window, cx);
                state.set_folding(opts.enable_folding, window, cx);
                state.set_gutter_side(gutter_side, cx);
            });
            self.touch(block.id);
            return entity;
        }

        let enable_highlight = block.text.len() <= SYNTAX_HIGHLIGHT_MAX_BYTES;
        let initial_text = block.text.clone();
        let initial_folds = opts.initial_folded_lines;
        let entity = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .soft_wrap(true)
                .line_number(opts.show_line_numbers)
                .folding(opts.enable_folding)
                .gutter_side(gutter_side)
                .searchable(false)
                .scroll_beyond_last_line(Some(0))
                .placeholder(placeholder);
            if enable_highlight {
                state = state.language(language);
            }
            state.set_value(initial_text, window, cx);
            if opts.enable_folding && !initial_folds.is_empty() {
                state.set_initial_folded_lines(initial_folds, cx);
            }
            state
        });
        let sub = register_sub(&entity, cx);
        let obs = register_observe(&entity, cx);
        self.entries.insert(
            block.id,
            PooledEditor {
                entity: entity.clone(),
                language,
                _change_sub: sub,
                _observe_sub: obs,
            },
        );
        self.lru_order.push_back(block.id);
        self.total_created += 1;
        entity
    }

    /// Apply a new global `LineNumberMode` in-place to every warm pooled editor.
    pub fn apply_line_number_mode(&self, mode: LineNumberMode, window: &mut Window, cx: &mut App) {
        for entry in self.entries.values() {
            let show_ln = mode.show_for_language(entry.language);
            let enable_fold = supports_source_folding(entry.language);
            let side = editor_gutter_side(entry.language, show_ln, enable_fold);
            entry.entity.update(cx, |state, cx| {
                state.set_line_number(show_ln, window, cx);
                state.set_gutter_side(side, cx);
            });
        }
    }

    /// Update the placeholder text across all warm pooled editors (e.g. after switching locale).
    pub fn set_all_placeholders(
        &self,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let placeholder: SharedString = placeholder.into();
        for entry in self.entries.values() {
            let p = placeholder.clone();
            entry.entity.update(cx, |state, cx| {
                state.set_placeholder(p, window, cx);
            });
        }
    }

    /// Evict oldest clean, unfocused, non-IME-composing editors until pool size
    /// fits within `capacity` (dirty/focused/composing blocks are pinned).
    pub fn evict_lru(&mut self, focused_id: Option<BlockId>, blocks: &mut [BlockRecord], cx: &App) -> usize {
        self.evict_lru_with(focused_id, cx, |candidate, state| {
            if let Some(block) = blocks.iter_mut().find(|b| b.id == candidate) {
                if block.dirty {
                    return true;
                }
                block.text = state.value().to_string();
            }
            false
        })
    }

    /// Evict oldest unfocused, non-IME-composing editors until pool size fits
    /// within `capacity`, using `should_keep_or_flush(id, &EditorState)` to decide
    /// whether a candidate stays pinned (`true`) or is evicted after flushing (`false`).
    pub fn evict_lru_with<F>(
        &mut self,
        focused_id: Option<BlockId>,
        cx: &App,
        mut should_keep_or_flush: F,
    ) -> usize
    where
        F: FnMut(BlockId, &EditorState) -> bool,
    {
        if self.entries.len() <= self.capacity {
            return 0;
        }
        let mut evicted = 0usize;
        let mut scan_limit = self.lru_order.len();
        while self.entries.len() > self.capacity && scan_limit > 0 {
            scan_limit -= 1;
            let Some(candidate) = self.lru_order.pop_front() else {
                break;
            };
            let is_focused = focused_id == Some(candidate);
            let is_composing = self
                .entries
                .get(&candidate)
                .map(|entry| entry.entity.read(cx).is_composing())
                .unwrap_or(false);

            if is_focused || is_composing {
                self.lru_order.push_back(candidate);
                continue;
            }

            let keep = self
                .entries
                .get(&candidate)
                .map(|entry| should_keep_or_flush(candidate, entry.entity.read(cx)))
                .unwrap_or(false);

            if keep {
                self.lru_order.push_back(candidate);
                continue;
            }

            if self.entries.remove(&candidate).is_some() {
                self.total_evicted += 1;
                evicted += 1;
            }
        }
        evicted
    }

    /// Flush all live editor buffers back to their `BlockRecord` snapshots.
    pub fn sync_all_to_records(&self, blocks: &mut [BlockRecord], cx: &App) {
        for block in blocks.iter_mut() {
            if let Some(entry) = self.entries.get(&block.id) {
                block.text = entry.entity.read(cx).value().to_string();
            }
        }
    }

    /// Scrub and immediately drop a specific `EditorState` entity (used on Vault lock to
    /// destroy protected editors, selection, and undo history without disturbing Tier 1 editors).
    pub fn remove_and_scrub(&mut self, id: BlockId, window: &mut Window, cx: &mut App) -> bool {
        if let Some(removed) = self.entries.remove(&id) {
            removed.entity.update(cx, |state, cx| {
                state.set_value(String::new(), window, cx);
            });
            self.lru_order.retain(|existing| *existing != id);
            self.total_evicted += 1;
            true
        } else {
            false
        }
    }

    /// Audit helper: check whether any pooled `EditorState` still holds `canary`.
    pub fn contains_canary(&self, canary: &str, cx: &App) -> bool {
        self.entries
            .values()
            .any(|e| e.entity.read(cx).value().as_str().contains(canary))
    }

    /// Drop every `EditorState` entity immediately (used on corpus switch or vault lock).
    pub fn clear(&mut self) {
        self.total_evicted += self.entries.len() as u64;
        self.entries.clear();
        self.lru_order.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::{Side, editor_gutter_side, is_code_language, supports_source_folding};

    #[test]
    fn is_code_language_distinguishes_prose_from_code() {
        assert!(!is_code_language("markdown"));
        assert!(!is_code_language("md"));
        assert!(!is_code_language("text"));
        assert!(!is_code_language("plain"));
        assert!(!is_code_language(""));

        assert!(is_code_language("rust"));
        assert!(is_code_language("typescript"));
        assert!(is_code_language("sql"));
        assert!(is_code_language("python"));
        assert!(is_code_language("bash"));
        assert!(is_code_language("go"));
        assert!(is_code_language("html"));
        assert!(is_code_language("css"));
    }

    #[test]
    fn source_folding_and_gutter_side_preserve_prose_alignment() {
        assert!(supports_source_folding("markdown"));
        assert!(supports_source_folding("json"));
        assert!(supports_source_folding("rust"));
        assert!(!supports_source_folding("text"));
        assert!(!supports_source_folding(""));

        assert_eq!(editor_gutter_side("markdown", false, true), Side::Right);
        assert_eq!(editor_gutter_side("markdown", true, true), Side::Left);
        assert_eq!(editor_gutter_side("json", true, true), Side::Left);
        assert_eq!(editor_gutter_side("json", false, true), Side::Left);
    }
}
