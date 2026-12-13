//! Safe 6-primitive declarative plugin output renderer (`markdown`, `mermaid`, `diff`, `table`, `kv`, `code`)
//! plus `gutter` capsule annotations and `toast` status banners.
//!
//! Aligned with `crates/mynote-core/src/plugin.rs` and `docs/gpui-desktop.md`:
//! - Never executes scripts or loads external network resources (`SEC-06` / `SEC-10`).
//! - Mermaid views render via pure-Rust offline `oxmaid` + `resvg` into `MermaidTextureCache`,
//!   which is evicted synchronously on Vault lock.

use gpui_kit::{
    AnyElement, IntoElement, ParentElement, SharedString, Styled, div, img, px, rgb,
};
use mynote_core::plugin::{DeclarativeView, PluginResult, ToastLevel};

use crate::markdown::{MarkdownSecurityAudit, build_safe_markdown_view};
use crate::mermaid::MermaidTextureCache;

pub fn render_declarative_plugin_result(
    id_seed: u64,
    plugin_id: &str,
    result: &PluginResult,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
) -> AnyElement {
    match result {
        PluginResult::Noop => div()
            .px_3()
            .py_1()
            .text_xs()
            .text_color(rgb(0x64748b))
            .child(format!("插件 {plugin_id}：无输出"))
            .into_any_element(),
        PluginResult::Toast { level, message } => {
            let (bg, fg) = match level {
                ToastLevel::Info => (rgb(0xeff6ff), rgb(0x1d4ed8)),
                ToastLevel::Success => (rgb(0xecfdf5), rgb(0x047857)),
                ToastLevel::Warning => (rgb(0xfffbeb), rgb(0xb45309)),
                ToastLevel::Error => (rgb(0xfef2f2), rgb(0xb91c1c)),
            };
            div()
                .px_3()
                .py_1()
                .bg(bg)
                .text_xs()
                .text_color(fg)
                .child(format!("[{plugin_id}] {message}"))
                .into_any_element()
        }
        PluginResult::Gutter { annotations } => div()
            .flex()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_1()
            .bg(rgb(0xf8fafc))
            .border_t_1()
            .border_color(rgb(0xe2e8f0))
            .children(annotations.iter().map(|ann| {
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.0))
                    .bg(rgb(0xe0f2fe))
                    .text_xs()
                    .text_color(rgb(0x0369a1))
                    .child(format!("L{}: {}", ann.line, ann.text))
            }))
            .into_any_element(),
        PluginResult::ReplaceContent { content, .. } => div()
            .px_3()
            .py_1()
            .bg(rgb(0xf0fdf4))
            .text_xs()
            .text_color(rgb(0x166534))
            .child(format!(
                "[{plugin_id}] 已生成替换内容（{} 字节）",
                content.len()
            ))
            .into_any_element(),
        PluginResult::InsertBlock { lang, content, .. } => div()
            .px_3()
            .py_1()
            .bg(rgb(0xf0fdf4))
            .text_xs()
            .text_color(rgb(0x166534))
            .child(format!(
                "[{plugin_id}] 建议插入 {lang} 块（{} 字节）",
                content.len()
            ))
            .into_any_element(),
        PluginResult::View { title, view } => div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_2()
            .bg(rgb(0xf8fafc))
            .border_t_1()
            .border_color(rgb(0xcbd5e1))
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(rgb(0x334155))
                    .child(format!("{title} · {plugin_id}")),
            )
            .child(render_declarative_view(
                id_seed,
                view,
                mermaid_cache,
                security_audit,
            ))
            .into_any_element(),
    }
}

pub fn render_declarative_view(
    id_seed: u64,
    view: &DeclarativeView,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
) -> AnyElement {
    match view {
        DeclarativeView::Markdown { markdown } => div()
            .w_full()
            .child(build_safe_markdown_view(
                ("plugin-md", id_seed),
                markdown.clone(),
                mermaid_cache,
                security_audit,
            ))
            .into_any_element(),
        DeclarativeView::Mermaid { source } => match mermaid_cache.render_or_cached(source, 720) {
            Ok(rendered) => div()
                .w_full()
                .p_2()
                .rounded(px(6.0))
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xe2e8f0))
                .child(
                    img(rendered.image)
                        .w(px(rendered.width_px as f32))
                        .h(px(rendered.height_px as f32)),
                )
                .into_any_element(),
            Err(err) => div()
                .text_xs()
                .text_color(rgb(0xb91c1c))
                .child(format!("离线 Mermaid 渲染失败：{err}"))
                .into_any_element(),
        },
        DeclarativeView::Diff {
            before,
            after,
            before_label,
            after_label,
        } => div()
            .w_full()
            .flex()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .p_2()
                    .rounded(px(4.0))
                    .bg(rgb(0xfef2f2))
                    .text_color(rgb(0x991b1b))
                    .child(format!(
                        "{}\n{}",
                        before_label.as_deref().unwrap_or("Before"),
                        before
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .p_2()
                    .rounded(px(4.0))
                    .bg(rgb(0xf0fdf4))
                    .text_color(rgb(0x166534))
                    .child(format!(
                        "{}\n{}",
                        after_label.as_deref().unwrap_or("After"),
                        after
                    )),
            )
            .into_any_element(),
        DeclarativeView::Table { columns, rows } => div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .child(
                div()
                    .flex()
                    .gap_3()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(rgb(0x0f172a))
                    .children(columns.iter().map(|col| div().flex_1().child(col.clone()))),
            )
            .children(rows.iter().map(|row| {
                div()
                    .flex()
                    .gap_3()
                    .text_color(rgb(0x334155))
                    .children(row.iter().map(|cell| div().flex_1().child(cell.clone())))
            }))
            .into_any_element(),
        DeclarativeView::Kv { items } => div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .children(items.iter().map(|item| {
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(rgb(0x475569))
                            .child(format!("{}:", item.key)),
                    )
                    .child(div().text_color(rgb(0x0f172a)).child(item.value.clone()))
            }))
            .into_any_element(),
        DeclarativeView::Code { lang, code } => div()
            .w_full()
            .p_2()
            .rounded(px(4.0))
            .bg(rgb(0x0f172a))
            .text_xs()
            .text_color(rgb(0xe2e8f0))
            .child(SharedString::from(format!("[{lang}]\n{code}")))
            .into_any_element(),
    }
}
