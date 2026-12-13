use std::collections::{HashMap, VecDeque};

use gpui_kit::component::input::EditorState;
use gpui_kit::{App, AppContext, Entity, Subscription, Window};

use crate::corpus::{BlockId, BlockRecord};

/// Default upper bound for clean, unfocused `Entity<EditorState>` entries kept warm in LRU.
pub const DEFAULT_EDITOR_LRU_CAPACITY: usize = 16;

/// Skip tree-sitter syntax highlighting above this threshold to keep keystroke latency
/// within a 60 Hz frame budget on 1 MiB blocks.
pub const SYNTAX_HIGHLIGHT_MAX_BYTES: usize = 256 * 1024;

struct PooledEditor {
    entity: Entity<EditorState>,
    _change_sub: Subscription,
}

/// Two-tier editing state pool required by `docs/gpui-desktop.md`.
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
        if let Some(existing) = self.entries.get(&block.id) {
            let entity = existing.entity.clone();
            self.touch(block.id);
            return entity;
        }

        let language = block.language;
        let enable_highlight = block.text.len() <= SYNTAX_HIGHLIGHT_MAX_BYTES;
        let initial_text = block.text.clone();
        let entity = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .soft_wrap(true)
                .line_number(true);
            if enable_highlight {
                state = state.language(language);
            }
            state.set_value(initial_text, window, cx);
            state
        });
        let sub = register_sub(&entity, cx);
        self.entries.insert(
            block.id,
            PooledEditor {
                entity: entity.clone(),
                _change_sub: sub,
            },
        );
        self.lru_order.push_back(block.id);
        self.total_created += 1;
        entity
    }

    /// Evict oldest clean, unfocused, non-IME-composing editors until pool size
    /// fits within `capacity` (dirty/focused/composing blocks are pinned).
    pub fn evict_lru(
        &mut self,
        focused_id: Option<BlockId>,
        blocks: &mut [BlockRecord],
        cx: &App,
    ) -> usize {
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
            let block_index = blocks.iter().position(|b| b.id == candidate);
            let is_dirty = block_index.map(|ix| blocks[ix].dirty).unwrap_or(false);
            let is_composing = self
                .entries
                .get(&candidate)
                .map(|entry| entry.entity.read(cx).is_composing())
                .unwrap_or(false);

            if is_focused || is_dirty || is_composing {
                self.lru_order.push_back(candidate);
                continue;
            }

            if let Some(removed) = self.entries.remove(&candidate) {
                if let Some(ix) = block_index {
                    blocks[ix].text = removed.entity.read(cx).value().to_string();
                }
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
