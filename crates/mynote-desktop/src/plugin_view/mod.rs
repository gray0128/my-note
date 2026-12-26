//! Safe 6-primitive declarative plugin output renderer (`markdown`, `mermaid`, `diff`, `table`, `kv`, `code`)
//! plus `gutter` annotations, `toast`/`noop`/`replace`/`insert` trays, and loading/error footers.
//!
//! Aligned with `crates/mynote-core/src/plugin.rs` and `.ael/system.k`:
//! - Never executes scripts or loads external network resources (`SEC-06` / `SEC-10`).
//! - Mermaid views render via pure-Rust offline `oxmaid` + `resvg` into `MermaidTextureCache`,
//!   which is evicted synchronously on Vault lock.
//! - Uses `EditorialPalette::from_cx(cx)` and `ui.rs` controls exclusively (D15 / UX-01..06).

pub mod diff;
pub mod localize;
pub mod trays;
pub mod views;

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, ClipboardItem, FontWeight, IntoElement, ParentElement, RenderOnce, Styled, Window, div,
};
use mynote_core::plugin::{DeclarativeView, PluginResult};

use crate::markdown::MarkdownSecurityAudit;
use crate::mermaid::MermaidTextureCache;
use crate::prefs::Locale;
use crate::theme::EditorialPalette;
use crate::ui::UiButton;

pub use diff::{
    DiffLine, DiffLineStats, build_diff_lines, build_line_styled_text, effective_show_raw_diff,
    format_diff_stats_label, is_prose_diff, render_inline_word_diff_lines,
    render_inline_word_diff_lines_localized,
};
pub use localize::{
    localize_diff_label, localize_plugin_name, localize_table_cell, localize_table_header,
    localize_view_title,
};
pub use trays::{render_plugin_error_strip, render_plugin_loading_strip};
pub use views::{format_kv_as_json, format_table_as_csv, format_table_as_markdown, is_numeric_cell};

use diff::build_diff_tray_parts;
use localize::{
    format_code_badge, format_insert_summary, format_kv_badge, format_replace_summary, format_table_badge,
    ui_text,
};
use trays::{
    copy_btn, dismiss_btn, expand_btn, insert_btn, meta_badge, render_gutter_tray, render_noop_tray,
    render_staged_content_tray, render_toast_tray, tray_shell,
};
use views::{
    DeclarativeViewElement, render_code_inset, render_kv_inset, render_markdown_inset, render_mermaid_inset,
    render_table_inset,
};

pub type PluginApplyReplaceFn = Rc<dyn Fn(String, Option<String>, &mut Window, &mut App)>;
pub type PluginInsertBlockFn =
    Rc<dyn Fn(Option<String>, Option<String>, String, String, &mut Window, &mut App)>;
pub type PluginDismissFn = Rc<dyn Fn(&mut Window, &mut App)>;
pub type PluginCopyFn = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type PluginToggleDiffModeFn = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub type PluginToggleExpandFn = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub type PluginRerunFn = Rc<dyn Fn(&mut Window, &mut App)>;
pub type PluginOpenSettingsFn = Rc<dyn Fn(String, &mut Window, &mut App)>;
pub type PluginCancelFn = Rc<dyn Fn(&mut Window, &mut App)>;

/// Host-side presentation options for attached declarative plugin outputs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginViewState {
    /// Override whether `DeclarativeView::Diff` shows raw diff (`Some(true)`) or rendered Markdown preview (`Some(false)`).
    /// When `None`, host defaults to rendered Markdown preview for prose/bilingual diffs (e.g. `bi-translate`) and raw diff for code diffs (`dev-toolkit`).
    pub show_raw_diff: Option<bool>,
    /// Whether long views (`Markdown`, `Diff`, `Table`, `Kv`, `Code`, `ReplaceContent`, `InsertBlock`)
    /// are expanded past the default bounded height (~320–380px).
    pub expanded: bool,
    /// Optional block language hint (e.g. `"markdown"`, `"json"`) to help decide default Diff preview mode & Insert language.
    pub block_lang: Option<String>,
}

