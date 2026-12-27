use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use gpui_kit::base::text::markdown_ast::Node;
use gpui_kit::base::text::{
    MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView,
};
use gpui_kit::component::theme::{Theme, ThemeColor};
use gpui_kit::{
    App, ElementId, ImageSource, IntoElement, ParentElement, RenderImage, SharedString, Styled, Window, div,
    hsla, img, px, rems, rgb,
};
use image::{Frame, RgbaImage};

use crate::mermaid::MermaidTextureCache;
use crate::piclist::{PiclistImageLookup, PiclistMarkdownResolver, is_url_trusted_by_piclist};

/// Shared observability counters for SEC-06 Markdown external resource blocking.
#[derive(Clone, Default)]
pub struct MarkdownSecurityAudit {
    blocked_external_images: Arc<AtomicU64>,
    blocked_image_fallback_hits: Arc<AtomicU64>,
}

impl MarkdownSecurityAudit {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record_blocked_image(&self) {
        self.blocked_external_images.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_fallback_hit(&self) {
        self.blocked_image_fallback_hits.fetch_add(1, Ordering::Relaxed);
    }

    pub fn blocked_external_images(&self) -> u64 {
        self.blocked_external_images.load(Ordering::Relaxed)
    }

    pub fn blocked_image_fallback_hits(&self) -> u64 {
        self.blocked_image_fallback_hits.load(Ordering::Relaxed)
    }

    pub fn reset(&self) {
        self.blocked_external_images.store(0, Ordering::Relaxed);
        self.blocked_image_fallback_hits.store(0, Ordering::Relaxed);
    }
}

/// Classify whether a Markdown image URI must be blocked under SEC-06.
///
/// Desktop Markdown preview forbids any automatic network fetch (`http://`, `https://`,
/// protocol-relative `//`), local filesystem probing (`file://`), and active SVG data URIs.
pub fn is_blocked_image_uri(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("//")
        || lower.starts_with("file://")
        || lower.starts_with("ftp://")
        || lower.starts_with("javascript:")
        || lower.starts_with("data:image/svg")
    {
        return true;
    }
    // Only allow safe raster data URIs (PNG/JPEG/WebP/GIF) if ever embedded inline.
    !(lower.starts_with("data:image/png;")
        || lower.starts_with("data:image/jpeg;")
        || lower.starts_with("data:image/webp;")
        || lower.starts_with("data:image/gif;"))
}

fn transparent_placeholder_image() -> Arc<RenderImage> {
    static PLACEHOLDER: OnceLock<Arc<RenderImage>> = OnceLock::new();
    Arc::clone(PLACEHOLDER.get_or_init(|| {
        let buf = RgbaImage::from_raw(1, 1, vec![0, 0, 0, 0]).expect("1x1 transparent image");
        Arc::new(RenderImage::new(vec![Frame::new(buf)]))
    }))
}

/// Decode a safe inline `data:image/{png,jpeg,webp,gif};base64,...` URI into a
/// BGRA `gpui::RenderImage` in memory, enforcing the SEC-06 URI allowlist.
pub fn decode_inline_data_image(uri: &str) -> Option<Arc<RenderImage>> {
    let trimmed = uri.trim();
    if is_blocked_image_uri(trimmed) {
        return None;
    }
    let (meta, payload) = trimmed.split_once(',')?;
    let meta_lower = meta.to_ascii_lowercase();
    if !meta_lower.split(';').any(|part| part.trim() == "base64") {
        return None;
    }
    let clean_b64: String = payload.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if clean_b64.is_empty() {
        return None;
    }
    let bytes = B64.decode(&clean_b64).ok()?;
    let mut rgba = image::load_from_memory(&bytes).ok()?.to_rgba8();
    if rgba.width() == 0 || rgba.height() == 0 {
        return None;
    }
    // GPUI RenderImage expects BGRA byte order.
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(rgba)])))
}

