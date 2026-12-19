use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::component::input::{
    Editor, EditorState, InputEvent, MoveDown, MoveLeft, MoveRight, MoveUp, Position, Redo, Undo,
};
use gpui_kit::component::{VirtualListScrollHandle, v_virtual_list};
use gpui_kit::{
    App, Context, Entity, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels,
    Render, ScrollStrategy, SharedString, Size, StatefulInteractiveElement, Styled, Window, div, px,
    rgb, size,
};

use crate::bench::current_rss_kib;
use crate::corpus::{BlockId, BlockRecord, BlockViewMode, CorpusKind, generate_corpus};
use crate::editor_pool::{DEFAULT_EDITOR_LRU_CAPACITY, EditorPool};
use crate::markdown::{MarkdownSecurityAudit, build_safe_markdown_view};
use crate::mermaid::MermaidTextureCache;
use crate::ui::{ActionTone, UiButton};
use crate::vim::{VimCommand, VimMode, VimState};

/// Stage A GPUI workbench view validating:
/// - two-tier `EditorState` LRU pool inside a virtualized block list
/// - cross-block Up/Down navigation and selection/undo retention
/// - Vim modal adapter strictly mutually exclusive with IME composition
/// - SEC-06 Markdown preview blocking external images + pure-Rust offline Mermaid
pub struct WorkbenchView {
    corpus: CorpusKind,
    blocks: Vec<BlockRecord>,
    focused_block_id: Option<BlockId>,
    editor_pool: EditorPool,
    scroll_handle: VirtualListScrollHandle,
    vim: VimState,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    last_viewport_width: f32,
    last_action_ms: f64,
    last_status_note: SharedString,
}