/// Interactive action callbacks for declarative plugin outputs (`ReplaceContent`, `InsertBlock`,
/// `Gutter`, `View`, `Code`, loading/error strips).
#[derive(Clone, Default)]
pub struct PluginActionCallbacks {
    pub on_apply_replace: Option<PluginApplyReplaceFn>,
    pub on_insert_block: Option<PluginInsertBlockFn>,
    pub on_dismiss: Option<PluginDismissFn>,
    pub on_copied: Option<PluginCopyFn>,
    pub on_toggle_diff_mode: Option<PluginToggleDiffModeFn>,
    pub on_toggle_expand: Option<PluginToggleExpandFn>,
    pub on_rerun: Option<PluginRerunFn>,
    pub on_open_settings: Option<PluginOpenSettingsFn>,
    pub on_cancel: Option<PluginCancelFn>,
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
        handler: impl Fn(Option<String>, Option<String>, String, String, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_insert_block = Some(Rc::new(handler));
        self
    }

    pub fn with_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    pub fn with_copied(mut self, handler: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_copied = Some(Rc::new(handler));
        self
    }

    pub fn with_toggle_diff_mode(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_diff_mode = Some(Rc::new(handler));
        self
    }

    pub fn with_toggle_expand(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_expand = Some(Rc::new(handler));
        self
    }

    pub fn with_rerun(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_rerun = Some(Rc::new(handler));
        self
    }

    pub fn with_open_settings(mut self, handler: impl Fn(String, &mut Window, &mut App) + 'static) -> Self {
        self.on_open_settings = Some(Rc::new(handler));
        self
    }

    pub fn with_cancel(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }
}

pub(crate) fn copy_text(text: String, on_copied: &Option<PluginCopyFn>, window: &mut Window, cx: &mut App) {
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
    locale: Locale,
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
    locale: Locale,
) -> AnyElement {
    render_declarative_plugin_result_with_state(
        id_seed,
        plugin_id,
        result,
        mermaid_cache,
        security_audit,
        callbacks,
        PluginViewState::default(),
        locale,
    )
}

