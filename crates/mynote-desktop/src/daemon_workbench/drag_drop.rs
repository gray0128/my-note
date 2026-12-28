//! Block drag-to-reorder and drag-to-move-to-notebook domain logic and GPUI rendering helpers.
//!
//! All hit-testing uses `frame_gen`-stamped bounds so GPUI `VirtualList::measure_item(0..1)`
//! probes never corrupt active drop targets. Drop targets resolve through a single coordinator
//! (`on_drag_move` / `on_drop` on `root_shell`) to avoid GPUI 0.3's `can_drop` consumption bug.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, Context, DragMoveEvent, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, point, px,
};

use crate::i18n::t;
use crate::markdown_sections::extract_block_summary_line;
use crate::prefs::Locale;
use crate::sync_engine::BlockSyncEntry;
use crate::theme::EditorialPalette;
use crate::typography::{SIZE_MICRO, SIZE_UI};
use crate::ui::{R_CTRL_SM, R_POPOVER, shadow_popover};

use super::{BgCommand, DaemonWorkbenchView, lang_display_name};

const DRAG_EDGE_SCROLL_ZONE_PX: f32 = 48.0;
const DRAG_EDGE_SCROLL_STEP_PX: f32 = 12.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DraggedBlock {
    pub block_id: String,
    pub source_buffer_id: String,
    pub lang: String,
    pub is_locked: bool,
    pub preview_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockDropTarget {
    BeforeBlock(String),
    AfterBlock(String),
    IntoBuffer { buffer_id: String, buffer_name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBlockMove {
    pub block_id: String,
    pub target_buffer_id: Option<String>,
    pub after_id: Option<String>,
    pub before_id: Option<String>,
}

pub(super) struct BlockDragState {
    pub(super) active_block_id: Option<String>,
    pub(super) active_target: Option<BlockDropTarget>,
    pub(super) frame_gen: u64,
    pub(super) card_bounds: Rc<RefCell<HashMap<String, (u64, Bounds<Pixels>)>>>,
    pub(super) sidebar_bounds: Rc<RefCell<Option<(u64, Bounds<Pixels>)>>>,
    pub(super) sidebar_row_bounds: Rc<RefCell<HashMap<String, (u64, Bounds<Pixels>)>>>,
}

impl BlockDragState {
    pub(super) fn new() -> Self {
        Self {
            active_block_id: None,
            active_target: None,
            frame_gen: 1,
            card_bounds: Rc::new(RefCell::new(HashMap::new())),
            sidebar_bounds: Rc::new(RefCell::new(None)),
            sidebar_row_bounds: Rc::new(RefCell::new(HashMap::new())),
        }
    }

    pub(super) fn clear_active(&mut self) {
        self.active_block_id = None;
        self.active_target = None;
    }

    pub(super) fn clear_for_buffer_switch(&mut self) {
        self.clear_active();
        self.card_bounds.borrow_mut().clear();
    }
}

/// Build the single-line preview label shown on a floating drag ghost card.
///
/// SECURITY (`SEC-03`): Locked Tier 2 blocks NEVER read `entry.draft_text`; only
/// `effective_public_hint()` or the localized locked label may be shown.
pub fn build_drag_preview_label(entry: &BlockSyncEntry, locale: Locale) -> String {
    let s = t(locale);
    if entry.is_locked() {
        return entry
            .effective_public_hint()
            .unwrap_or(s.vault_badge_locked)
            .chars()
            .take(48)
            .collect();
    }
    let raw = extract_block_summary_line(&entry.draft_text, &entry.confirmed.lang);
    if raw.is_empty() {
        s.block_empty_summary.to_string()
    } else {
        raw.chars().take(48).collect()
    }
}

/// Validate a proposed drop target against the source block and notebook order.
/// Returns `None` for self-drops, adjacent no-op slots, or drops into the same notebook.
pub fn resolve_block_drop(
    ordered_ids: &[String],
    source_block_id: &str,
    source_buffer_id: &str,
    target: &BlockDropTarget,
) -> Option<ResolvedBlockMove> {
    match target {
        BlockDropTarget::IntoBuffer { buffer_id, .. } => {
            if buffer_id == source_buffer_id {
                return None;
            }
            Some(ResolvedBlockMove {
                block_id: source_block_id.to_string(),
                target_buffer_id: Some(buffer_id.clone()),
                after_id: None,
                before_id: None,
            })
        }
        BlockDropTarget::BeforeBlock(anchor_id) => {
            if anchor_id == source_block_id {
                return None;
            }
            let src_idx = ordered_ids.iter().position(|id| id == source_block_id);
            let anchor_idx = ordered_ids.iter().position(|id| id == anchor_id)?;
            if let Some(si) = src_idx
                && si + 1 == anchor_idx
            {
                return None;
            }
            Some(ResolvedBlockMove {
                block_id: source_block_id.to_string(),
                target_buffer_id: None,
                after_id: None,
                before_id: Some(anchor_id.clone()),
            })
        }
        BlockDropTarget::AfterBlock(anchor_id) => {
            if anchor_id == source_block_id {
                return None;
            }
            let src_idx = ordered_ids.iter().position(|id| id == source_block_id);
            let anchor_idx = ordered_ids.iter().position(|id| id == anchor_id)?;
            if let Some(si) = src_idx
                && anchor_idx + 1 == si
            {
                return None;
            }
            Some(ResolvedBlockMove {
                block_id: source_block_id.to_string(),
                target_buffer_id: None,
                after_id: Some(anchor_id.clone()),
                before_id: None,
            })
        }
    }
}

/// Pure hit-testing for block drag targets using `frame_gen`-stamped bounds.
#[allow(clippy::too_many_arguments)]
pub fn hit_test_drag_target(
    cursor_x: f32,
    cursor_y: f32,
    frame_gen: u64,
    source_block_id: &str,
    source_buffer_id: &str,
    ordered_ids: &[String],
    buffers: &[(String, String)],
    sidebar_bounds: Option<(u64, Bounds<Pixels>)>,
    sidebar_row_bounds: &HashMap<String, (u64, Bounds<Pixels>)>,
    stream_bounds: Option<Bounds<Pixels>>,
    card_bounds: &HashMap<String, (u64, Bounds<Pixels>)>,
) -> Option<BlockDropTarget> {
    let pt = point(px(cursor_x), px(cursor_y));

    if let Some((sb_gen, sb)) = sidebar_bounds
        && sb_gen == frame_gen
        && sb.contains(&pt)
    {
        for (buf_id, buf_name) in buffers {
            if let Some(&(row_gen, row_b)) = sidebar_row_bounds.get(buf_id)
                && row_gen == frame_gen
                && row_b.contains(&pt)
            {
                let cand = BlockDropTarget::IntoBuffer {
                    buffer_id: buf_id.clone(),
                    buffer_name: buf_name.clone(),
                };
                return resolve_block_drop(ordered_ids, source_block_id, source_buffer_id, &cand)
                    .map(|_| cand);
            }
        }
        return None;
    }

    let sb = stream_bounds?;
    if !sb.contains(&pt) || ordered_ids.is_empty() {
        return None;
    }

    let mut visible: Vec<(&str, f32, f32)> = ordered_ids
        .iter()
        .filter_map(|id| {
            let &(g, b) = card_bounds.get(id)?;
            if g == frame_gen && b.size.height > px(0.0) {
                Some((id.as_str(), f32::from(b.top()), f32::from(b.bottom())))
            } else {
                None
            }
        })
        .collect();
    if visible.is_empty() {
        return None;
    }
    visible.sort_by(|a, b| a.1.total_cmp(&b.1));

    let raw_target = if cursor_y < visible[0].1 {
        BlockDropTarget::BeforeBlock(visible[0].0.to_string())
    } else if cursor_y > visible[visible.len() - 1].2 {
        BlockDropTarget::AfterBlock(ordered_ids[ordered_ids.len() - 1].clone())
    } else {
        let mut found = None;
        for (idx, &(id, top, bottom)) in visible.iter().enumerate() {
            if cursor_y >= top && cursor_y <= bottom {
                let mid = (top + bottom) * 0.5;
                found = Some(if cursor_y < mid {
                    BlockDropTarget::BeforeBlock(id.to_string())
                } else {
                    BlockDropTarget::AfterBlock(id.to_string())
                });
                break;
            }
            if let Some(&(next_id, next_top, _)) = visible.get(idx + 1)
                && cursor_y > bottom
                && cursor_y < next_top
            {
                let gap_mid = (bottom + next_top) * 0.5;
                found = Some(if cursor_y < gap_mid {
                    BlockDropTarget::AfterBlock(id.to_string())
                } else {
                    BlockDropTarget::BeforeBlock(next_id.to_string())
                });
                break;
            }
        }
        found?
    };

    resolve_block_drop(ordered_ids, source_block_id, source_buffer_id, &raw_target).map(|_| raw_target)
}

/// Compute vertical auto-scroll offset delta when dragging near the top or bottom edge of the stream.
pub fn compute_drag_edge_scroll_delta(cursor_y: f32, stream_top: f32, stream_bottom: f32) -> Option<f32> {
    if stream_bottom <= stream_top {
        return None;
    }
    if cursor_y >= stream_top && cursor_y < stream_top + DRAG_EDGE_SCROLL_ZONE_PX {
        Some(DRAG_EDGE_SCROLL_STEP_PX)
    } else if cursor_y <= stream_bottom && cursor_y > stream_bottom - DRAG_EDGE_SCROLL_ZONE_PX {
        Some(-DRAG_EDGE_SCROLL_STEP_PX)
    } else {
        None
    }
}

pub(super) struct BlockDragPreview {
    dragged: DraggedBlock,
}

impl BlockDragPreview {
    pub(super) fn new(dragged: DraggedBlock) -> Self {
        Self { dragged }
    }
}

impl Render for BlockDragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let is_locked = self.dragged.is_locked;
        div()
            .w(px(268.0))
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(R_POPOVER))
            .bg(if is_locked { pal.vault_card_bg } else { pal.bg_card })
            .border_1()
            .border_color(if is_locked {
                pal.vault_border
            } else {
                pal.border_focus
            })
            .shadow(shadow_popover(&pal))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                Icon::new(if is_locked {
                    IconName::Lock
                } else {
                    IconName::GripVertical
                })
                .with_size(px(14.0))
                .text_color(if is_locked { pal.amber } else { pal.accent }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(SIZE_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text)
                    .child(self.dragged.preview_label.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(pal.bg_inset)
                    .text_size(px(SIZE_MICRO))
                    .text_color(pal.text_muted)
                    .child(lang_display_name(&self.dragged.lang)),
            )
    }
}

pub(super) fn render_drop_insertion_line(at_top: bool, pal: &EditorialPalette) -> AnyElement {
    div()
        .absolute()
        .left(px(0.0))
        .right(px(0.0))
        .when(at_top, |el| el.top(px(-1.0)))
        .when(!at_top, |el| el.bottom(px(-1.0)))
        .h(px(2.0))
        .bg(pal.accent)
        .rounded(px(1.0))
        .child(
            div()
                .absolute()
                .left(px(-3.0))
                .top(px(-2.0))
                .w(px(6.0))
                .h(px(6.0))
                .rounded(px(999.0))
                .bg(pal.accent),
        )
        .into_any_element()
}

impl DaemonWorkbenchView {
    pub(super) fn make_dragged_block(&self, entry: &BlockSyncEntry) -> DraggedBlock {
        DraggedBlock {
            block_id: entry.confirmed.id.clone(),
            source_buffer_id: entry.confirmed.buffer_id.clone(),
            lang: entry.confirmed.lang.clone(),
            is_locked: entry.is_locked(),
            preview_label: build_drag_preview_label(entry, self.prefs.locale),
        }
    }

    pub(super) fn render_card_drag_handle(
        &self,
        lid: u64,
        dragged: DraggedBlock,
        row_group: SharedString,
        is_focused: bool,
        pal: &EditorialPalette,
    ) -> AnyElement {
        let is_dragging_self = self.drag.active_block_id.as_deref() == Some(dragged.block_id.as_str());
        let bid_debug = dragged.block_id.clone();
        let tip = SharedString::from(t(self.prefs.locale).block_drag_handle_tooltip);
        div()
            .id(("blk-drag-handle", lid))
            .debug_selector(move || format!("blk-drag-handle:{bid_debug}"))
            .absolute()
            .left(px(-23.0))
            .top(px(8.0))
            .w(px(20.0))
            .h(px(28.0))
            .rounded(px(R_CTRL_SM))
            .flex()
            .items_center()
            .justify_center()
            .cursor_grab()
            .active(|a| a.cursor_grabbing())
            .opacity(if is_focused || is_dragging_self { 0.7 } else { 0.0 })
            .group_hover(row_group, |s| s.opacity(1.0))
            .hover(|h| h.bg(pal.bg_hover))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_drag(dragged, |d, _, _, cx| {
                cx.new(|_| BlockDragPreview::new(d.clone()))
            })
            .child(
                Icon::new(IconName::GripVertical)
                    .with_size(px(14.0))
                    .text_color(pal.text_muted),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn wrap_stream_card_shell(
        &self,
        lid: u64,
        block_id: &str,
        height_px: f32,
        is_focused: bool,
        dragged: DraggedBlock,
        center_vertical: bool,
        inner_card: AnyElement,
        pal: &EditorialPalette,
    ) -> AnyElement {
        let row_group = SharedString::from(format!("blk-row-grp-{lid}"));
        let is_dragging_self = self.drag.active_block_id.as_deref() == Some(block_id);
        let show_drop_before = matches!(
            &self.drag.active_target,
            Some(BlockDropTarget::BeforeBlock(id)) if id == block_id
        );
        let show_drop_after = matches!(
            &self.drag.active_target,
            Some(BlockDropTarget::AfterBlock(id)) if id == block_id
        );
        let drag_frame_gen = self.drag.frame_gen;
        let drag_card_bounds = self.drag.card_bounds.clone();
        let bid_measure = block_id.to_string();
        let bid_dbg = block_id.to_string();

        div()
            .id(("d-card", lid))
            .debug_selector(move || format!("d-card:{bid_dbg}"))
            .group(row_group.clone())
            .relative()
            .w_full()
            .h(px(height_px))
            .px_6()
            .flex()
            .when(center_vertical, |el| el.items_center())
            .justify_center()
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                gpui_kit::canvas(
                    move |bounds, _, _| {
                        drag_card_bounds
                            .borrow_mut()
                            .insert(bid_measure.clone(), (drag_frame_gen, bounds));
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .max_w(px(780.0))
                    .when(!center_vertical, |el| el.h_full().py(px(4.0)))
                    .when(center_vertical, |el| el.py(px(2.0)))
                    .child(self.render_card_drag_handle(lid, dragged, row_group, is_focused, pal))
                    .child(
                        div()
                            .w_full()
                            .when(!center_vertical, |el| el.h_full())
                            .when(is_dragging_self, |el| el.opacity(0.42))
                            .child(inner_card),
                    )
                    .when(show_drop_before, |el| {
                        el.child(render_drop_insertion_line(true, pal))
                    })
                    .when(show_drop_after, |el| {
                        el.child(render_drop_insertion_line(false, pal))
                    }),
            )
            .into_any_element()
    }

    pub(super) fn sync_drag_state_with_gpui(&mut self, cx: &App) {
        if !cx.has_active_drag() && (self.drag.active_block_id.is_some() || self.drag.active_target.is_some())
        {
            self.drag.clear_active();
        }
    }

    pub(super) fn cancel_active_block_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let had_active = self.drag.active_block_id.is_some() || self.drag.active_target.is_some();
        let stopped = cx.stop_active_drag(window);
        if had_active || stopped {
            self.drag.clear_active();
            cx.notify();
            true
        } else {
            false
        }
    }

    fn compute_target_for_dragged(
        &self,
        dragged: &DraggedBlock,
        pos_x: f32,
        pos_y: f32,
    ) -> Option<BlockDropTarget> {
        let ordered_ids: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .map(|e| e.confirmed.id.clone())
            .collect();
        let buffers: Vec<(String, String)> = self
            .sync
            .buffers()
            .iter()
            .map(|b| (b.id.clone(), b.name.clone()))
            .collect();
        hit_test_drag_target(
            pos_x,
            pos_y,
            self.drag.frame_gen,
            &dragged.block_id,
            &dragged.source_buffer_id,
            &ordered_ids,
            &buffers,
            *self.drag.sidebar_bounds.borrow(),
            &self.drag.sidebar_row_bounds.borrow(),
            *self.blocks.stream_canvas_bounds.borrow(),
            &self.drag.card_bounds.borrow(),
        )
    }

    pub(super) fn handle_block_drag_move(
        &mut self,
        ev: &DragMoveEvent<DraggedBlock>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dragged = ev.drag(cx);
        let pos = ev.event.position;
        let cx_px = f32::from(pos.x);
        let cy_px = f32::from(pos.y);

        let mut changed = false;
        if self.drag.active_block_id.as_deref() != Some(dragged.block_id.as_str()) {
            self.drag.active_block_id = Some(dragged.block_id.clone());
            changed = true;
        }
        let next_target = self.compute_target_for_dragged(dragged, cx_px, cy_px);
        if self.drag.active_target != next_target {
            self.drag.active_target = next_target;
            changed = true;
        }

        if let Some(sb) = *self.blocks.stream_canvas_bounds.borrow()
            && cx_px >= f32::from(sb.left())
            && cx_px <= f32::from(sb.right())
            && let Some(delta) =
                compute_drag_edge_scroll_delta(cy_px, f32::from(sb.top()), f32::from(sb.bottom()))
        {
            let cur = self.blocks.scroll_handle.offset();
            let next_y = (f32::from(cur.y) + delta).min(0.0);
            if (next_y - f32::from(cur.y)).abs() > 0.5 {
                self.blocks.scroll_handle.set_offset(point(cur.x, px(next_y)));
                changed = true;
            }
        }

        if changed {
            cx.notify();
        }
    }

    pub(super) fn handle_block_drop(
        &mut self,
        dragged: &DraggedBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = window.mouse_position();
        let target = self
            .compute_target_for_dragged(dragged, f32::from(pos.x), f32::from(pos.y))
            .or_else(|| self.drag.active_target.clone());
        let ordered_ids: Vec<String> = self
            .sync
            .ordered_blocks()
            .into_iter()
            .map(|e| e.confirmed.id.clone())
            .collect();
        self.drag.clear_active();
        if let Some(target) = target
            && let Some(mv) = resolve_block_drop(
                &ordered_ids,
                &dragged.block_id,
                &dragged.source_buffer_id,
                &target,
            )
        {
            self.execute_block_move(mv, cx);
        }
        cx.notify();
    }

    pub(super) fn execute_block_move(&mut self, mv: ResolvedBlockMove, cx: &mut Context<Self>) {
        self.note_activity();
        if mv.target_buffer_id.is_some() && self.sync.block(&mv.block_id).is_some_and(|e| e.is_dirty()) {
            self.blocks.pending_debounces.remove(&mv.block_id);
            self.dispatch_save_for_block(&mv.block_id);
        }
        self.bridge.send(BgCommand::MoveBlock {
            block_id: mv.block_id,
            target_buffer_id: mv.target_buffer_id,
            after_id: mv.after_id,
            before_id: mv.before_id,
        });
        cx.notify();
    }

    pub(super) fn move_block_to_buffer(
        &mut self,
        block_id: String,
        target_buffer_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.sync.block(&block_id) else {
            return;
        };
        if entry.confirmed.buffer_id == target_buffer_id {
            return;
        }
        self.execute_block_move(
            ResolvedBlockMove {
                block_id,
                target_buffer_id: Some(target_buffer_id),
                after_id: None,
                before_id: None,
            },
            cx,
        );
    }
}