impl WorkbenchView {
    pub fn new(
        corpus: CorpusKind,
        lru_capacity: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            corpus,
            blocks: Vec::new(),
            focused_block_id: None,
            editor_pool: EditorPool::new(lru_capacity),
            scroll_handle: VirtualListScrollHandle::new(),
            vim: VimState::new(false),
            mermaid_cache: MermaidTextureCache::new(),
            security_audit: MarkdownSecurityAudit::new(),
            last_viewport_width: 1080.0,
            last_action_ms: 0.0,
            last_status_note: SharedString::from("阶段 A 探针就绪"),
        };
        this.load_corpus(corpus, window, cx);
        this
    }

    pub fn with_default_pool(
        corpus: CorpusKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(corpus, DEFAULT_EDITOR_LRU_CAPACITY, window, cx)
    }

    pub fn corpus(&self) -> CorpusKind {
        self.corpus
    }

    pub fn blocks(&self) -> &[BlockRecord] {
        &self.blocks
    }

    pub fn focused_block_id(&self) -> Option<BlockId> {
        self.focused_block_id
    }

    pub fn active_editor_count(&self) -> usize {
        self.editor_pool.active_count()
    }

    pub fn editor_pool_capacity(&self) -> usize {
        self.editor_pool.capacity()
    }

    pub fn has_live_editor(&self, id: BlockId) -> bool {
        self.editor_pool.contains(id)
    }

    pub fn live_editor(&self, id: BlockId) -> Option<Entity<EditorState>> {
        self.editor_pool.get(id).cloned()
    }

    pub fn vim_state(&self) -> &VimState {
        &self.vim
    }

    pub fn set_vim_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.vim.set_enabled(enabled);
        self.last_status_note = SharedString::from(if enabled {
            "Vim 模态已开启（IME 组合期间自动让行）"
        } else {
            "Vim 模态已关闭"
        });
        cx.notify();
    }

    pub fn mermaid_cache(&self) -> &MermaidTextureCache {
        &self.mermaid_cache
    }

    pub fn security_audit(&self) -> &MarkdownSecurityAudit {
        &self.security_audit
    }

    pub fn scroll_handle(&self) -> &VirtualListScrollHandle {
        &self.scroll_handle
    }

    pub fn load_corpus(
        &mut self,
        kind: CorpusKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t0 = Instant::now();
        self.corpus = kind;
        self.editor_pool.clear();
        self.mermaid_cache.evict_all(Some(window), cx);
        self.security_audit.reset();
        self.blocks = generate_corpus(kind);
        self.focused_block_id = None;
        if let Some(first) = self.blocks.first().map(|b| b.id) {
            self.focus_block(first, false, window, cx);
        }
        self.scroll_handle.scroll_to_item(0, ScrollStrategy::Top);
        self.last_action_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.last_status_note = SharedString::from(format!(
            "已加载语料「{}」({} 块，耗时 {:.2} ms)",
            kind.label(),
            self.blocks.len(),
            self.last_action_ms
        ));
        cx.notify();
    }

    pub fn set_all_view_mode(&mut self, mode: BlockViewMode, cx: &mut Context<Self>) {
        if mode != BlockViewMode::Source {
            self.editor_pool.sync_all_to_records(&mut self.blocks, cx);
        }
        for block in &mut self.blocks {
            block.view_mode = mode;
            block.measured_height_px = None;
        }
        self.last_status_note =
            SharedString::from(format!("全部块已切换为「{}」模式", mode.label()));
        cx.notify();
    }

    pub fn cycle_block_view_mode(&mut self, id: BlockId, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor_pool.get(id).cloned() {
            let latest = editor.read(cx).value().to_string();
            if let Some(block) = self.blocks.iter_mut().find(|b| b.id == id) {
                block.text = latest;
            }
        }
        if let Some(block) = self.blocks.iter_mut().find(|b| b.id == id) {
            block.view_mode = block.view_mode.next();
            block.measured_height_px = None;
            self.last_status_note =
                SharedString::from(format!("{id} 切换为「{}」", block.view_mode.label()));
            cx.notify();
        }
    }

    pub fn evict_mermaid_textures(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let dropped = self.mermaid_cache.evict_all(Some(window), cx);
        self.last_status_note =
            SharedString::from(format!("已卸载 {dropped} 张 Mermaid 纹理（模拟锁库释放）"));
        cx.notify();
        dropped
    }

    fn sync_block_from_editor(&mut self, id: BlockId, editor: &Entity<EditorState>, cx: &App) {
        let new_text = editor.read(cx).value().to_string();
        if let Some(b) = self.blocks.iter_mut().find(|b| b.id == id) {
            if b.text != new_text {
                b.text = new_text;
                b.dirty = true;
                b.revision += 1;
                b.measured_height_px = None;
            }
        }
    }

    /// Upgrade a block from lightweight snapshot into a live `Entity<EditorState>` and focus it.
    pub fn focus_block(
        &mut self,
        id: BlockId,
        place_at_end: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorState>> {
        let ix = self.blocks.iter().position(|b| b.id == id)?;
        let was_already_live = self.editor_pool.contains(id);
        let block_snapshot = self.blocks[ix].clone();
        let view_entity = cx.entity().clone();

        let editor = self
            .editor_pool
            .ensure_editor(&block_snapshot, window, cx, |editor_entity, app| {
                let target_id = id;
                let weak_view = view_entity.downgrade();
                app.subscribe(editor_entity, move |editor, event: &InputEvent, app| {
                    if matches!(event, InputEvent::Change) {
                        if editor.read(app).is_composing() {
                            return;
                        }
                        let text_len = editor.read(app).text().len();
                        let eager_copy = text_len <= 64 * 1024;
                        let eager_text = if eager_copy {
                            Some(editor.read(app).value().to_string())
                        } else {
                            None
                        };
                        let _ = weak_view.update(app, |view, cx| {
                            if let Some(b) = view.blocks.iter_mut().find(|b| b.id == target_id) {
                                b.dirty = true;
                                b.revision += 1;
                                b.measured_height_px = None;
                                if let Some(new_text) = eager_text {
                                    b.text = new_text;
                                } else if b.view_mode != BlockViewMode::Source {
                                    b.text = editor.read(cx).value().to_string();
                                }
                            }
                            cx.notify();
                        });
                    }
                })
            });

        self.focused_block_id = Some(id);
        self.editor_pool.touch(id);
        self.editor_pool
            .evict_lru(self.focused_block_id, &mut self.blocks, cx);

        // Preserve existing cursor & selection if the editor stayed warm in the LRU pool.
        editor.update(cx, |state, cx| {
            state.focus(window, cx);
            if place_at_end {
                let len = state.value().len();
                state.set_selected_range(len..len, cx);
            } else if !was_already_live {
                state.set_selected_range(0..0, cx);
            }
        });

        self.scroll_handle
            .scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
        Some(editor)
    }

    /// Navigate from the currently focused block to the previous or next block.
    pub fn focus_adjacent_block(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(current_id) = self.focused_block_id else {
            return false;
        };
        let Some(cur_ix) = self.blocks.iter().position(|b| b.id == current_id) else {
            return false;
        };
        let target_ix = cur_ix as isize + delta;
        if target_ix < 0 || (target_ix as usize) >= self.blocks.len() {
            return false;
        }
        let target_id = self.blocks[target_ix as usize].id;
        // Moving up enters the end of the previous block; moving down enters the start of the next.
        let place_at_end = delta < 0;
        self.focus_block(target_id, place_at_end, window, cx);
        if let Some(editor) = self.editor_pool.get(target_id).cloned() {
            editor.update(cx, |state, cx| {
                let offset = if place_at_end {
                    state.value().len()
                } else {
                    0
                };
                state.set_selected_range(offset..offset, cx);
            });
        }
        true
    }

    /// Execute a single key event through cross-block navigation and the Vim modal adapter.
    ///
    /// Returns `true` when the keystroke was consumed and should not propagate to the text input.
    pub fn handle_key_event(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(focused_id) = self.focused_block_id else {
            return false;
        };
        let Some(editor) = self.editor_pool.get(focused_id).cloned() else {
            return false;
        };

        let (is_composing, cursor_offset, at_first_line, at_last_line) = {
            let state = editor.read(cx);
            let value = state.value();
            let pos = state.cursor_position();
            let total_lines = value.split('\n').count().max(1);
            (
                state.is_composing(),
                state.cursor(),
                pos.line == 0,
                (pos.line as usize + 1) >= total_lines,
            )
        };

        // Hard invariant from .ael/system.k:
        // Never intercept block-level or Vim shortcuts during active IME composition.
        if is_composing {
            return false;
        }

        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;

        // Cross-block Up/Down navigation at the first/last line (non-Vim or Insert mode).
        if !mods.control && !mods.platform && !mods.alt && !mods.shift {
            if key == "up" && at_first_line && !self.vim.enabled {
                return self.focus_adjacent_block(-1, window, cx);
            }
            if key == "down" && at_last_line && !self.vim.enabled {
                return self.focus_adjacent_block(1, window, cx);
            }
        }

        let cmd = self.vim.handle_key(
            key,
            mods.shift,
            mods.control,
            mods.platform,
            mods.alt,
            is_composing,
            cursor_offset,
            at_first_line,
            at_last_line,
        );

        match cmd {
            VimCommand::PassThrough => false,
            VimCommand::ConsumePending => {
                cx.notify();
                true
            }
            VimCommand::MoveLeft => {
                window.dispatch_action(Box::new(MoveLeft), cx);
                self.sync_visual_selection(&editor, cx);
                true
            }
            VimCommand::MoveRight => {
                window.dispatch_action(Box::new(MoveRight), cx);
                self.sync_visual_selection(&editor, cx);
                true
            }
            VimCommand::MoveUp { cross_block } => {
                if cross_block {
                    self.focus_adjacent_block(-1, window, cx);
                } else {
                    window.dispatch_action(Box::new(MoveUp), cx);
                    self.sync_visual_selection(&editor, cx);
                }
                true
            }
            VimCommand::MoveDown { cross_block } => {
                if cross_block {
                    self.focus_adjacent_block(1, window, cx);
                } else {
                    window.dispatch_action(Box::new(MoveDown), cx);
                    self.sync_visual_selection(&editor, cx);
                }
                true
            }
            VimCommand::MoveLineStart => {
                editor.update(cx, |state, cx| {
                    let text = state.value().to_string();
                    let (start, _) = current_line_bounds(&text, state.cursor());
                    state.set_selected_range(start..start, cx);
                });
                self.sync_visual_selection(&editor, cx);
                true
            }
            VimCommand::MoveLineEnd => {
                editor.update(cx, |state, cx| {
                    let text = state.value().to_string();
                    let (_, end) = current_line_bounds(&text, state.cursor());
                    state.set_selected_range(end..end, cx);
                });
                self.sync_visual_selection(&editor, cx);
                true
            }
            VimCommand::MoveWordForward => {
                editor.update(cx, |state, cx| {
                    let text = state.value().to_string();
                    let next = next_word_start(&text, state.cursor());
                    state.set_selected_range(next..next, cx);
                });
                self.sync_visual_selection(&editor, cx);
                true
            }
            VimCommand::MoveWordBackward => {
                editor.update(cx, |state, cx| {
                    let text = state.value().to_string();
                    let prev = prev_word_start(&text, state.cursor());
                    state.set_selected_range(prev..prev, cx);
                });
                self.sync_visual_selection(&editor, cx);
                true
            }
            VimCommand::MoveDocStart => {
                editor.update(cx, |state, cx| {
                    state.set_selected_range(0..0, cx);
                });
                self.sync_visual_selection(&editor, cx);
                true
            }
            VimCommand::MoveDocEnd => {
                editor.update(cx, |state, cx| {
                    let len = state.value().len();
                    state.set_selected_range(len..len, cx);
                });
                self.sync_visual_selection(&editor, cx);
                true
            }
            VimCommand::EnterInsertBefore => {
                cx.notify();
                true
            }
            VimCommand::EnterInsertAfter => {
                editor.update(cx, |state, cx| {
                    let text = state.value();
                    let cur = state.cursor();
                    if cur < text.len() {
                        let next = next_char_boundary(text.as_ref(), cur);
                        state.set_selected_range(next..next, cx);
                    }
                });
                cx.notify();
                true
            }
            VimCommand::OpenLineBelow => {
                editor.update(cx, |state, cx| {
                    let text = state.value().to_string();
                    let line_end = current_line_bounds(&text, state.cursor()).1;
                    state.set_selected_range(line_end..line_end, cx);
                    state.insert("\n", window, cx);
                });
                self.sync_block_from_editor(focused_id, &editor, cx);
                cx.notify();
                true
            }
            VimCommand::OpenLineAbove => {
                editor.update(cx, |state, cx| {
                    let text = state.value().to_string();
                    let line_start = current_line_bounds(&text, state.cursor()).0;
                    state.set_selected_range(line_start..line_start, cx);
                    state.insert("\n", window, cx);
                    state.set_selected_range(line_start..line_start, cx);
                });
                self.sync_block_from_editor(focused_id, &editor, cx);
                cx.notify();
                true
            }
            VimCommand::EnterVisual => {
                self.sync_visual_selection(&editor, cx);
                cx.notify();
                true
            }
            VimCommand::ExitToNormal => {
                editor.update(cx, |state, cx| {
                    let cur = state.cursor();
                    state.set_selected_range(cur..cur, cx);
                });
                cx.notify();
                true
            }
            VimCommand::DeleteChar => {
                editor.update(cx, |state, cx| {
                    let sel = state.selected_range();
                    if sel.start != sel.end {
                        state.replace("", window, cx);
                    } else {
                        let text = state.value().to_string();
                        let cur = state.cursor();
                        if cur < text.len() {
                            let next = next_char_boundary(&text, cur);
                            state.set_selected_range(cur..next, cx);
                            state.replace("", window, cx);
                        }
                    }
                });
                self.sync_block_from_editor(focused_id, &editor, cx);
                true
            }
            VimCommand::DeleteLine => {
                let mut yanked = String::new();
                editor.update(cx, |state, cx| {
                    let text = state.value().to_string();
                    let (start, end_incl) = current_line_bounds_with_newline(&text, state.cursor());
                    yanked = text[start..end_incl].to_string();
                    state.set_selected_range(start..end_incl, cx);
                    state.replace("", window, cx);
                });
                self.vim.yank_register = yanked;
                self.sync_block_from_editor(focused_id, &editor, cx);
                cx.notify();
                true
            }
            VimCommand::DeleteSelection => {
                let mut yanked = String::new();
                editor.update(cx, |state, cx| {
                    let sel = state.selected_range();
                    let text = state.value().to_string();
                    if sel.start != sel.end {
                        yanked = text[sel.start..sel.end].to_string();
                        state.replace("", window, cx);
                    } else {
                        let cur = state.cursor();
                        if cur < text.len() {
                            let next = next_char_boundary(&text, cur);
                            yanked = text[cur..next].to_string();
                            state.set_selected_range(cur..next, cx);
                            state.replace("", window, cx);
                        }
                    }
                });
                self.vim.yank_register = yanked;
                self.sync_block_from_editor(focused_id, &editor, cx);
                cx.notify();
                true
            }
            VimCommand::YankLine => {
                let text = editor.read(cx).value().to_string();
                let (start, end_incl) =
                    current_line_bounds_with_newline(&text, editor.read(cx).cursor());
                self.vim.yank_register = text[start..end_incl].to_string();
                self.last_status_note =
                    SharedString::from(format!("已复制当前行 ({} B)", self.vim.yank_register.len()));
                cx.notify();
                true
            }
            VimCommand::YankSelection => {
                let mut yanked = String::new();
                editor.update(cx, |state, cx| {
                    let sel = state.selected_range();
                    let text = state.value().to_string();
                    if sel.start != sel.end {
                        yanked = text[sel.start..sel.end].to_string();
                        state.set_selected_range(sel.start..sel.start, cx);
                    } else {
                        let cur = state.cursor();
                        if cur < text.len() {
                            let next = next_char_boundary(&text, cur);
                            yanked = text[cur..next].to_string();
                        }
                        state.set_selected_range(cur..cur, cx);
                    }
                });
                self.vim.yank_register = yanked;
                self.last_status_note =
                    SharedString::from(format!("已复制选区 ({} B)", self.vim.yank_register.len()));
                cx.notify();
                true
            }
            VimCommand::PasteAfter => {
                if !self.vim.yank_register.is_empty() {
                    let payload = self.vim.yank_register.clone();
                    editor.update(cx, |state, cx| {
                        let text = state.value().to_string();
                        let (_, line_end) = current_line_bounds(&text, state.cursor());
                        state.set_selected_range(line_end..line_end, cx);
                        let to_insert = if payload.ends_with('\n') {
                            format!("\n{}", payload.trim_end_matches('\n'))
                        } else {
                            payload
                        };
                        state.insert(&to_insert, window, cx);
                    });
                    self.sync_block_from_editor(focused_id, &editor, cx);
                }
                true
            }
            VimCommand::Undo => {
                window.dispatch_action(Box::new(Undo), cx);
                true
            }
            VimCommand::Redo => {
                window.dispatch_action(Box::new(Redo), cx);
                true
            }
        }
    }

    fn sync_visual_selection(&self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        if let VimMode::Visual { anchor } = self.vim.mode {
            editor.update(cx, |state, cx| {
                let cur = state.cursor();
                let (start, end) = if cur >= anchor {
                    (anchor, cur)
                } else {
                    (cur, anchor)
                };
                state.set_selected_range(start..end, cx);
            });
        }
    }

    fn render_block_cards(
        &mut self,
        visible_range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui_kit::AnyElement> {
        let mut cards = Vec::with_capacity(visible_range.len());
        for ix in visible_range {
            let Some(block) = self.blocks.get(ix) else {
                continue;
            };
            let id = block.id;
            let is_focused = self.focused_block_id == Some(id);
            let live_editor = self.editor_pool.get(id).cloned();
            let height_px = block.estimated_height_px(self.last_viewport_width);
            let card_bg = if is_focused {
                rgb(0xffffff)
            } else {
                rgb(0xf8fafc)
            };
            let border_col = if is_focused {
                rgb(0x2563eb)
            } else {
                rgb(0xe2e8f0)
            };

            let status_badge = if block.dirty {
                "已修改 · 驻留"
            } else if live_editor.is_some() {
                "LRU 驻留"
            } else {
                "轻量快照"
            };

            let header = div()
                .flex()
                .items_center()
                .justify_between()
                .px_3()
                .py_1()
                .border_b_1()
                .border_color(rgb(0xe2e8f0))
                .bg(rgb(0xf1f5f9))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(rgb(0x334155))
                        .child(format!("{id}"))
                        .child(format!("· {}", block.language))
                        .child(format!("· {status_badge}")),
                )
                .child(
                    div().flex().items_center().gap_1().child(
                        UiButton::new(("mode-btn", id.0))
                            .ghost()
                            .compact()
                            .label(block.view_mode.label())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cycle_block_view_mode(id, cx);
                            })),
                    ),
                );

            let body_height = (height_px - 46.0).max(64.0);
            let body = match block.view_mode {
                BlockViewMode::Source => self.render_source_pane(block, live_editor, body_height, cx),
                BlockViewMode::Preview => {
                    self.render_preview_pane(block, body_height, "preview")
                }
                BlockViewMode::Split => div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .h(px(body_height))
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .child(self.render_source_pane(block, live_editor, body_height, cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .border_l_1()
                            .border_color(rgb(0xe2e8f0))
                            .pl_2()
                            .overflow_hidden()
                            .child(self.render_preview_pane(block, body_height, "split-preview")),
                    )
                    .into_any_element(),
            };

            let card = div()
                .id(("block-card", id.0))
                .w_full()
                .h(px(height_px))
                .pb_2()
                .child(
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .flex_col()
                        .rounded(px(8.0))
                        .bg(card_bg)
                        .border_1()
                        .border_color(border_col)
                        .overflow_hidden()
                        .child(header)
                        .child(body),
                );
            cards.push(card.into_any_element());
        }
        cards
    }

    fn render_source_pane(
        &self,
        block: &BlockRecord,
        live_editor: Option<Entity<EditorState>>,
        body_height: f32,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let id = block.id;
        if let Some(editor_state) = live_editor {
            div()
                .id(("editor-host", id.0))
                .w_full()
                .h(px(body_height))
                .p_1()
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        if this.focused_block_id != Some(id) {
                            this.focus_block(id, false, window, cx);
                        }
                    }),
                )
                .child(
                    Editor::new(&editor_state)
                        .bordered(false)
                        .h(px((body_height - 8.0).max(48.0)))
                        .aria_label(format!("block-editor-{id}")),
                )
                .into_any_element()
        } else {
            // Tier 1 lightweight text rendering for clean, unfocused blocks.
            let preview_excerpt = truncate_lightweight_preview(&block.text, 640);
            div()
                .id(("lightweight-block", id.0))
                .w_full()
                .h(px(body_height))
                .p_3()
                .overflow_hidden()
                .cursor_text()
                .text_sm()
                .text_color(rgb(0x1e293b))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_block(id, false, window, cx);
                }))
                .child(if preview_excerpt.is_empty() {
                    SharedString::from("点击此处升级为可编辑块...")
                } else {
                    SharedString::from(preview_excerpt)
                })
                .into_any_element()
        }
    }

    fn render_preview_pane(
        &self,
        block: &BlockRecord,
        body_height: f32,
        prefix: &'static str,
    ) -> gpui_kit::AnyElement {
        let md_view = build_safe_markdown_view(
            (prefix, block.id.0),
            block.text.clone(),
            self.mermaid_cache.clone(),
            self.security_audit.clone(),
        )
        .scrollable(true);

        div()
            .w_full()
            .h(px(body_height))
            .p_3()
            .overflow_hidden()
            .child(md_view)
            .into_any_element()
    }
}