/// Toggle the `index`-th (0-based) Markdown task list checkbox (`[ ]` <-> `[x]` / `[X]`)
/// outside fenced code blocks, returning `None` if `index` is out of range.
pub fn toggle_nth_task_checkbox(markdown: &str, index: usize) -> Option<String> {
    let mut seen = 0usize;
    let mut offset = 0usize;
    let mut in_fence: Option<(char, usize)> = None;
    let fm_skip = crate::frontmatter::parse_leading_frontmatter(markdown).map_or(0, |fm| fm.byte_len);

    for line in markdown.split_inclusive('\n') {
        if offset < fm_skip {
            offset += line.len();
            continue;
        }
        let line_no_eol = line.trim_end_matches(['\r', '\n']);
        let trimmed_start = line_no_eol.trim_start_matches([' ', '\t']);

        if let Some((fence_ch, fence_len)) = in_fence {
            let close_len = trimmed_start.chars().take_while(|&c| c == fence_ch).count();
            if close_len >= fence_len && trimmed_start[close_len..].trim().is_empty() {
                in_fence = None;
            }
            offset += line.len();
            continue;
        }

        if let Some(first) = trimmed_start.chars().next()
            && (first == '`' || first == '~')
        {
            let fence_len = trimmed_start.chars().take_while(|&c| c == first).count();
            if fence_len >= 3 {
                in_fence = Some((first, fence_len));
                offset += line.len();
                continue;
            }
        }

        if let Some(state_byte_rel) = find_task_checkbox_state_offset(line_no_eol) {
            if seen == index {
                let abs_pos = offset + state_byte_rel;
                let current = markdown.as_bytes()[abs_pos];
                let replacement = if current == b' ' { 'x' } else { ' ' };
                let mut out = String::with_capacity(markdown.len());
                out.push_str(&markdown[..abs_pos]);
                out.push(replacement);
                out.push_str(&markdown[abs_pos + 1..]);
                return Some(out);
            }
            seen += 1;
        }

        offset += line.len();
    }

    None
}

