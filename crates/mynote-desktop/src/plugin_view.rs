//! Safe 6-primitive declarative plugin output renderer (`markdown`, `mermaid`, `diff`, `table`, `kv`, `code`)
//! plus `gutter` capsule annotations and `toast` status banners.
//!
//! Aligned with `crates/mynote-core/src/plugin.rs` and `docs/gpui-desktop.md`:
//! - Never executes scripts or loads external network resources (`SEC-06` / `SEC-10`).
//! - Mermaid views render via pure-Rust offline `oxmaid` + `resvg` into `MermaidTextureCache`,
//!   which is evicted synchronously on Vault lock.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClipboardItem, FontFeatures, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div, img, px,
};
use mynote_core::plugin::{DeclarativeView, PluginResult, ToastLevel};

use crate::markdown::{MarkdownSecurityAudit, build_safe_markdown_view_localized};
use crate::mermaid::MermaidTextureCache;
use crate::word_diff::{DiffKind, InlineWordDiff, compute_inline_word_diff};

pub type PluginApplyReplaceFn = Rc<dyn Fn(String, Option<String>, &mut Window, &mut App)>;
pub type PluginInsertBlockFn =
    Rc<dyn Fn(Option<String>, Option<String>, String, String, &mut Window, &mut App)>;
pub type PluginDismissFn = Rc<dyn Fn(&mut Window, &mut App)>;
pub type PluginCopyFn = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Interactive action callbacks for declarative plugin outputs (`ReplaceContent`, `InsertBlock`,
/// `Gutter`, `View`, `Code`).
#[derive(Clone, Default)]
pub struct PluginActionCallbacks {
    pub on_apply_replace: Option<PluginApplyReplaceFn>,
    pub on_insert_block: Option<PluginInsertBlockFn>,
    pub on_dismiss: Option<PluginDismissFn>,
    pub on_copied: Option<PluginCopyFn>,
}

impl PluginActionCallbacks {
    pub fn with_apply_replace(
        mut self,
        handler: impl Fn(String, Option<String>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_apply_replace = Some(Rc::new(handler));
        self
    }

    pub fn with_insert_block(
        mut self,
        handler: impl Fn(Option<String>, Option<String>, String, String, &mut Window, &mut App)
            + 'static,
    ) -> Self {
        self.on_insert_block = Some(Rc::new(handler));
        self
    }

    pub fn with_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    pub fn with_copied(
        mut self,
        handler: impl Fn(String, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_copied = Some(Rc::new(handler));
        self
    }
}

#[derive(Clone)]
struct PluginPalette {
    bg_elev: Hsla,
    bg_card: Hsla,
    bg_inset: Hsla,
    bg_hover: Hsla,
    border: Hsla,
    border_subtle: Hsla,
    text: Hsla,
    text_secondary: Hsla,
    text_muted: Hsla,
    green: Hsla,
    green_soft: Hsla,
    amber: Hsla,
    amber_soft: Hsla,
    red: Hsla,
    red_soft: Hsla,
    info: Hsla,
    info_soft: Hsla,
    image_outline: Hsla,
    diff_add_bg: Hsla,
    diff_add_fg: Hsla,
    diff_del_bg: Hsla,
    diff_del_fg: Hsla,
    mono_font: SharedString,
}

impl PluginPalette {
    fn from_cx(cx: &App) -> Self {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let soft_alpha = if is_dark { 0.16 } else { 0.10 };
        let diff_alpha = if is_dark { 0.20 } else { 0.13 };

        let green = if is_dark {
            theme.green_light
        } else {
            theme.success
        };
        let red = if is_dark {
            theme.red_light
        } else {
            theme.danger
        };
        let amber = if is_dark {
            theme.yellow_light
        } else {
            theme.warning
        };
        let info = if is_dark {
            theme.blue_light
        } else {
            theme.info
        };

        Self {
            bg_elev: theme.muted,
            bg_card: theme.background,
            bg_inset: theme.secondary,
            bg_hover: theme.secondary_hover,
            border: theme.border,
            border_subtle: theme.border.opacity(0.65),
            text: theme.foreground,
            text_secondary: theme.secondary_foreground,
            text_muted: theme.muted_foreground,
            green,
            green_soft: theme.success.opacity(soft_alpha),
            amber,
            amber_soft: theme.warning.opacity(soft_alpha),
            red,
            red_soft: theme.danger.opacity(soft_alpha),
            info,
            info_soft: theme.info.opacity(soft_alpha),
            image_outline: theme.foreground.opacity(0.10),
            diff_add_bg: theme.success.opacity(diff_alpha),
            diff_add_fg: green,
            diff_del_bg: theme.danger.opacity(diff_alpha),
            diff_del_fg: red,
            mono_font: theme.mono_font_family.clone(),
        }
    }
}

fn tnum_features() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
}

fn copy_text(
    text: String,
    on_copied: &Option<PluginCopyFn>,
    window: &mut Window,
    cx: &mut App,
) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    if let Some(cb) = on_copied {
        cb(text, window, cx);
    }
}

/// Render a declarative `PluginResult` using theme-aware styling.
pub fn render_declarative_plugin_result(
    id_seed: u64,
    plugin_id: &str,
    result: &PluginResult,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    locale: crate::prefs::Locale,
) -> AnyElement {
    render_declarative_plugin_result_interactive(
        id_seed,
        plugin_id,
        result,
        mermaid_cache,
        security_audit,
        PluginActionCallbacks::default(),
        locale,
    )
}

/// Render an interactive declarative `PluginResult` with Apply / Insert / Copy / Dismiss callbacks.
pub fn render_declarative_plugin_result_interactive(
    id_seed: u64,
    plugin_id: &str,
    result: &PluginResult,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    callbacks: PluginActionCallbacks,
    locale: crate::prefs::Locale,
) -> AnyElement {
    DeclarativePluginResultElement {
        id_seed,
        plugin_id: plugin_id.to_string(),
        result: result.clone(),
        mermaid_cache,
        security_audit,
        callbacks,
        locale,
    }
    .into_any_element()
}

/// Render a standalone `DeclarativeView` using theme-aware styling.
pub fn render_declarative_view(
    id_seed: u64,
    view: &DeclarativeView,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    locale: crate::prefs::Locale,
) -> AnyElement {
    render_declarative_view_interactive(
        id_seed,
        view,
        mermaid_cache,
        security_audit,
        None,
        locale,
    )
}

/// Render an interactive `DeclarativeView` with an optional copy notification hook.
pub fn render_declarative_view_interactive(
    id_seed: u64,
    view: &DeclarativeView,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    on_copied: Option<PluginCopyFn>,
    locale: crate::prefs::Locale,
) -> AnyElement {
    DeclarativeViewElement {
        id_seed,
        view: view.clone(),
        mermaid_cache,
        security_audit,
        on_copied,
        locale,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct DeclarativePluginResultElement {
    id_seed: u64,
    plugin_id: String,
    result: PluginResult,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    callbacks: PluginActionCallbacks,
    locale: crate::prefs::Locale,
}

impl RenderOnce for DeclarativePluginResultElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = PluginPalette::from_cx(cx);
        let id_seed = self.id_seed;
        let plugin_id = self.plugin_id;
        let callbacks = self.callbacks;
        let locale = self.locale;
        let s = crate::i18n::t(locale);

        match self.result {
            PluginResult::Noop => {
                let mut row = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .bg(pal.bg_elev)
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .text_xs()
                    .text_color(pal.text_muted)
                    .child(crate::i18n::format_placeholders(
                        s.plugins_result_no_output,
                        &[("id", plugin_id.as_str())],
                    ));

                if let Some(on_dismiss) = callbacks.on_dismiss.clone() {
                    row = row.child(
                        Button::new(("plugin-noop-dismiss", id_seed))
                            .ghost()
                            .xsmall()
                            .label(s.common_close)
                            .on_click(move |_, window, cx| on_dismiss(window, cx)),
                    );
                }
                row.into_any_element()
            }
            PluginResult::Toast { level, message } => {
                let (bg, fg, border_c) = match level {
                    ToastLevel::Info => (pal.info_soft, pal.info, pal.info.opacity(0.35)),
                    ToastLevel::Success => (pal.green_soft, pal.green, pal.green.opacity(0.35)),
                    ToastLevel::Warning => (pal.amber_soft, pal.amber, pal.amber.opacity(0.35)),
                    ToastLevel::Error => (pal.red_soft, pal.red, pal.red.opacity(0.35)),
                };
                let mut row = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .bg(bg)
                    .border_t_1()
                    .border_color(border_c)
                    .text_xs()
                    .text_color(fg)
                    .child(format!("[{plugin_id}] {message}"));

                if let Some(on_dismiss) = callbacks.on_dismiss.clone() {
                    row = row.child(
                        Button::new(("plugin-toast-dismiss", id_seed))
                            .ghost()
                            .xsmall()
                            .label(s.common_close)
                            .on_click(move |_, window, cx| on_dismiss(window, cx)),
                    );
                }
                row.into_any_element()
            }
            PluginResult::Gutter { annotations } => {
                let mut header = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .child(crate::i18n::format_placeholders(
                                s.plugins_result_gutter_header,
                                &[
                                    ("id", plugin_id.as_str()),
                                    ("count", &annotations.len().to_string()),
                                ],
                            )),
                    );

                if let Some(on_dismiss) = callbacks.on_dismiss.clone() {
                    header = header.child(
                        Button::new(("plugin-gutter-clear", id_seed))
                            .ghost()
                            .xsmall()
                            .label(s.common_clear)
                            .on_click(move |_, window, cx| on_dismiss(window, cx)),
                    );
                }

                let pills = div().w_full().flex().flex_wrap().gap_1p5().children(
                    annotations.into_iter().enumerate().map(|(idx, ann)| {
                        let copy_payload = ann.copy.unwrap_or_else(|| ann.text.clone());
                        let on_copied = callbacks.on_copied.clone();
                        let pill_id = SharedString::from(format!("plugin-gutter-{id_seed}-{idx}"));
                        div()
                            .id(pill_id)
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2()
                            .py_0p5()
                            .rounded(px(4.0))
                            .bg(pal.info_soft)
                            .border_1()
                            .border_color(pal.info.opacity(0.28))
                            .hover(|s| s.bg(pal.bg_hover))
                            .text_xs()
                            .text_color(pal.info)
                            .font_features(tnum_features())
                            .on_click(move |_, window, cx| {
                                copy_text(copy_payload.clone(), &on_copied, window, cx);
                            })
                            .child(
                                div()
                                    .font_family(pal.mono_font.clone())
                                    .text_color(pal.text_muted)
                                    .child(format!("L{}", ann.line)),
                            )
                            .child(ann.text)
                    }),
                );

                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .px_3()
                    .py_2()
                    .bg(pal.bg_elev)
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .child(header)
                    .child(pills)
                    .into_any_element()
            }
            PluginResult::ReplaceContent { content, lang } => {
                let preview = preview_excerpt(&content, 6, 360);
                let byte_len = content.len();
                let lang_label = lang.as_deref().unwrap_or("keep");

                let mut actions_row = div().flex().items_center().gap_1p5();
                if let Some(on_apply) = callbacks.on_apply_replace.clone() {
                    let apply_content = content.clone();
                    let apply_lang = lang.clone();
                    actions_row = actions_row.child(
                        Button::new(("plugin-replace-apply", id_seed))
                            .primary()
                            .xsmall()
                            .label(s.plugins_result_apply_replace)
                            .on_click(move |_, window, cx| {
                                on_apply(apply_content.clone(), apply_lang.clone(), window, cx);
                            }),
                    );
                }
                if let Some(on_dismiss) = callbacks.on_dismiss.clone() {
                    actions_row = actions_row.child(
                        Button::new(("plugin-replace-dismiss", id_seed))
                            .ghost()
                            .xsmall()
                            .label(s.common_close)
                            .on_click(move |_, window, cx| on_dismiss(window, cx)),
                    );
                }

                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .px_3()
                    .py_2()
                    .bg(pal.green_soft)
                    .border_t_1()
                    .border_color(pal.green.opacity(0.32))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.green)
                                    .font_features(tnum_features())
                                    .child(crate::i18n::format_placeholders(
                                        s.plugins_result_replace_summary,
                                        &[
                                            ("id", plugin_id.as_str()),
                                            ("bytes", &byte_len.to_string()),
                                            ("lang", lang_label),
                                        ],
                                    )),
                            )
                            .child(actions_row),
                    )
                    .child(
                        div()
                            .w_full()
                            .p_2()
                            .rounded(px(4.0))
                            .bg(pal.bg_card)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .font_family(pal.mono_font.clone())
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(preview),
                    )
                    .into_any_element()
            }
            PluginResult::InsertBlock {
                buffer,
                after_block_id,
                lang,
                content,
            } => {
                let preview = preview_excerpt(&content, 6, 360);
                let byte_len = content.len();

                let mut actions_row = div().flex().items_center().gap_1p5();
                if let Some(on_insert) = callbacks.on_insert_block.clone() {
                    let ins_buf = buffer.clone();
                    let ins_after = after_block_id.clone();
                    let ins_lang = lang.clone();
                    let ins_content = content.clone();
                    actions_row = actions_row.child(
                        Button::new(("plugin-insert-apply", id_seed))
                            .primary()
                            .xsmall()
                            .label(s.plugins_result_insert_block)
                            .on_click(move |_, window, cx| {
                                on_insert(
                                    ins_buf.clone(),
                                    ins_after.clone(),
                                    ins_lang.clone(),
                                    ins_content.clone(),
                                    window,
                                    cx,
                                );
                            }),
                    );
                }
                if let Some(on_dismiss) = callbacks.on_dismiss.clone() {
                    actions_row = actions_row.child(
                        Button::new(("plugin-insert-dismiss", id_seed))
                            .ghost()
                            .xsmall()
                            .label(s.common_close)
                            .on_click(move |_, window, cx| on_dismiss(window, cx)),
                    );
                }

                let target_note = buffer
                    .as_deref()
                    .map(|b| format!(" → {b}"))
                    .unwrap_or_default();

                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .px_3()
                    .py_2()
                    .bg(pal.green_soft)
                    .border_t_1()
                    .border_color(pal.green.opacity(0.32))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.green)
                                    .font_features(tnum_features())
                                    .child(crate::i18n::format_placeholders(
                                        s.plugins_result_insert_summary,
                                        &[
                                            ("id", plugin_id.as_str()),
                                            ("lang", lang.as_str()),
                                            ("target", target_note.as_str()),
                                            ("bytes", &byte_len.to_string()),
                                        ],
                                    )),
                            )
                            .child(actions_row),
                    )
                    .child(
                        div()
                            .w_full()
                            .p_2()
                            .rounded(px(4.0))
                            .bg(pal.bg_card)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .font_family(pal.mono_font.clone())
                            .text_xs()
                            .text_color(pal.text_secondary)
                            .child(preview),
                    )
                    .into_any_element()
            }
            PluginResult::View { title, view } => {
                let mut header = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(format!("{title} · {plugin_id}")),
                    );
                if let Some(on_dismiss) = callbacks.on_dismiss.clone() {
                    header = header.child(
                        Button::new(("plugin-view-dismiss", id_seed))
                            .ghost()
                            .xsmall()
                            .label(s.common_close)
                            .on_click(move |_, window, cx| on_dismiss(window, cx)),
                    );
                }

                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .px_3()
                    .py_2()
                    .bg(pal.bg_elev)
                    .border_t_1()
                    .border_color(pal.border)
                    .child(header)
                    .child(render_declarative_view_interactive(
                        id_seed,
                        &view,
                        self.mermaid_cache,
                        self.security_audit,
                        callbacks.on_copied,
                        locale,
                    ))
                    .into_any_element()
            }
        }
    }
}