impl Render for WorkbenchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_w = f32::from(window.viewport_size().width).max(640.0);
        self.last_viewport_width = viewport_w;

        let item_sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            self.blocks
                .iter()
                .map(|b| size(px(viewport_w - 32.0), px(b.estimated_height_px(viewport_w))))
                .collect(),
        );

        let tex_stats = self.mermaid_cache.stats();
        let rss_label = current_rss_kib()
            .map(|kib| format!("RSS {:.1} MiB", kib as f64 / 1024.0))
            .unwrap_or_else(|| "RSS n/a".to_string());
        let vim_badge = if self.vim.enabled {
            format!("Vim: {}", self.vim.mode.label())
        } else {
            "Vim: 关".to_string()
        };

        let toolbar = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .px_4()
            .py_2()
            .bg(rgb(0xf8fafc))
            .border_b_1()
            .border_color(rgb(0xe2e8f0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(rgb(0x0f172a))
                            .child("my-note GPUI 阶段 A 探针"),
                    )
                    .children(CorpusKind::ALL.into_iter().map(|kind| {
                        let active = self.corpus == kind;
                        UiButton::new(("corpus", kind as usize))
                            .tone(if active {
                                ActionTone::Primary
                            } else {
                                ActionTone::Ghost
                            })
                            .compact()
                            .label(kind.label())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.load_corpus(kind, window, cx);
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        UiButton::new("mode-all-source")
                            .ghost()
                            .compact()
                            .label("全源码")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_all_view_mode(BlockViewMode::Source, cx);
                            })),
                    )
                    .child(
                        UiButton::new("mode-all-preview")
                            .ghost()
                            .compact()
                            .label("全预览")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_all_view_mode(BlockViewMode::Preview, cx);
                            })),
                    )
                    .child(
                        UiButton::new("toggle-vim")
                            .ghost()
                            .compact()
                            .label(vim_badge)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !this.vim.enabled;
                                this.set_vim_enabled(next, cx);
                            })),
                    )
                    .child(
                        UiButton::new("evict-mermaid")
                            .ghost()
                            .compact()
                            .label(format!("卸载纹理 ({})", tex_stats.entry_count))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.evict_mermaid_textures(window, cx);
                            })),
                    ),
            );

        let status_bar = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px_4()
            .py_1()
            .bg(rgb(0xf1f5f9))
            .border_t_1()
            .border_color(rgb(0xe2e8f0))
            .text_xs()
            .text_color(rgb(0x475569))
            .child(self.last_status_note.clone())
            .child(format!(
                "块数 {} | 活跃 EditorState {}/{} (累计建 {} 驱逐 {}) | 拦截外链 {} | Mermaid 纹理 {} ({:.1} KiB) | {}",
                self.blocks.len(),
                self.editor_pool.active_count(),
                self.editor_pool.capacity(),
                self.editor_pool.total_created(),
                self.editor_pool.total_evicted(),
                self.security_audit.blocked_external_images(),
                tex_stats.entry_count,
                tex_stats.total_pixel_bytes as f64 / 1024.0,
                rss_label
            ));

        let list = v_virtual_list(
            cx.entity().clone(),
            "stage-a-block-list",
            item_sizes,
            |this, range, window, cx| this.render_block_cards(range, window, cx),
        )
        .track_scroll(&self.scroll_handle)
        .flex_1()
        .w_full()
        .px_4()
        .py_3();

        div()
            .id("stage-a-workbench-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xffffff))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.handle_key_event(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(toolbar)
            .child(list)
            .child(status_bar)
    }
}