fn find_task_checkbox_state_offset(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = 0usize;

    // Skip indentation and optional blockquote prefixes (`>`).
    loop {
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'>' {
            i += 1;
            continue;
        }
        break;
    }

    if i >= bytes.len() {
        return None;
    }

    // Match unordered (`-`, `*`, `+`) or ordered (`1.`, `1)`) list marker.
    if matches!(bytes[i], b'-' | b'*' | b'+') {
        i += 1;
    } else if bytes[i].is_ascii_digit() {
        let start_digits = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() && (i - start_digits) < 9 {
            i += 1;
        }
        if i >= bytes.len() || !matches!(bytes[i], b'.' | b')') {
            return None;
        }
        i += 1;
    } else {
        return None;
    }

    // Require at least one space/tab after list marker.
    let ws_start = i;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i == ws_start || i + 3 > bytes.len() {
        return None;
    }

    if bytes[i] == b'['
        && matches!(bytes[i + 1], b' ' | b'x' | b'X')
        && bytes[i + 2] == b']'
        && (i + 3 == bytes.len() || matches!(bytes[i + 3], b' ' | b'\t'))
    {
        Some(i + 1)
    } else {
        None
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_none() || max_chars <= 3 {
        prefix
    } else {
        let mut trimmed: String = text.chars().take(max_chars - 3).collect();
        trimmed.push_str("...");
        trimmed
    }
}

fn resolve_theme(forced_dark: Option<bool>, cx: &App) -> (bool, ThemeColor) {
    match (forced_dark, cx.try_global::<Theme>()) {
        (Some(dark), Some(theme)) if theme.mode.is_dark() == dark => (dark, theme.colors),
        (Some(dark), _) => (
            dark,
            if dark {
                *ThemeColor::dark()
            } else {
                *ThemeColor::light()
            },
        ),
        (None, Some(theme)) => (theme.mode.is_dark(), theme.colors),
        (None, None) => (false, *ThemeColor::light()),
    }
}

#[derive(Clone)]
struct BlockedImagePayload {
    alt: SharedString,
    url: SharedString,
}

/// Inline Markdown plugin that intercepts external/unsafe images at AST level
/// and renders an explicit blocked-resource pill instead of issuing a network request.
struct BlockedImagePlugin {
    audit: MarkdownSecurityAudit,
    forced_dark: Option<bool>,
    locale: crate::prefs::Locale,
}

impl MarkdownPlugin for BlockedImagePlugin {
    fn is_block(&self) -> bool {
        false
    }

    fn name(&self) -> &str {
        "mynote-blocked-image"
    }

    fn parse(&self, node: &Node, _cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Image(image) = node else {
            return None;
        };
        if !is_blocked_image_uri(&image.url) {
            return None;
        }
        self.audit.record_blocked_image();
        let s = crate::i18n::t(self.locale);
        let alt = if image.alt.trim().is_empty() {
            s.block_ext_img_label.to_string()
        } else {
            image.alt.clone()
        };
        let label = crate::i18n::format_placeholders(s.block_ext_img_blocked, &[("alt", &alt)]);
        Some(
            MarkdownNode::new(
                self.name(),
                BlockedImagePayload {
                    alt: alt.into(),
                    url: truncate_chars(image.url.trim(), 64).into(),
                },
            )
            .text(label),
        )
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (is_dark, colors) = resolve_theme(self.forced_dark, cx);
        let s = crate::i18n::t(self.locale);
        let text = if let Some(payload) = node.data::<BlockedImagePayload>() {
            let reason_url = truncate_chars(payload.url.as_ref(), 64);
            crate::i18n::format_placeholders(
                s.block_ext_img_tooltip,
                &[("url", payload.alt.as_ref()), ("reason", reason_url.as_ref())],
            )
        } else {
            node.as_text().to_string()
        };
        div()
            .px_2()
            .py(px(2.0))
            .rounded(px(4.0))
            .bg(colors.warning.opacity(if is_dark { 0.14 } else { 0.12 }))
            .border_1()
            .border_color(colors.warning.opacity(if is_dark { 0.40 } else { 0.50 }))
            .text_color(colors.foreground)
            .text_xs()
            .child(text)
    }
}

/// Block Markdown plugin that renders fenced `mermaid` code blocks offline via `oxmaid` + `resvg`.
struct MermaidBlockPlugin {
    cache: MermaidTextureCache,
    max_width_px: u32,
    forced_dark: Option<bool>,
    explicit_palette: Option<crate::theme::EditorialPalette>,
    locale: crate::prefs::Locale,
}

impl MarkdownPlugin for MermaidBlockPlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "mynote-offline-mermaid"
    }

    fn parse(&self, node: &Node, _cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Code(code) = node else {
            return None;
        };
        let lang = code.lang.as_deref()?.trim();
        if !lang.eq_ignore_ascii_case("mermaid") {
            return None;
        }
        Some(MarkdownNode::new(self.name(), SharedString::from(code.value.clone())).text(code.value.clone()))
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (is_dark, colors) = resolve_theme(self.forced_dark, cx);
        let outline = if is_dark {
            hsla(0., 0., 1., 0.1)
        } else {
            hsla(0., 0., 0., 0.1)
        };
        let source = node
            .data::<SharedString>()
            .map(|s| s.as_ref())
            .unwrap_or_else(|| node.as_text());
        match self
            .cache
            .render_or_cached_themed(source, self.max_width_px, is_dark)
        {
            Ok(rendered) => {
                let scale = rendered.scale_factor.max(0.5);
                let nat_w = rendered.width_px as f32 / scale;
                let nat_h = rendered.height_px as f32 / scale;
                let fit = (680.0 / nat_w).min(520.0 / nat_h).min(1.0);
                let logical_w = (nat_w * fit).max(1.0);
                let logical_h = (nat_h * fit).max(1.0);
                let card_bg = self.explicit_palette.map(|p| p.bg_inset).unwrap_or_else(|| {
                    if is_dark {
                        rgb(0x131210).into()
                    } else {
                        rgb(0xfaf8f4).into()
                    }
                });
                div()
                    .flex()
                    .flex_col()
                    .p_2()
                    .rounded(px(6.0))
                    .bg(card_bg)
                    .border_1()
                    .border_color(outline)
                    .child(
                        img(ImageSource::Render(rendered.image))
                            .w(px(logical_w))
                            .h(px(logical_h)),
                    )
            }
            Err(err) => {
                let s = crate::i18n::t(self.locale);
                div()
                    .p_2()
                    .rounded(px(6.0))
                    .bg(colors.danger.opacity(0.12))
                    .border_1()
                    .border_color(colors.danger.opacity(0.45))
                    .text_xs()
                    .text_color(colors.foreground)
                    .child(crate::i18n::format_placeholders(
                        s.mermaid_render_failed,
                        &[("err", &err)],
                    ))
            }
        }
    }
}

