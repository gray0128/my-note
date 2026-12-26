//! Card-footer trays for `Noop`, `Toast`, `Gutter`, `ReplaceContent`, `InsertBlock`,
//! async loading progress, and actionable inline error strips.

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use mynote_core::plugin::{GutterAnnotation, ToastLevel};

use crate::prefs::Locale;
use crate::theme::{EditorialPalette, tnum_features};
use crate::ui::{R_CTRL_SM, R_INSET, UiButton, ui_close_button};

use super::localize::{
    PluginUiText, format_gutter_header, format_loading_message, is_zh, localize_plugin_name,
    normalize_single_line, preview_excerpt, ui_text,
};
use super::{
    PluginActionCallbacks, PluginCancelFn, PluginCopyFn, PluginDismissFn, PluginInsertBlockFn,
    PluginOpenSettingsFn, PluginRerunFn, PluginToggleExpandFn, copy_text,
};

pub(crate) fn copy_btn(
    id: (&'static str, u64),
    label: &'static str,
    payload: String,
    on_copied: Option<PluginCopyFn>,
) -> AnyElement {
    UiButton::new(id)
        .ghost()
        .compact()
        .icon(IconName::Copy)
        .stop_propagation()
        .label(label)
        .on_click(move |_, w, cx| copy_text(payload.clone(), &on_copied, w, cx))
        .into_any_element()
}

pub(crate) fn insert_btn(
    id: (&'static str, u64),
    lang: String,
    payload: String,
    on_insert: PluginInsertBlockFn,
    label: &'static str,
) -> AnyElement {
    UiButton::new(id)
        .secondary()
        .compact()
        .icon(IconName::Plus)
        .stop_propagation()
        .label(label)
        .on_click(move |_, w, cx| on_insert(None, None, lang.clone(), payload.clone(), w, cx))
        .into_any_element()
}

pub(crate) fn expand_btn(
    id: (&'static str, u64),
    expanded: bool,
    on_toggle: PluginToggleExpandFn,
    ui: PluginUiText,
) -> AnyElement {
    let next = !expanded;
    UiButton::new(id)
        .ghost()
        .compact()
        .icon(if expanded {
            IconName::ChevronsDownUp
        } else {
            IconName::ChevronsUpDown
        })
        .stop_propagation()
        .label(if expanded { ui.collapse } else { ui.expand })
        .on_click(move |_, w, cx| on_toggle(next, w, cx))
        .into_any_element()
}

pub(crate) fn dismiss_btn(
    id: (&'static str, u64),
    on_dismiss: PluginDismissFn,
    tooltip: &'static str,
) -> AnyElement {
    ui_close_button(id, tooltip, move |_, w, cx| on_dismiss(w, cx))
        .stop_propagation()
        .into_any_element()
}

pub(crate) fn meta_badge(text: String, mono: Option<SharedString>, pal: &EditorialPalette) -> AnyElement {
    let mut el = div()
        .px_1p5()
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(pal.bg_inset)
        .text_xs()
        .text_color(pal.text_muted)
        .font_features(tnum_features());
    if let Some(font) = mono {
        el = el.font_family(font);
    }
    el.child(text).into_any_element()
}

pub(crate) fn tray_shell(
    pal: &EditorialPalette,
    header: impl IntoElement,
    body: impl IntoElement,
) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .px_3()
        .py_2()
        .bg(pal.bg_elev)
        .border_t_1()
        .border_color(pal.border_subtle)
        .child(header)
        .child(body)
        .into_any_element()
}

/// Render a calm full-width card-footer loading strip while an async plugin invocation is running.
pub fn render_plugin_loading_strip(
    id_seed: u64,
    plugin_id: &str,
    action_title: &str,
    elapsed_secs: u64,
    on_cancel: Option<PluginCancelFn>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let ui = ui_text(locale);
    let status_msg = format_loading_message(plugin_id, action_title, locale);

    div()
        .id(("plugin-loading-strip", id_seed))
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_2()
        .bg(pal.bg_elev)
        .border_t_1()
        .border_color(pal.border_subtle)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(IconName::LoaderCircle)
                        .with_size(px(14.0))
                        .text_color(pal.accent),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(status_msg),
                )
                .when(elapsed_secs >= 1, |d| {
                    d.child(meta_badge(format!("{elapsed_secs}s"), None, &pal))
                }),
        )
        .when_some(on_cancel, |d, cancel_cb| {
            d.child(
                UiButton::new(("plugin-loading-cancel", id_seed))
                    .ghost()
                    .compact()
                    .stop_propagation()
                    .label(ui.cancel)
                    .on_click(move |_, w, cx| cancel_cb(w, cx)),
            )
        })
        .into_any_element()
}

/// Render an inline full-width card-footer error strip with direct Settings / Retry / Dismiss actions.
#[allow(clippy::too_many_arguments)]
pub fn render_plugin_error_strip(
    id_seed: u64,
    plugin_id: &str,
    message: &str,
    needs_config: bool,
    on_open_settings: Option<PluginOpenSettingsFn>,
    on_retry: Option<PluginRerunFn>,
    on_dismiss: Option<PluginDismissFn>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let ui = ui_text(locale);
    let s = crate::i18n::t(locale);
    let plugin_name = localize_plugin_name(plugin_id, locale);
    let err_line = normalize_single_line(message, 200);

    let mut actions = div().flex().items_center().flex_wrap().gap_1p5().flex_shrink_0();
    if needs_config && let Some(open_cb) = on_open_settings {
        let pid = plugin_id.to_string();
        actions = actions.child(
            UiButton::new(("plugin-error-settings", id_seed))
                .primary()
                .compact()
                .icon(IconName::Settings)
                .stop_propagation()
                .label(ui.open_settings)
                .on_click(move |_, w, cx| open_cb(pid.clone(), w, cx)),
        );
    }
    if let Some(retry_cb) = on_retry {
        actions = actions.child(
            UiButton::new(("plugin-error-retry", id_seed))
                .secondary()
                .compact()
                .icon(IconName::RefreshCw)
                .stop_propagation()
                .label(ui.retry)
                .on_click(move |_, w, cx| retry_cb(w, cx)),
        );
    }
    if let Some(dismiss_cb) = on_dismiss {
        actions = actions.child(dismiss_btn(
            ("plugin-error-dismiss", id_seed),
            dismiss_cb,
            s.common_close,
        ));
    }

    div()
        .id(("plugin-error-strip", id_seed))
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .px_3()
        .py_2()
        .bg(pal.red_soft)
        .border_t_1()
        .border_color(pal.red.alpha(0.32))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(IconName::CircleAlert)
                        .with_size(px(14.0))
                        .text_color(pal.red),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_baseline()
                        .flex_wrap()
                        .gap_1p5()
                        .text_xs()
                        .text_color(pal.red)
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(plugin_name),
                        )
                        .child(div().min_w_0().child(err_line)),
                ),
        )
        .child(actions)
        .into_any_element()
}

