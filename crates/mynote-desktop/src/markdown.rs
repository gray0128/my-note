use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use gpui_kit::base::text::markdown_ast::Node;
use gpui_kit::base::text::{
    MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView,
};
use gpui_kit::{
    App, ElementId, ImageSource, IntoElement, ParentElement, RenderImage, SharedString, Styled,
    Window, div, img, px, rgb,
};
use image::{Frame, RgbaImage};

use crate::mermaid::MermaidTextureCache;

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
        self.blocked_image_fallback_hits
            .fetch_add(1, Ordering::Relaxed);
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

#[derive(Clone)]
struct BlockedImagePayload {
    alt: SharedString,
    url: SharedString,
}

/// Inline Markdown plugin that intercepts external/unsafe images at AST level
/// and renders an explicit blocked-resource pill instead of issuing a network request.
struct BlockedImagePlugin {
    audit: MarkdownSecurityAudit,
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
        let alt = if image.alt.trim().is_empty() {
            "外链图片".to_string()
        } else {
            image.alt.clone()
        };
        let label = format!("[已拦截外链图片: {alt}]");
        Some(
            MarkdownNode::new(
                self.name(),
                BlockedImagePayload {
                    alt: alt.into(),
                    url: image.url.clone().into(),
                },
            )
            .text(label),
        )
    }

    fn render(
        &self,
        node: &MarkdownNode,
        _window: &mut Window,
        _cx: &mut App,
    ) -> impl IntoElement {
        let text = if let Some(payload) = node.data::<BlockedImagePayload>() {
            format!("已拦截外链图片：{} ({})", payload.alt, payload.url)
        } else {
            node.as_text().to_string()
        };
        div()
            .px_2()
            .py(px(2.0))
            .rounded(px(4.0))
            .bg(rgb(0xfef3c7))
            .border_1()
            .border_color(rgb(0xf59e0b))
            .text_color(rgb(0x92400e))
            .text_xs()
            .child(text)
    }
}

/// Block Markdown plugin that renders fenced `mermaid` code blocks offline via `oxmaid` + `resvg`.
struct MermaidBlockPlugin {
    cache: MermaidTextureCache,
    max_width_px: u32,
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
        Some(
            MarkdownNode::new(self.name(), SharedString::from(code.value.clone()))
                .text(code.value.clone()),
        )
    }

    fn render(
        &self,
        node: &MarkdownNode,
        _window: &mut Window,
        _cx: &mut App,
    ) -> impl IntoElement {
        let source = node
            .data::<SharedString>()
            .map(|s| s.as_ref())
            .unwrap_or_else(|| node.as_text());
        match self.cache.render_or_cached(source, self.max_width_px) {
            Ok(rendered) => {
                // Convert 2x HiDPI raster back to logical pixels capped cleanly to container.
                let logical_w = (rendered.width_px as f32 / 1.5).clamp(160.0, 680.0);
                let logical_h =
                    (rendered.height_px as f32 * (logical_w / rendered.width_px as f32))
                        .clamp(72.0, 460.0);
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded(px(6.0))
                    .bg(rgb(0xfafafc))
                    .border_1()
                    .border_color(rgb(0xe2e8f0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x64748b))
                            .child(format!(
                                "Mermaid 离线渲染 ({}x{} px, SVG {} B)",
                                rendered.width_px, rendered.height_px, rendered.svg_bytes
                            )),
                    )
                    .child(
                        img(ImageSource::Render(rendered.image))
                            .w(px(logical_w))
                            .h(px(logical_h)),
                    )
            }
            Err(err) => div()
                .p_2()
                .rounded(px(6.0))
                .bg(rgb(0xfef2f2))
                .border_1()
                .border_color(rgb(0xfca5a5))
                .text_xs()
                .text_color(rgb(0x991b1b))
                .child(format!("Mermaid 离线渲染失败：{err}")),
        }
    }
}

/// Build a SEC-06 compliant Markdown `TextView` with raw HTML disabled, external
/// images blocked at both AST and `image_source` layers, and offline Mermaid enabled.
pub fn build_safe_markdown_view(
    id: impl Into<ElementId>,
    markdown: impl Into<SharedString>,
    mermaid_cache: MermaidTextureCache,
    audit: MarkdownSecurityAudit,
) -> TextView {
    let extensions = MarkdownExtensions::default()
        .plugin(BlockedImagePlugin {
            audit: audit.clone(),
        })
        .plugin(MermaidBlockPlugin {
            cache: mermaid_cache,
            max_width_px: 1024,
        });

    let fallback_audit = audit;
    TextView::markdown(id, markdown)
        .markdown_raw_html(false)
        .markdown_extensions(extensions)
        .selectable(true)
        .image_source(move |uri| {
            if is_blocked_image_uri(uri.as_ref()) {
                fallback_audit.record_fallback_hit();
                ImageSource::Render(transparent_placeholder_image())
            } else {
                ImageSource::Render(transparent_placeholder_image())
            }
        })
}