#[derive(IntoElement)]
struct DeclarativeViewElement {
    id_seed: u64,
    view: DeclarativeView,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    on_copied: Option<PluginCopyFn>,
    locale: crate::prefs::Locale,
}

impl RenderOnce for DeclarativeViewElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = PluginPalette::from_cx(cx);
        let id_seed = self.id_seed;
        let s = crate::i18n::t(self.locale);

        match self.view {
            DeclarativeView::Markdown { markdown } => div()
                .w_full()
                .child(build_safe_markdown_view_localized(
                    ("plugin-md", id_seed),
                    markdown,
                    self.mermaid_cache,
                    self.security_audit,
                    self.locale,
                ))
                .into_any_element(),
            DeclarativeView::Mermaid { source } => {
                let scale_factor = window.scale_factor().max(1.0);
                let max_raster_px = (720.0 * scale_factor).round().clamp(360.0, 2048.0) as u32;
                match self.mermaid_cache.render_or_cached(&source, max_raster_px) {
                    Ok(rendered) => {
                        let logical_w =
                            (rendered.width_px as f32 / scale_factor).clamp(120.0, 720.0);
                        let logical_h = (rendered.height_px as f32
                            * (logical_w / rendered.width_px.max(1) as f32))
                            .clamp(48.0, 560.0);
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_2()
                            .rounded(px(6.0))
                            .bg(pal.bg_card)
                            .border_1()
                            .border_color(pal.image_outline)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .font_features(tnum_features())
                                    .child(format!(
                                        "Mermaid ({}×{} px @ {:.1}x · SVG {} B)",
                                        rendered.width_px,
                                        rendered.height_px,
                                        scale_factor,
                                        rendered.svg_bytes
                                    )),
                            )
                            .child(
                                div()
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(pal.image_outline)
                                    .overflow_hidden()
                                    .child(
                                        img(rendered.image)
                                            .w(px(logical_w))
                                            .h(px(logical_h)),
                                    ),
                            )
                            .into_any_element()
                    }
                    Err(err) => div()
                        .w_full()
                        .p_2()
                        .rounded(px(6.0))
                        .bg(pal.red_soft)
                        .border_1()
                        .border_color(pal.red.opacity(0.35))
                        .text_xs()
                        .text_color(pal.red)
                        .child(crate::i18n::format_placeholders(
                            s.mermaid_render_failed,
                            &[("err", &err)],
                        ))
                        .into_any_element(),
                }
            }
            DeclarativeView::Diff {
                before,
                after,
                before_label,
                after_label,
            } => {
                let diff = compute_inline_word_diff(&before, &after);
                render_inline_word_diff_lines(
                    id_seed,
                    &diff,
                    before_label.as_deref(),
                    after_label.as_deref(),
                    cx,
                )
            }
            DeclarativeView::Table { columns, rows } => {
                let col_count = columns.len().max(1);
                let min_table_w = (col_count as f32) * 120.0;

                let header_row = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .bg(pal.bg_inset)
                    .border_b_1()
                    .border_color(pal.border)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text)
                    .font_features(tnum_features())
                    .children(columns.iter().enumerate().map(|(c_idx, col)| {
                        div()
                            .flex_1()
                            .min_w(px(110.0))
                            .px_2p5()
                            .py_1p5()
                            .when_else(
                                c_idx + 1 < col_count,
                                |d| d.border_r_1().border_color(pal.border_subtle),
                                |d| d,
                            )
                            .child(col.clone())
                    }));

                let body_rows = rows.iter().enumerate().map(|(r_idx, row)| {
                    let row_bg = if r_idx % 2 == 1 {
                        pal.bg_elev
                    } else {
                        pal.bg_card
                    };
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .bg(row_bg)
                        .border_b_1()
                        .border_color(pal.border_subtle)
                        .text_color(pal.text_secondary)
                        .font_features(tnum_features())
                        .children((0..col_count).map(|c_idx| {
                            let cell = row.get(c_idx).cloned().unwrap_or_default();
                            div()
                                .flex_1()
                                .min_w(px(110.0))
                                .px_2p5()
                                .py_1()
                                .when_else(
                                    c_idx + 1 < col_count,
                                    |d| d.border_r_1().border_color(pal.border_subtle),
                                    |d| d,
                                )
                                .child(cell)
                        }))
                });

                div()
                    .id(("plugin-table-scroll", id_seed))
                    .w_full()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(pal.border)
                    .bg(pal.bg_card)
                    .overflow_x_scrollbar()
                    .child(
                        div()
                            .min_w(px(min_table_w))
                            .w_full()
                            .flex()
                            .flex_col()
                            .text_xs()
                            .child(header_row)
                            .children(body_rows),
                    )
                    .into_any_element()
            }
            DeclarativeView::Kv { items } => div()
                .w_full()
                .flex()
                .flex_col()
                .rounded(px(6.0))
                .border_1()
                .border_color(pal.border)
                .bg(pal.bg_card)
                .text_xs()
                .children(items.iter().enumerate().map(|(idx, item)| {
                    let on_copied = self.on_copied.clone();
                    let copy_val = item.value.clone();
                    div()
                        .id(SharedString::from(format!("plugin-kv-{id_seed}-{idx}")))
                        .w_full()
                        .flex()
                        .items_start()
                        .justify_between()
                        .gap_3()
                        .px_2p5()
                        .py_1p5()
                        .when_else(idx > 0, |d| d.border_t_1().border_color(pal.border_subtle), |d| d)
                        .hover(|s| s.bg(pal.bg_hover))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            copy_text(copy_val.clone(), &on_copied, window, cx);
                        })
                        .child(
                            div()
                                .min_w(px(100.0))
                                .font_family(pal.mono_font.clone())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(item.key.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .font_features(tnum_features())
                                .text_color(pal.text)
                                .child(item.value.clone()),
                        )
                }))
                .into_any_element(),
            DeclarativeView::Code { lang, code } => {
                let display_lang = if lang.trim().is_empty() {
                    "text".to_string()
                } else {
                    lang.trim().to_string()
                };
                let fenced = fenced_code_markdown(&display_lang, &code);
                let copy_code = code.clone();
                let on_copied = self.on_copied.clone();

                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(pal.border)
                    .bg(pal.bg_inset)
                    .overflow_hidden()
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_2p5()
                            .py_1()
                            .bg(pal.bg_elev)
                            .border_b_1()
                            .border_color(pal.border_subtle)
                            .child(
                                div()
                                    .font_family(pal.mono_font.clone())
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(display_lang),
                            )
                            .child(
                                Button::new(("plugin-code-copy", id_seed))
                                    .ghost()
                                    .xsmall()
                                    .label(s.common_copy)
                                    .on_click(move |_, window, cx| {
                                        copy_text(copy_code.clone(), &on_copied, window, cx);
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px_2()
                            .py_1p5()
                            .font_family(pal.mono_font.clone())
                            .text_xs()
                            .text_color(pal.text)
                            .child(build_safe_markdown_view_localized(
                                ("plugin-code-view", id_seed),
                                fenced,
                                self.mermaid_cache,
                                self.security_audit,
                                self.locale,
                            )),
                    )
                    .into_any_element()
            }
        }
    }
}