pub(crate) fn render_noop_tray(
    id_seed: u64,
    plugin_name: &str,
    on_dismiss: Option<PluginDismissFn>,
    locale: Locale,
    pal: &EditorialPalette,
) -> AnyElement {
    let s = crate::i18n::t(locale);
    let ui = ui_text(locale);
    let msg = if is_zh(locale) {
        format!("{plugin_name}：{}", ui.no_output_suffix)
    } else {
        format!("{plugin_name}: {}", ui.no_output_suffix)
    };
    div()
        .w_full()
        .min_w_0()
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
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_1p5()
                .child(
                    Icon::new(IconName::Info)
                        .with_size(px(13.0))
                        .text_color(pal.text_muted),
                )
                .child(msg),
        )
        .when_some(on_dismiss, |d, cb| {
            d.child(dismiss_btn(("plugin-noop-dismiss", id_seed), cb, s.common_close))
        })
        .into_any_element()
}

pub(crate) fn render_toast_tray(
    id_seed: u64,
    plugin_name: String,
    level: ToastLevel,
    message: String,
    on_dismiss: Option<PluginDismissFn>,
    locale: Locale,
    pal: &EditorialPalette,
) -> AnyElement {
    let s = crate::i18n::t(locale);
    let (bg, fg, border_c, icon) = match level {
        ToastLevel::Info => (
            pal.accent_soft,
            pal.accent,
            pal.accent.alpha(0.32),
            IconName::Info,
        ),
        ToastLevel::Success => (
            pal.green_soft,
            pal.green,
            pal.green.alpha(0.32),
            IconName::CircleCheck,
        ),
        ToastLevel::Warning => (
            pal.amber_soft,
            pal.amber,
            pal.amber.alpha(0.32),
            IconName::TriangleAlert,
        ),
        ToastLevel::Error => (pal.red_soft, pal.red, pal.red.alpha(0.32), IconName::CircleAlert),
    };
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_2()
        .bg(bg)
        .border_t_1()
        .border_color(border_c)
        .text_xs()
        .text_color(fg)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_start()
                .gap_2()
                .child(
                    div()
                        .pt(px(1.0))
                        .flex_shrink_0()
                        .child(Icon::new(icon).with_size(px(14.0)).text_color(fg)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_baseline()
                        .flex_wrap()
                        .gap_1p5()
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(plugin_name),
                        )
                        .child(div().min_w_0().child(message)),
                ),
        )
        .when_some(on_dismiss, |d, cb| {
            d.child(dismiss_btn(("plugin-toast-dismiss", id_seed), cb, s.common_close))
        })
        .into_any_element()
}

