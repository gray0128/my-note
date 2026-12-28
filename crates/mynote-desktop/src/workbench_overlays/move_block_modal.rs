use super::*;

pub fn render_move_block_to_buffer_modal(
    buffers: &[BufferDto],
    current_buffer_id: &str,
    locale: Locale,
    on_select: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let close_top = on_close.clone();
    let targets: Vec<&BufferDto> = buffers.iter().filter(|b| b.id != current_buffer_id).collect();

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
                        .text_size(px(SIZE_BODY))
                        .line_height(relative(LH_HEADING))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text)
                        .child(IconName::FolderInput)
                        .child(s.block_move_to_notebook_title),
                )
                .child(ui_close_button(
                    "move-blk-close",
                    s.common_close,
                    move |_, window, cx| {
                        if let Some(ref cb) = close_top {
                            cb(window, cx);
                        }
                    },
                )),
        )
        .child(if targets.is_empty() {
            div()
                .py_4()
                .text_center()
                .text_size(px(SIZE_UI))
                .text_color(pal.text_muted)
                .child(s.block_move_to_notebook_empty)
                .into_any_element()
        } else {
            div()
                .id("move-blk-buf-list")
                .max_h(px(320.0))
                .overflow_y_scrollbar()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .children(targets.into_iter().enumerate().map(|(ix, buf)| {
                    let target_id = buf.id.clone();
                    let target_id_dbg = buf.id.clone();
                    let target_name = buf.name.clone();
                    let count = buf.block_count.unwrap_or(0);
                    let on_sel = on_select.clone();
                    div()
                        .id(("move-blk-target", ix))
                        .debug_selector(move || format!("move-blk-target:{target_id_dbg}"))
                        .w_full()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(pal.border_subtle)
                        .bg(pal.bg_card)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .cursor_pointer()
                        .hover(|h| h.bg(pal.bg_hover).border_color(pal.border_control))
                        .active(|a| a.bg(pal.bg_active))
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_sel {
                                cb(target_id.clone(), window, cx);
                            }
                        })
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
                                .child(target_name),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(SIZE_CAPTION))
                                .font_features(tnum_features())
                                .text_color(pal.text_muted)
                                .child(count.to_string()),
                        )
                }))
                .into_any_element()
        });

    render_modal_backdrop(
        "modal-move-block-to-buffer",
        400.0,
        on_close,
        body.into_any_element(),
        cx,
    )
}