fn next_char_boundary(text: &str, byte_idx: usize) -> usize {
    if byte_idx >= text.len() {
        return text.len();
    }
    let mut next = byte_idx + 1;
    while next < text.len() && !text.is_char_boundary(next) {
        next += 1;
    }
    next
}

fn is_vim_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn next_word_start(text: &str, cursor: usize) -> usize {
    let mut idx = cursor.min(text.len());
    while !text.is_char_boundary(idx) && idx < text.len() {
        idx += 1;
    }
    let mut chars = text[idx..].char_indices().peekable();
    let Some(&(_, first)) = chars.peek() else {
        return text.len();
    };
    if !first.is_whitespace() {
        let first_word = is_vim_word_char(first);
        while let Some(&(rel, ch)) = chars.peek() {
            if ch.is_whitespace() || is_vim_word_char(ch) != first_word {
                idx += rel;
                break;
            }
            chars.next();
            if chars.peek().is_none() {
                return text.len();
            }
        }
    }
    for (rel, ch) in text[idx..].char_indices() {
        if !ch.is_whitespace() {
            return idx + rel;
        }
    }
    text.len()
}

fn prev_word_start(text: &str, cursor: usize) -> usize {
    let mut idx = cursor.min(text.len());
    while !text.is_char_boundary(idx) && idx > 0 {
        idx -= 1;
    }
    let mut rev = text[..idx].char_indices().rev().peekable();
    while let Some(&(_, ch)) = rev.peek() {
        if ch.is_whitespace() {
            rev.next();
        } else {
            break;
        }
    }
    let Some(&(_, last)) = rev.peek() else {
        return 0;
    };
    let target_word = is_vim_word_char(last);
    let mut start = 0;
    while let Some(&(pos, ch)) = rev.peek() {
        if ch.is_whitespace() || is_vim_word_char(ch) != target_word {
            break;
        }
        start = pos;
        rev.next();
    }
    start
}

fn current_line_bounds(text: &str, cursor: usize) -> (usize, usize) {
    let clamped = cursor.min(text.len());
    let start = text[..clamped].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = text[clamped..]
        .find('\n')
        .map(|rel| clamped + rel)
        .unwrap_or(text.len());
    (start, end)
}

fn current_line_bounds_with_newline(text: &str, cursor: usize) -> (usize, usize) {
    let (start, end) = current_line_bounds(text, cursor);
    if end < text.len() && text.as_bytes()[end] == b'\n' {
        (start, end + 1)
    } else if start > 0 && end == text.len() {
        (start - 1, end)
    } else {
        (start, end)
    }
}

fn truncate_lightweight_preview(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push_str(" ...");
            break;
        }
        out.push(ch);
    }
    out
}

/// Helper to read line/column from `EditorState` for tests and diagnostics.
pub fn editor_cursor_position(editor: &Entity<EditorState>, cx: &App) -> Position {
    editor.read(cx).cursor_position()
}