#[derive(Clone)]
struct PiclistImagePayload {
    alt: SharedString,
    url: SharedString,
}

/// Inline Markdown plugin that renders allowlisted PicList images via the local Daemon proxy
/// and bounded 32 MiB RAM texture cache exclusively on unlocked Tier 1 Markdown blocks.
struct PiclistImagePlugin {
    resolver: PiclistMarkdownResolver,
    forced_dark: Option<bool>,
    explicit_palette: Option<crate::theme::EditorialPalette>,
    locale: crate::prefs::Locale,
}

impl MarkdownPlugin for PiclistImagePlugin {
    fn is_block(&self) -> bool {
        false
    }

    fn name(&self) -> &str {
        "mynote-piclist-image"
    }

    fn parse(&self, node: &Node, _cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Image(image) = node else {
            return None;
        };
        let trimmed_url = image.url.trim();
        if !is_url_trusted_by_piclist(trimmed_url, self.resolver.trusted_hosts()) {
            return None;
        }
        let is_zh = matches!(self.locale, crate::prefs::Locale::ZhCn);
        let alt = if image.alt.trim().is_empty() {
            if is_zh { "图床图片" } else { "Image" }.to_string()
        } else {
            image.alt.clone()
        };
        let label = format!("![{alt}]({trimmed_url})");
        Some(
            MarkdownNode::new(
                self.name(),
                PiclistImagePayload {
                    alt: alt.into(),
                    url: trimmed_url.to_string().into(),
                },
            )
            .text(label),
        )
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (is_dark, colors) = resolve_theme(self.forced_dark, cx);
        let outline = if is_dark {
            hsla(0.0, 0.0, 1.0, 0.12)
        } else {
            hsla(0.0, 0.0, 0.0, 0.09)
        };
        let Some(payload) = node.data::<PiclistImagePayload>().cloned() else {
            return div().into_any_element();
        };

        match self.resolver.resolve(payload.url.as_ref()) {
            PiclistImageLookup::TrustedReady { image, width, height } => {
                let nat_w = (width.max(1)) as f32;
                let nat_h = (height.max(1)) as f32;
                let fit = (680.0 / nat_w).min(520.0 / nat_h).min(1.0);
                let logical_w = (nat_w * fit).max(1.0);
                let logical_h = (nat_h * fit).max(1.0);
                let card_bg = self.explicit_palette.map(|p| p.bg_inset).unwrap_or_else(|| {
                    if is_dark {
                        rgb(0x131210).into()
                    } else {
                        rgb(0xfaf8f4).into()
                    }
                });
                div()
                    .my_1()
                    .p_1p5()
                    .rounded(px(6.0))
                    .bg(card_bg)
                    .border_1()
                    .border_color(outline)
                    .child(img(ImageSource::Render(image)).w(px(logical_w)).h(px(logical_h)))
                    .into_any_element()
            }
            PiclistImageLookup::TrustedLoading => {
                let loading_msg = if matches!(self.locale, crate::prefs::Locale::ZhCn) {
                    format!("[正在加载 PicList 图片: {}…]", payload.alt)
                } else {
                    format!("[Loading PicList image: {}…]", payload.alt)
                };
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.0))
                    .bg(colors.muted.opacity(0.35))
                    .border_1()
                    .border_color(outline)
                    .text_xs()
                    .text_color(colors.muted_foreground)
                    .child(loading_msg)
                    .into_any_element()
            }
            PiclistImageLookup::TrustedFailed(err) => {
                let short_err = truncate_chars(&err, 48);
                let failed_msg = if matches!(self.locale, crate::prefs::Locale::ZhCn) {
                    format!("[PicList 图片加载失败: {} ({short_err})]", payload.alt)
                } else {
                    format!("[PicList image failed: {} ({short_err})]", payload.alt)
                };
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.0))
                    .bg(colors.warning.opacity(0.14))
                    .border_1()
                    .border_color(colors.warning.opacity(0.45))
                    .text_xs()
                    .text_color(colors.foreground)
                    .child(failed_msg)
                    .into_any_element()
            }
            PiclistImageLookup::Untrusted => {
                let blocked_msg = if matches!(self.locale, crate::prefs::Locale::ZhCn) {
                    format!("[已拦截外链图片: {}]", payload.alt)
                } else {
                    format!("[Blocked external image: {}]", payload.alt)
                };
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(px(4.0))
                    .bg(colors.warning.opacity(0.14))
                    .text_xs()
                    .text_color(colors.foreground)
                    .child(blocked_msg)
                    .into_any_element()
            }
        }
    }
}