#[derive(Default)]
struct DiffLine {
    segments: Vec<(DiffKind, String)>,
    has_add: bool,
    has_del: bool,
}

/// Render an [`InlineWordDiff`] line-by-line in monospace font, preserving `\n` newlines cleanly.
///
/// Shared by `DeclarativeView::Diff` and `HistoryPanelState`.
pub fn render_inline_word_diff_lines(
    id_seed: u64,
    diff: &InlineWordDiff,
    before_label: Option<&str>,
    after_label: Option<&str>,
    cx: &App,
) -> AnyElement {
    let pal = PluginPalette::from_cx(cx);
    let mut lines: Vec<DiffLine> = vec![DiffLine::default()];

    for seg in &diff.segments {
        let mut parts = seg.text.split('\n').peekable();
        while let Some(part) = parts.next() {
            if !part.is_empty() {
                if let Some(current) = lines.last_mut() {
                    match seg.kind {
                        DiffKind::Added => current.has_add = true,
                        DiffKind::Removed => current.has_del = true,
                        DiffKind::Equal => {}
                    }
                    current.segments.push((seg.kind, part.to_string()));
                }
            }
            if parts.peek().is_some() {
                if let Some(current) = lines.last_mut() {
                    match seg.kind {
                        DiffKind::Added => current.has_add = true,
                        DiffKind::Removed => current.has_del = true,
                        DiffKind::Equal => {}
                    }
                }
                lines.push(DiffLine::default());
            }
        }
    }

    let before_lbl = before_label.unwrap_or("Before");
    let after_lbl = after_label.unwrap_or("After");

    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_2p5()
        .py_1()
        .bg(pal.bg_inset)
        .border_b_1()
        .border_color(pal.border_subtle)
        .text_xs()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(div().text_color(pal.diff_del_fg).child(before_lbl.to_string()))
                .child(div().text_color(pal.text_muted).child("→"))
                .child(div().text_color(pal.diff_add_fg).child(after_lbl.to_string())),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .font_features(tnum_features())
                .child(
                    div()
                        .text_color(pal.diff_add_fg)
                        .child(format!("+{}", diff.added_tokens)),
                )
                .child(
                    div()
                        .text_color(pal.diff_del_fg)
                        .child(format!("-{}", diff.removed_tokens)),
                ),
        );

    let line_rows = lines.into_iter().enumerate().map(|(line_idx, line)| {
        let marker = match (line.has_add, line.has_del) {
            (true, true) => ("±", pal.amber),
            (true, false) => ("+", pal.diff_add_fg),
            (false, true) => ("-", pal.diff_del_fg),
            (false, false) => (" ", pal.text_muted),
        };
        let row_bg = match (line.has_add, line.has_del) {
            (true, false) => pal.diff_add_bg.opacity(0.35),
            (false, true) => pal.diff_del_bg.opacity(0.35),
            _ => pal.bg_card,
        };

        let mut content_row = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_baseline();

        if line.segments.is_empty() {
            content_row = content_row.child(div().text_color(pal.text_muted).child(" "));
        } else {
            content_row = content_row.children(line.segments.into_iter().map(|(kind, text)| {
                match kind {
                    DiffKind::Equal => div().text_color(pal.text).child(text).into_any_element(),
                    DiffKind::Removed => div()
                        .rounded(px(2.0))
                        .bg(pal.diff_del_bg)
                        .text_color(pal.diff_del_fg)
                        .line_through()
                        .child(text)
                        .into_any_element(),
                    DiffKind::Added => div()
                        .rounded(px(2.0))
                        .bg(pal.diff_add_bg)
                        .text_color(pal.diff_add_fg)
                        .child(text)
                        .into_any_element(),
                }
            }));
        }

        div()
            .w_full()
            .flex()
            .items_start()
            .gap_1p5()
            .px_2()
            .py_0p5()
            .bg(row_bg)
            .child(
                div()
                    .w(px(26.0))
                    .flex_shrink_0()
                    .text_color(pal.text_muted)
                    .font_features(tnum_features())
                    .child(format!("{:>2}", line_idx + 1)),
            )
            .child(
                div()
                    .w(px(12.0))
                    .flex_shrink_0()
                    .text_color(marker.1)
                    .child(marker.0),
            )
            .child(content_row)
    });

    div()
        .id(("inline-word-diff", id_seed))
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(6.0))
        .border_1()
        .border_color(pal.border)
        .bg(pal.bg_card)
        .overflow_hidden()
        .child(header)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .py_1()
                .font_family(pal.mono_font.clone())
                .text_xs()
                .children(line_rows),
        )
        .into_any_element()
}