pub(crate) fn render_gutter_tray(
    id_seed: u64,
    plugin_name: &str,
    annotations: Vec<GutterAnnotation>,
    callbacks: &PluginActionCallbacks,
    locale: Locale,
    pal: &EditorialPalette,
    mono_font: SharedString,
) -> AnyElement {
    let s = crate::i18n::t(locale);
    let ui = ui_text(locale);
    let count = annotations.len();
    let all_text = annotations
        .iter()
        .map(|ann| format!("L{}: {}", ann.line, ann.copy.as_deref().unwrap_or(&ann.text)))
        .collect::<Vec<_>>()
        .join("\n");

    let mut actions = div().flex().items_center().flex_wrap().gap_1().flex_shrink_0();
    if !annotations.is_empty() {
        actions = actions.child(copy_btn(
            ("plugin-gutter-copy-all", id_seed),
            ui.copy_all,
            all_text.clone(),
            callbacks.on_copied.clone(),
        ));
        if let Some(on_insert) = callbacks.on_insert_block.clone() {
            actions = actions.child(insert_btn(
                ("plugin-gutter-insert", id_seed),
                "text".to_string(),
                all_text,
                on_insert,
                ui.insert_below,
            ));
        }
    }
    if let Some(on_dismiss) = callbacks.on_dismiss.clone() {
        actions = actions.child(
            UiButton::new(("plugin-gutter-clear", id_seed))
                .ghost()
                .compact()
                .stop_propagation()
                .label(s.common_clear)
                .on_click(move |_, w, cx| on_dismiss(w, cx)),
        );
    }

    let header = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_secondary)
                .font_features(tnum_features())
                .child(format_gutter_header(plugin_name, count, locale)),
        )
        .child(actions);

    let body: AnyElement = if annotations.is_empty() {
        div()
            .w_full()
            .px_2p5()
            .py_2()
            .rounded(px(R_INSET))
            .bg(pal.bg_card)
            .border_1()
            .border_color(pal.border_subtle)
            .text_xs()
            .text_color(pal.text_muted)
            .child(ui.empty_gutter)
            .into_any_element()
    } else {
        let (hover_bg, active_bg, hover_border) = (
            pal.accent_soft_hover,
            pal.accent_soft_active,
            pal.accent.alpha(0.48),
        );
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_1p5()
            .children(annotations.into_iter().enumerate().map(|(idx, ann)| {
                let copy_payload = ann.copy.unwrap_or_else(|| ann.text.clone());
                let on_copied = callbacks.on_copied.clone();
                div()
                    .id(SharedString::from(format!("plugin-gutter-{id_seed}-{idx}")))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .px_2()
                    .py_0p5()
                    .rounded(px(R_CTRL_SM))
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(pal.accent.alpha(0.28))
                    .hover(move |st| st.bg(hover_bg).border_color(hover_border))
                    .active(move |a| a.bg(active_bg).border_color(hover_border))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.accent)
                    .font_features(tnum_features())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, w, cx| copy_text(copy_payload.clone(), &on_copied, w, cx))
                    .child(
                        div()
                            .font_family(mono_font.clone())
                            .text_color(pal.text_muted)
                            .child(format!("L{}", ann.line)),
                    )
                    .child(ann.text)
            }))
            .into_any_element()
    };

    tray_shell(pal, header, body)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_staged_content_tray(
    id_seed: u64,
    id_prefix: &'static str,
    icon: IconName,
    summary: String,
    content: String,
    primary_btn: Option<AnyElement>,
    callbacks: &PluginActionCallbacks,
    expanded: bool,
    locale: Locale,
    pal: &EditorialPalette,
    mono_font: SharedString,
) -> AnyElement {
    let s = crate::i18n::t(locale);
    let ui = ui_text(locale);
    let is_long = content.lines().count() > 6 || content.chars().count() > 360;
    let display_text = if expanded {
        content.clone()
    } else {
        preview_excerpt(&content, 6, 360)
    };

    let mut actions = div().flex().items_center().flex_wrap().gap_1().flex_shrink_0();
    if let Some(btn) = primary_btn {
        actions = actions.child(btn);
    }
    actions = actions.child(copy_btn(
        (id_prefix, id_seed + 1),
        ui.copy,
        content,
        callbacks.on_copied.clone(),
    ));
    if (is_long || expanded)
        && let Some(on_toggle) = callbacks.on_toggle_expand.clone()
    {
        actions = actions.child(expand_btn((id_prefix, id_seed + 2), expanded, on_toggle, ui));
    }
    if let Some(on_dismiss) = callbacks.on_dismiss.clone() {
        actions = actions.child(dismiss_btn((id_prefix, id_seed + 3), on_dismiss, s.common_close));
    }

    let header = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.green)
                .font_features(tnum_features())
                .child(Icon::new(icon).with_size(px(13.0)).text_color(pal.green))
                .child(summary),
        )
        .child(actions);

    let preview_box = div()
        .id((id_prefix, id_seed + 4))
        .w_full()
        .min_w_0()
        .px_2p5()
        .py_2()
        .rounded(px(R_INSET))
        .bg(pal.bg_card)
        .border_1()
        .border_color(pal.border_subtle)
        .font_family(mono_font)
        .text_xs()
        .text_color(pal.text_secondary)
        .child(display_text);

    let body: AnyElement = if expanded {
        preview_box
            .max_h(px(360.0))
            .overflow_y_scrollbar()
            .into_any_element()
    } else {
        preview_box.into_any_element()
    };

    tray_shell(pal, header, body)
}