/// Block Markdown plugin that renders YAML frontmatter mappings as an editorial metadata panel.
struct MynoteFrontmatterPlugin {
    forced_dark: Option<bool>,
    explicit_palette: Option<crate::theme::EditorialPalette>,
    locale: crate::prefs::Locale,
}

impl MarkdownPlugin for MynoteFrontmatterPlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "mynote-frontmatter"
    }

    fn parse(&self, node: &Node, _cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Yaml(yaml) = node else {
            return None;
        };
        let fields = crate::frontmatter::parse_yaml_frontmatter_body(&yaml.value)?;
        let fm = crate::frontmatter::ParsedFrontmatter {
            byte_len: yaml.value.len(),
            fields,
            raw_yaml: yaml.value.clone(),
        };
        let plain = fm
            .fields
            .iter()
            .map(|f| format!("{}: {}", f.key, f.value.display_plain()))
            .collect::<Vec<_>>()
            .join("\n");
        Some(MarkdownNode::new(self.name(), fm).text(plain))
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (is_dark, _) = resolve_theme(self.forced_dark, cx);
        let pal = self
            .explicit_palette
            .unwrap_or_else(|| crate::theme::EditorialPalette::for_dark(is_dark));
        let Some(fm) = node.data::<crate::frontmatter::ParsedFrontmatter>() else {
            return div().into_any_element();
        };
        let mut id_hash = 0xcbf2_9ce4_8422_2325u64;
        for b in fm.raw_yaml.bytes() {
            id_hash ^= u64::from(b);
            id_hash = id_hash.wrapping_mul(0x0100_0000_01b3);
        }
        crate::frontmatter::render_frontmatter_panel(
            SharedString::from(format!("md-fm-static-{id_hash:x}")),
            fm,
            true,
            &pal,
            self.locale,
            None,
            None,
            cx,
        )
    }
}