fn fenced_code_markdown(lang: &str, code: &str) -> String {
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for ch in code.chars() {
        if ch == '`' {
            cur += 1;
            if cur > max_run {
                max_run = cur;
            }
        } else {
            cur = 0;
        }
    }
    let fence = "`".repeat((max_run + 1).max(3));
    format!("{fence}{lang}\n{code}\n{fence}")
}

fn preview_excerpt(text: &str, max_lines: usize, max_chars: usize) -> String {
    let mut out = String::new();
    let mut lines = 0usize;
    for line in text.split('\n') {
        if lines >= max_lines || out.chars().count() >= max_chars {
            out.push_str("\n...");
            break;
        }
        if lines > 0 {
            out.push('\n');
        }
        for ch in line.chars() {
            if out.chars().count() >= max_chars {
                out.push_str("...");
                return out;
            }
            out.push(ch);
        }
        lines += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::base::Root;
    use gpui_kit::component::theme::{Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, Render, TestAppContext, px, size};
    use mynote_core::plugin::{GutterAnnotation, KvEntry};

    struct PluginHarness {
        cache: MermaidTextureCache,
        audit: MarkdownSecurityAudit,
    }

    impl Render for PluginHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
            let cb = PluginActionCallbacks::default()
                .with_apply_replace(|_, _, _, _| {})
                .with_insert_block(|_, _, _, _, _, _| {})
                .with_dismiss(|_, _| {})
                .with_copied(|_, _, _| {});

            let samples = vec![
                PluginResult::Noop,
                PluginResult::Toast {
                    level: ToastLevel::Warning,
                    message: "warn msg".to_string(),
                },
                PluginResult::Gutter {
                    annotations: vec![GutterAnnotation {
                        line: 2,
                        text: "= 42".to_string(),
                        copy: Some("42".to_string()),
                    }],
                },
                PluginResult::ReplaceContent {
                    content: "{\n  \"a\": 1\n}".to_string(),
                    lang: Some("json".to_string()),
                },
                PluginResult::InsertBlock {
                    buffer: Some("inbox".to_string()),
                    after_block_id: None,
                    lang: "markdown".to_string(),
                    content: "# Heading\nBody".to_string(),
                },
                PluginResult::View {
                    title: "Diff".to_string(),
                    view: DeclarativeView::Diff {
                        before: "line1 old\nline2 same\nline3".to_string(),
                        after: "line1 new\nline2 same\nline3\nline4".to_string(),
                        before_label: Some("Before".to_string()),
                        after_label: Some("After".to_string()),
                    },
                },
                PluginResult::View {
                    title: "Table".to_string(),
                    view: DeclarativeView::Table {
                        columns: vec!["A".into(), "B".into(), "C".into(), "D".into(), "E".into()],
                        rows: vec![vec!["1".into(), "2".into(), "3".into(), "4".into(), "5".into()]],
                    },
                },
                PluginResult::View {
                    title: "KV".to_string(),
                    view: DeclarativeView::Kv {
                        items: vec![KvEntry {
                            key: "sub".into(),
                            value: "alice".into(),
                        }],
                    },
                },
                PluginResult::View {
                    title: "Code".to_string(),
                    view: DeclarativeView::Code {
                        lang: "rust".into(),
                        code: "fn main() {\n    println!(\"hi\");\n}".into(),
                    },
                },
                PluginResult::View {
                    title: "Mermaid".to_string(),
                    view: DeclarativeView::Mermaid {
                        source: "graph LR\nA-->B".into(),
                    },
                },
            ];

            div()
                .size_full()
                .flex()
                .flex_col()
                .children(samples.iter().enumerate().map(|(i, res)| {
                    render_declarative_plugin_result_interactive(
                        1000 + i as u64,
                        "test-plugin",
                        res,
                        self.cache.clone(),
                        self.audit.clone(),
                        cb.clone(),
                        crate::prefs::Locale::En,
                    )
                }))
        }
    }

    #[gpui_kit::test]
    fn plugin_view_renders_all_primitives_in_light_and_dark_themes(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let handle = cx.open_window(size(px(900.), px(800.)), |window, cx| {
            let view = cx.new(|_| PluginHarness {
                cache: MermaidTextureCache::new(),
                audit: MarkdownSecurityAudit::new(),
            });
            Root::new(view, window, cx)
        });
        cx.update_window(handle.into(), |_, window, cx| {
            Theme::change(ThemeMode::Light, Some(window), cx);
            window.render_frame(cx);
            Theme::change(ThemeMode::Dark, Some(window), cx);
            window.render_frame(cx);
        })
        .unwrap();
    }
}