/// Render an interactive declarative `PluginResult` with explicit host-side [`PluginViewState`].
#[allow(clippy::too_many_arguments)]
pub fn render_declarative_plugin_result_with_state(
    id_seed: u64,
    plugin_id: &str,
    result: &PluginResult,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    callbacks: PluginActionCallbacks,
    view_state: PluginViewState,
    locale: Locale,
) -> AnyElement {
    DeclarativePluginResultElement {
        id_seed,
        plugin_id: plugin_id.to_string(),
        result: result.clone(),
        mermaid_cache,
        security_audit,
        callbacks,
        view_state,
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
    locale: Locale,
) -> AnyElement {
    render_declarative_view_interactive(id_seed, view, mermaid_cache, security_audit, None, locale)
}

/// Render an interactive `DeclarativeView` with an optional copy notification hook.
pub fn render_declarative_view_interactive(
    id_seed: u64,
    view: &DeclarativeView,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    on_copied: Option<PluginCopyFn>,
    locale: Locale,
) -> AnyElement {
    DeclarativeViewElement {
        id_seed,
        plugin_id: String::new(),
        view: view.clone(),
        mermaid_cache,
        security_audit,
        on_copied,
        view_state: PluginViewState::default(),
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
    view_state: PluginViewState,
    locale: Locale,
}

impl RenderOnce for DeclarativePluginResultElement {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let id_seed = self.id_seed;
        let plugin_id = self.plugin_id;
        let callbacks = self.callbacks;
        let view_state = self.view_state;
        let locale = self.locale;
        let s = crate::i18n::t(locale);
        let plugin_name = localize_plugin_name(&plugin_id, locale);

        match self.result {
            PluginResult::Noop => render_noop_tray(id_seed, &plugin_name, callbacks.on_dismiss, locale, &pal),
            PluginResult::Toast { level, message } => render_toast_tray(
                id_seed,
                plugin_name,
                level,
                message,
                callbacks.on_dismiss,
                locale,
                &pal,
            ),
            PluginResult::Gutter { annotations } => render_gutter_tray(
                id_seed,
                &plugin_name,
                annotations,
                &callbacks,
                locale,
                &pal,
                mono_font,
            ),
            PluginResult::ReplaceContent { content, lang } => {
                let summary = format_replace_summary(&plugin_name, content.len(), lang.as_deref(), locale);
                let primary = callbacks.on_apply_replace.clone().map(|on_apply| {
                    let (c, l) = (content.clone(), lang.clone());
                    UiButton::new(("plugin-replace-apply", id_seed))
                        .primary()
                        .compact()
                        .icon(IconName::Check)
                        .stop_propagation()
                        .label(s.plugins_result_apply_replace)
                        .on_click(move |_, w, cx| on_apply(c.clone(), l.clone(), w, cx))
                        .into_any_element()
                });
                render_staged_content_tray(
                    id_seed,
                    "plugin-replace",
                    IconName::CircleCheck,
                    summary,
                    content,
                    primary,
                    &callbacks,
                    view_state.expanded,
                    locale,
                    &pal,
                    mono_font,
                )
            }
            PluginResult::InsertBlock {
                buffer,
                after_block_id,
                lang,
                content,
            } => {
                let summary =
                    format_insert_summary(&plugin_name, &lang, buffer.as_deref(), content.len(), locale);
                let primary = callbacks.on_insert_block.clone().map(|on_insert| {
                    let (b, a, l, c) = (
                        buffer.clone(),
                        after_block_id.clone(),
                        lang.clone(),
                        content.clone(),
                    );
                    UiButton::new(("plugin-insert-apply", id_seed))
                        .primary()
                        .compact()
                        .icon(IconName::Plus)
                        .stop_propagation()
                        .label(s.plugins_result_insert_block)
                        .on_click(move |_, w, cx| {
                            on_insert(b.clone(), a.clone(), l.clone(), c.clone(), w, cx)
                        })
                        .into_any_element()
                });
                render_staged_content_tray(
                    id_seed,
                    "plugin-insert",
                    IconName::Plus,
                    summary,
                    content,
                    primary,
                    &callbacks,
                    view_state.expanded,
                    locale,
                    &pal,
                    mono_font,
                )
            }
            PluginResult::View { title, view } => render_unified_view_tray(
                id_seed,
                &plugin_id,
                &title,
                view,
                self.mermaid_cache,
                self.security_audit,
                callbacks,
                view_state,
                locale,
                &pal,
                window,
                cx,
            ),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_unified_view_tray(
    id_seed: u64,
    plugin_id: &str,
    raw_title: &str,
    view: DeclarativeView,
    mermaid_cache: MermaidTextureCache,
    security_audit: MarkdownSecurityAudit,
    callbacks: PluginActionCallbacks,
    view_state: PluginViewState,
    locale: Locale,
    pal: &EditorialPalette,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let s = crate::i18n::t(locale);
    let ui = ui_text(locale);
    let display_title = localize_view_title(plugin_id, raw_title, locale);
    let plugin_name = localize_plugin_name(plugin_id, locale);

    let mut title_cluster = div().flex().items_center().flex_wrap().gap_1p5().min_w_0().child(
        div()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(pal.text)
            .child(display_title.clone()),
    );
    if !plugin_name.is_empty() && plugin_name != display_title {
        title_cluster = title_cluster
            .child(div().text_xs().text_color(pal.text_muted).child("·"))
            .child(div().text_xs().text_color(pal.text_muted).child(plugin_name));
    }

    let mut actions = div().flex().items_center().flex_wrap().gap_1().flex_shrink_0();
    let (body_el, can_expand): (AnyElement, bool) = match view {
        DeclarativeView::Diff {
            before,
            after,
            before_label,
            after_label,
        } => {
            let parts = build_diff_tray_parts(
                id_seed,
                plugin_id,
                before,
                after,
                before_label,
                after_label,
                mermaid_cache,
                security_audit,
                &callbacks,
                &view_state,
                locale,
                pal,
                cx,
            );
            title_cluster = title_cluster.children(parts.meta);
            actions = actions.children(parts.actions);
            (parts.body, parts.can_expand)
        }
        DeclarativeView::Markdown { markdown } => {
            let can_expand = markdown.lines().count() > 12 || markdown.len() > 700 || view_state.expanded;
            actions = actions.child(copy_btn(
                ("plugin-md-copy", id_seed),
                ui.copy,
                markdown.clone(),
                callbacks.on_copied.clone(),
            ));
            if let Some(on_insert) = callbacks.on_insert_block.clone() {
                actions = actions.child(insert_btn(
                    ("plugin-md-insert", id_seed),
                    "markdown".into(),
                    markdown.clone(),
                    on_insert,
                    ui.insert_below,
                ));
            }
            let body = render_markdown_inset(
                id_seed,
                "plugin-md-scroll",
                markdown,
                mermaid_cache,
                security_audit,
                view_state.expanded,
                locale,
                pal,
            );
            (body, can_expand)
        }
        DeclarativeView::Table { columns, rows } => {
            title_cluster = title_cluster.child(meta_badge(
                format_table_badge(rows.len(), columns.len(), locale),
                None,
                pal,
            ));
            if !rows.is_empty() {
                let md = format_table_as_markdown(&columns, &rows);
                let csv = format_table_as_csv(&columns, &rows);
                let on_copied_csv = callbacks.on_copied.clone();
                actions = actions
                    .child(copy_btn(
                        ("plugin-table-copy-md", id_seed),
                        ui.copy_md,
                        md.clone(),
                        callbacks.on_copied.clone(),
                    ))
                    .child(
                        UiButton::new(("plugin-table-copy-csv", id_seed))
                            .ghost()
                            .compact()
                            .stop_propagation()
                            .label(ui.copy_csv)
                            .on_click(move |_, w, cx| copy_text(csv.clone(), &on_copied_csv, w, cx)),
                    );
                if let Some(on_insert) = callbacks.on_insert_block.clone() {
                    actions = actions.child(insert_btn(
                        ("plugin-table-insert", id_seed),
                        "markdown".into(),
                        md,
                        on_insert,
                        ui.insert_below,
                    ));
                }
            }
            let can_expand = rows.len() > 8 || view_state.expanded;
            let body = render_table_inset(
                id_seed,
                plugin_id,
                &columns,
                &rows,
                callbacks.on_copied.clone(),
                view_state.expanded,
                locale,
                pal,
            );
            (body, can_expand)
        }
        DeclarativeView::Kv { items } => {
            title_cluster = title_cluster.child(meta_badge(format_kv_badge(items.len(), locale), None, pal));
            if !items.is_empty() {
                actions = actions.child(copy_btn(
                    ("plugin-kv-copy-json", id_seed),
                    ui.copy_json,
                    format_kv_as_json(&items),
                    callbacks.on_copied.clone(),
                ));
            }
            let can_expand = items.len() > 8 || view_state.expanded;
            let body = render_kv_inset(
                id_seed,
                &items,
                callbacks.on_copied.clone(),
                view_state.expanded,
                locale,
                pal,
                cx,
            );
            (body, can_expand)
        }
        DeclarativeView::Code { lang, code } => {
            let display_lang = if lang.trim().is_empty() {
                "text".to_string()
            } else {
                lang.trim().to_string()
            };
            let line_count = code.lines().count().max(1);
            title_cluster = title_cluster.child(meta_badge(
                format_code_badge(&display_lang, line_count, locale),
                Some(cx.theme().mono_font_family.clone()),
                pal,
            ));
            actions = actions.child(copy_btn(
                ("plugin-code-copy", id_seed),
                ui.copy,
                code.clone(),
                callbacks.on_copied.clone(),
            ));
            if let Some(on_insert) = callbacks.on_insert_block.clone() {
                actions = actions.child(insert_btn(
                    ("plugin-code-insert", id_seed),
                    display_lang.clone(),
                    code.clone(),
                    on_insert,
                    ui.insert_below,
                ));
            }
            let can_expand = line_count > 14 || view_state.expanded;
            let body = render_code_inset(
                id_seed,
                &display_lang,
                &code,
                mermaid_cache,
                security_audit,
                view_state.expanded,
                locale,
                pal,
                cx,
            );
            (body, can_expand)
        }
        DeclarativeView::Mermaid { source } => {
            actions = actions.child(copy_btn(
                ("plugin-mermaid-copy", id_seed),
                ui.copy_source,
                source.clone(),
                callbacks.on_copied.clone(),
            ));
            if let Some(on_insert) = callbacks.on_insert_block.clone() {
                actions = actions.child(insert_btn(
                    ("plugin-mermaid-insert", id_seed),
                    "mermaid".into(),
                    source.clone(),
                    on_insert,
                    ui.insert_below,
                ));
            }
            let body = render_mermaid_inset(id_seed, &source, mermaid_cache, locale, pal, window);
            (body, false)
        }
    };

    if can_expand && let Some(on_toggle) = callbacks.on_toggle_expand {
        actions = actions.child(expand_btn(
            ("plugin-view-expand", id_seed),
            view_state.expanded,
            on_toggle,
            ui,
        ));
    }
    if let Some(on_rerun) = callbacks.on_rerun {
        actions = actions.child(
            UiButton::new(("plugin-view-rerun", id_seed))
                .ghost()
                .compact()
                .icon(IconName::RefreshCw)
                .tooltip(ui.rerun)
                .stop_propagation()
                .on_click(move |_, w, cx| on_rerun(w, cx)),
        );
    }
    if let Some(on_dismiss) = callbacks.on_dismiss {
        actions = actions.child(dismiss_btn(
            ("plugin-view-dismiss", id_seed),
            on_dismiss,
            s.common_close,
        ));
    }

    let header = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(title_cluster)
        .child(actions);

    tray_shell(pal, header, body_el)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::base::Root;
    use gpui_kit::component::theme::{Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AppContext, Render, TestAppContext, px, size};
    use mynote_core::plugin::{GutterAnnotation, KvEntry, ToastLevel};

    struct PluginHarness {
        cache: MermaidTextureCache,
        audit: MarkdownSecurityAudit,
    }

    impl Render for PluginHarness {
        fn render(&mut self, _window: &mut Window, cx: &mut gpui_kit::Context<Self>) -> impl IntoElement {
            let cb = PluginActionCallbacks::default()
                .with_apply_replace(|_, _, _, _| {})
                .with_insert_block(|_, _, _, _, _, _| {})
                .with_dismiss(|_, _| {})
                .with_copied(|_, _, _| {})
                .with_toggle_diff_mode(|_, _, _| {})
                .with_toggle_expand(|_, _, _| {})
                .with_rerun(|_, _| {})
                .with_open_settings(|_, _, _| {})
                .with_cancel(|_, _| {});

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
                    title: "Bilingual Translation Preview".to_string(),
                    view: DeclarativeView::Diff {
                        before: "test".to_string(),
                        after: "test\n\n**test**\n`/test/`\n• **n.** 测试".to_string(),
                        before_label: Some("Original".to_string()),
                        after_label: Some("Bilingual".to_string()),
                    },
                },
                PluginResult::View {
                    title: "Calculation Summary".to_string(),
                    view: DeclarativeView::Table {
                        columns: vec![
                            "line".into(),
                            "variable".into(),
                            "expression".into(),
                            "value".into(),
                        ],
                        rows: vec![vec!["1".into(), "x".into(), "6 * 7".into(), "42".into()]],
                    },
                },
                PluginResult::View {
                    title: "Inspect Tokens (JWT / Epoch / URL / CIDR / Cron)".to_string(),
                    view: DeclarativeView::Kv {
                        items: vec![KvEntry {
                            key: "sub".into(),
                            value: "alice".into(),
                        }],
                    },
                },
                PluginResult::View {
                    title: "Self-Contained Offline HTML".to_string(),
                    view: DeclarativeView::Code {
                        lang: "rust".into(),
                        code: "fn main() {\n    println!(\"hi\");\n}".into(),
                    },
                },
                PluginResult::View {
                    title: "Render Agent Board Mermaid Flow".to_string(),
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
                    render_declarative_plugin_result_with_state(
                        1000 + i as u64,
                        "bi-translate",
                        res,
                        self.cache.clone(),
                        self.audit.clone(),
                        cb.clone(),
                        PluginViewState::default(),
                        Locale::ZhCn,
                    )
                }))
                .child(render_plugin_loading_strip(
                    2001,
                    "bi-translate",
                    "双语预览",
                    3,
                    cb.on_cancel.clone(),
                    Locale::ZhCn,
                    cx,
                ))
                .child(render_plugin_error_strip(
                    2002,
                    "bi-translate",
                    "Missing api_key",
                    true,
                    cb.on_open_settings.clone(),
                    cb.on_rerun.clone(),
                    cb.on_dismiss.clone(),
                    Locale::ZhCn,
                    cx,
                ))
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