/// Build the `TextViewStyle` for a given [`crate::theme::EditorialPalette`] and prose `body_px`,
/// honoring both `EditorialWarm` and `QuartzCool` in Light and Dark modes.
///
/// When `suppress_code_block_actions` is `true`, fenced code blocks render as seamless flat
/// surfaces without an inner border so outer frames (e.g. `DeclarativeView::Code`) avoid double boxes.
pub fn markdown_text_view_style_for_palette_with_body_px(
    pal: &crate::theme::EditorialPalette,
    suppress_code_block_actions: bool,
    body_px: f32,
) -> gpui_kit::base::text::TextViewStyle {
    let (inline_code_fg, inline_code_bg, _) = crate::typography::inline_code_colors(pal);
    let mut tv_style = gpui_kit::base::text::TextViewStyle::default()
        .with_foreground(pal.text)
        .with_muted_foreground(pal.text_muted)
        .with_link(pal.accent)
        .with_link_hover(pal.border_focus)
        .with_code_background(pal.bg_inset)
        .with_border(if suppress_code_block_actions {
            gpui_kit::transparent_black()
        } else {
            pal.border
        })
        .with_dark(pal.is_dark)
        .with_paragraph_gap(rems(crate::typography::PARAGRAPH_GAP_REMS))
        .with_heading(move |level| crate::typography::markdown_heading_style_for_body(level, body_px))
        .with_inline_code(gpui_kit::HighlightStyle {
            color: Some(inline_code_fg),
            background_color: Some(inline_code_bg),
            ..Default::default()
        })
        .with_inline_code_style(crate::typography::inline_code_pill_style(pal))
        .with_blockquote_style(crate::typography::markdown_blockquote_style(pal))
        .with_table_cell(crate::typography::markdown_table_cell_style());
    if suppress_code_block_actions {
        let flat_code_style = gpui_kit::StyleRefinement::default()
            .bg(pal.bg_inset)
            .border_0()
            .rounded_none()
            .px(px(12.0))
            .py(px(10.0));
        tv_style = tv_style.with_code_block(flat_code_style);
    }
    tv_style
}

/// Build the `TextViewStyle` for a given [`crate::theme::EditorialPalette`] at the default
/// card body size (`SIZE_BODY = 14px`).
pub fn markdown_text_view_style_for_palette(
    pal: &crate::theme::EditorialPalette,
    suppress_code_block_actions: bool,
) -> gpui_kit::base::text::TextViewStyle {
    markdown_text_view_style_for_palette_with_body_px(
        pal,
        suppress_code_block_actions,
        crate::typography::SIZE_BODY,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_safe_markdown_view_inner(
    id: impl Into<ElementId>,
    markdown: impl Into<SharedString>,
    mermaid_cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
    forced_dark: Option<bool>,
    explicit_palette: Option<crate::theme::EditorialPalette>,
    locale: crate::prefs::Locale,
    piclist: Option<PiclistMarkdownResolver>,
    suppress_code_block_actions: bool,
    body_px: f32,
) -> TextView {
    let effective_forced_dark = explicit_palette.map(|p| p.is_dark).or(forced_dark);
    let mut extensions = MarkdownExtensions::default().frontmatter();
    if let Some(resolver) = piclist {
        extensions = extensions.plugin(PiclistImagePlugin {
            resolver,
            forced_dark: effective_forced_dark,
            explicit_palette,
            locale,
        });
    }
    let extensions = extensions
        .plugin(MynoteFrontmatterPlugin {
            forced_dark: effective_forced_dark,
            explicit_palette,
            locale,
        })
        .plugin(BlockedImagePlugin {
            audit: audit.clone(),
            forced_dark: effective_forced_dark,
            locale,
        })
        .plugin(MermaidBlockPlugin {
            cache: mermaid_cache,
            max_width_px: 1024,
            forced_dark: effective_forced_dark,
            explicit_palette,
            locale,
        });

    let fallback_audit = audit;
    let pal = explicit_palette
        .unwrap_or_else(|| crate::theme::EditorialPalette::for_dark(forced_dark.unwrap_or(false)));
    let tv_style =
        markdown_text_view_style_for_palette_with_body_px(&pal, suppress_code_block_actions, body_px);
    let mut tv = TextView::markdown(id, markdown)
        .style(tv_style)
        .markdown_raw_html(false)
        .markdown_extensions(extensions)
        .selectable(true)
        .image_source(move |uri| {
            let raw = uri.as_ref();
            if is_blocked_image_uri(raw) {
                fallback_audit.record_fallback_hit();
                ImageSource::Render(transparent_placeholder_image())
            } else {
                ImageSource::Render(
                    decode_inline_data_image(raw).unwrap_or_else(transparent_placeholder_image),
                )
            }
        });
    if suppress_code_block_actions {
        tv = tv.code_block_actions(|_, _, _| div().into_any_element());
    }
    tv
}

/// Build a SEC-06 compliant Markdown `TextView` styled explicitly from the active
/// [`crate::theme::EditorialPalette`] (accurately supporting both `EditorialWarm` and
/// `QuartzCool` across Light and Dark modes).
///
/// Pass `suppress_code_block_actions = true` when embedding inside a single-frame code viewer
/// (`DeclarativeView::Code`) so duplicate built-in Copy buttons and nested borders are suppressed.
pub fn build_safe_markdown_view_with_palette(
    id: impl Into<ElementId>,
    markdown: impl Into<SharedString>,
    mermaid_cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
    pal: &crate::theme::EditorialPalette,
    locale: crate::prefs::Locale,
    suppress_code_block_actions: bool,
) -> TextView {
    build_safe_markdown_view_inner(
        id,
        markdown,
        mermaid_cache,
        audit,
        Some(pal.is_dark),
        Some(*pal),
        locale,
        None,
        suppress_code_block_actions,
        crate::typography::SIZE_BODY,
    )
}

/// Build a SEC-06 compliant Markdown `TextView` with raw HTML disabled, external
/// images blocked at both AST and `image_source` layers, and offline Mermaid enabled.
///
/// Resolves dark/light theme dynamically from `cx.theme()` during rendering.
pub fn build_safe_markdown_view(
    id: impl Into<ElementId>,
    markdown: impl Into<SharedString>,
    mermaid_cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
) -> TextView {
    build_safe_markdown_view_inner(
        id,
        markdown,
        mermaid_cache,
        audit,
        None,
        None,
        crate::prefs::Locale::En,
        None,
        false,
        crate::typography::SIZE_BODY,
    )
}

pub fn build_safe_markdown_view_localized(
    id: impl Into<ElementId>,
    markdown: impl Into<SharedString>,
    mermaid_cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
    locale: crate::prefs::Locale,
) -> TextView {
    build_safe_markdown_view_inner(
        id,
        markdown,
        mermaid_cache,
        audit,
        None,
        None,
        locale,
        None,
        false,
        crate::typography::SIZE_BODY,
    )
}

/// Theme-explicit variant of [`build_safe_markdown_view`].
pub fn build_safe_markdown_view_themed(
    id: impl Into<ElementId>,
    markdown: impl Into<SharedString>,
    mermaid_cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
    is_dark: bool,
) -> TextView {
    build_safe_markdown_view_themed_localized(
        id,
        markdown,
        mermaid_cache,
        audit,
        is_dark,
        crate::prefs::Locale::En,
    )
}

/// Theme-explicit and locale-aware variant of [`build_safe_markdown_view`].
pub fn build_safe_markdown_view_themed_localized(
    id: impl Into<ElementId>,
    markdown: impl Into<SharedString>,
    mermaid_cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
    is_dark: bool,
    locale: crate::prefs::Locale,
) -> TextView {
    build_safe_markdown_view_inner(
        id,
        markdown,
        mermaid_cache,
        audit,
        Some(is_dark),
        None,
        locale,
        None,
        false,
        crate::typography::SIZE_BODY,
    )
}

/// Palette-explicit, locale-aware Markdown `TextView` with optional allowlisted PicList image
/// proxy rendering and custom prose `body_px` heading scale (e.g. `SIZE_READER` in Focus Reader).
#[allow(clippy::too_many_arguments)]
pub fn build_safe_markdown_view_with_piclist_and_body_px(
    id: impl Into<ElementId>,
    markdown: impl Into<SharedString>,
    mermaid_cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
    pal: &crate::theme::EditorialPalette,
    locale: crate::prefs::Locale,
    piclist: Option<PiclistMarkdownResolver>,
    body_px: f32,
) -> TextView {
    build_safe_markdown_view_inner(
        id,
        markdown,
        mermaid_cache,
        audit,
        Some(pal.is_dark),
        Some(*pal),
        locale,
        piclist,
        false,
        body_px,
    )
}

/// Palette-explicit, locale-aware Markdown `TextView` with optional allowlisted PicList image
/// proxy rendering for unlocked Tier 1 `markdown` / `md` blocks at `SIZE_BODY` (`14px`).
pub fn build_safe_markdown_view_with_piclist(
    id: impl Into<ElementId>,
    markdown: impl Into<SharedString>,
    mermaid_cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
    pal: &crate::theme::EditorialPalette,
    locale: crate::prefs::Locale,
    piclist: Option<PiclistMarkdownResolver>,
) -> TextView {
    build_safe_markdown_view_with_piclist_and_body_px(
        id,
        markdown,
        mermaid_cache,
        audit,
        pal,
        locale,
        piclist,
        crate::typography::SIZE_BODY,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Valid 1x1 transparent PNG bytes.
    const TINY_PNG_BYTES: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00,
        0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00,
        0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01,
        0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    #[test]
    fn decode_inline_data_image_accepts_raster_and_rejects_svg_or_external() {
        let valid_uri = format!("data:image/png;base64,{}", B64.encode(TINY_PNG_BYTES));
        let rendered = decode_inline_data_image(&valid_uri).expect("decodes valid png data uri");
        assert_eq!(rendered.as_bytes(0).unwrap().len(), 4);

        assert!(decode_inline_data_image("https://example.com/a.png").is_none());
        assert!(decode_inline_data_image("data:image/svg+xml;base64,PHN2Zy8+").is_none());
        assert!(decode_inline_data_image("data:image/png;base64,!!!invalid!!!").is_none());
        assert!(decode_inline_data_image("data:image/png;utf8,hello").is_none());
    }

    #[test]
    fn toggle_nth_task_checkbox_toggles_expected_item_and_skips_code_fences() {
        let md = concat!(
            "# Tasks\n",
            "```markdown\n",
            "- [ ] inside fence should be ignored\n",
            "```\n",
            "- [ ] first task\n",
            "  * [x] second task\n",
            "1. [X] third task\n",
            "> - [ ] fourth quoted task\n"
        );

        let toggled0 = toggle_nth_task_checkbox(md, 0).expect("toggle index 0");
        assert!(toggled0.contains("- [x] first task"));
        assert!(toggled0.contains("- [ ] inside fence should be ignored"));

        let toggled1 = toggle_nth_task_checkbox(md, 1).expect("toggle index 1");
        assert!(toggled1.contains("  * [ ] second task"));

        let toggled2 = toggle_nth_task_checkbox(md, 2).expect("toggle index 2");
        assert!(toggled2.contains("1. [ ] third task"));

        let toggled3 = toggle_nth_task_checkbox(md, 3).expect("toggle index 3");
        assert!(toggled3.contains("> - [x] fourth quoted task"));

        assert!(toggle_nth_task_checkbox(md, 4).is_none());
    }

    #[test]
    fn truncate_chars_caps_blocked_urls_at_64_chars() {
        let long = format!("https://example.invalid/{}", "a".repeat(80));
        let truncated = truncate_chars(&long, 64);
        assert_eq!(truncated.chars().count(), 64);
        assert!(truncated.ends_with("..."));
        assert_eq!(truncate_chars("https://a.test/x.png", 64), "https://a.test/x.png");
    }
}
