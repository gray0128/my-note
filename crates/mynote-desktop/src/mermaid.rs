use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::{App, RenderImage, Window};
use image::{Frame, RgbaImage};
use resvg::tiny_skia::Pixmap;
use resvg::usvg;

/// Output of a pure-Rust offline Mermaid render pass.
#[derive(Clone)]
pub struct RenderedMermaid {
    pub image: Arc<RenderImage>,
    pub width_px: u32,
    pub height_px: u32,
    pub svg_bytes: usize,
    pub pixel_bytes: usize,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TextureCacheStats {
    pub entry_count: usize,
    pub total_pixel_bytes: usize,
    pub evictions: u64,
}

/// Pure-Rust offline Mermaid diagram renderer backed by `oxmaid` (zero deps).
pub fn render_mermaid_svg(source: &str) -> Result<String, String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("Mermaid 图表源码为空".to_string());
    }
    oxmaid::render(trimmed).map_err(|err| format!("oxmaid 渲染失败: {err}"))
}

fn shared_font_resolver() -> &'static usvg::FontdbResolver {
    static FONT_RESOLVER: OnceLock<usvg::FontdbResolver> = OnceLock::new();
    FONT_RESOLVER.get_or_init(|| {
        usvg::FontdbResolver::new(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            db
        })
    })
}

/// Rasterize an offline SVG string into a BGRA `gpui::RenderImage` in memory.
///
/// Explicitly disables external resource loading (`image_href` resolvers return `None`)
/// so SVG payloads can never trigger network or filesystem reads.
pub fn rasterize_svg_to_render_image(
    svg: &str,
    max_width_px: u32,
) -> Result<RenderedMermaid, String> {
    let mut opt = usvg::Options::default();
    opt.resources_dir = None;
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
        font: shared_font_resolver(),
    };

    let tree = usvg::Tree::from_str(svg, &opt, &resolvers)
        .map_err(|err| format!("SVG 解析失败: {err}"))?;
    let size = tree.size();
    let src_w = size.width().max(1.0);
    let src_h = size.height().max(1.0);

    // Render at 2x when small for crisp HiDPI text, clamped to max_width_px.
    let desired_scale = (max_width_px as f32 / src_w).clamp(0.5, 2.0);
    let out_w = ((src_w * desired_scale).ceil() as u32).clamp(1, max_width_px.max(64));
    let out_h = ((src_h * desired_scale).ceil() as u32).clamp(1, 2048);

    let mut pixmap = Pixmap::new(out_w, out_h)
        .ok_or_else(|| format!("无法分配 {out_w}x{out_h} 光栅缓冲区"))?;
    // White-neutral card canvas so dark strokes stay legible regardless of SVG transparency.
    pixmap.fill(resvg::tiny_skia::Color::from_rgba8(250, 250, 252, 255));

    let transform = usvg::Transform::from_scale(out_w as f32 / src_w, out_h as f32 / src_h);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // GPUI RenderImage stores BGRA bytes; unpremultiply RGBA and swap R <-> B.
    let raw = pixmap.data();
    let mut bgra = Vec::with_capacity(raw.len());
    for chunk in raw.chunks_exact(4) {
        let a = chunk[3];
        let (r, g, b) = if a == 0 || a == 255 {
            (chunk[0], chunk[1], chunk[2])
        } else {
            let af = a as f32 / 255.0;
            (
                ((chunk[0] as f32 / af).min(255.0)) as u8,
                ((chunk[1] as f32 / af).min(255.0)) as u8,
                ((chunk[2] as f32 / af).min(255.0)) as u8,
            )
        };
        bgra.push(b);
        bgra.push(g);
        bgra.push(r);
        bgra.push(a);
    }

    let pixel_bytes = bgra.len();
    let img_buf = RgbaImage::from_raw(out_w, out_h, bgra)
        .ok_or_else(|| "构造 BGRA 图像缓冲失败".to_string())?;
    let render_image = Arc::new(RenderImage::new(vec![Frame::new(img_buf)]));

    Ok(RenderedMermaid {
        image: render_image,
        width_px: out_w,
        height_px: out_h,
        svg_bytes: svg.len(),
        pixel_bytes,
    })
}

/// Cache of rendered offline Mermaid textures that can be evicted synchronously on vault lock.
#[derive(Clone, Default)]
pub struct MermaidTextureCache {
    inner: Arc<Mutex<CacheInner>>,
}

#[derive(Default)]
struct CacheInner {
    entries: HashMap<u64, Result<RenderedMermaid, String>>,
    evictions: u64,
}

impl MermaidTextureCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn key_for(source: &str, max_width_px: u32) -> u64 {
        let mut hasher = DefaultHasher::new();
        source.hash(&mut hasher);
        max_width_px.hash(&mut hasher);
        hasher.finish()
    }

    pub fn render_or_cached(
        &self,
        source: &str,
        max_width_px: u32,
    ) -> Result<RenderedMermaid, String> {
        let key = Self::key_for(source, max_width_px);
        if let Some(hit) = self.inner.lock().unwrap().entries.get(&key).cloned() {
            return hit;
        }
        let result = render_mermaid_svg(source)
            .and_then(|svg| rasterize_svg_to_render_image(&svg, max_width_px));
        self.inner
            .lock()
            .unwrap()
            .entries
            .insert(key, result.clone());
        result
    }

    /// Evict all cached Mermaid textures and release them from GPUI's GPU image atlas.
    ///
    /// Mirrors the vault-lock contract in `docs/gpui-desktop.md`: locking the vault
    /// must immediately drop every rendered diagram texture.
    pub fn evict_all(&self, window: Option<&mut Window>, cx: &mut App) -> usize {
        let drained: Vec<Arc<RenderImage>> = {
            let mut guard = self.inner.lock().unwrap();
            let images = guard
                .entries
                .drain()
                .filter_map(|(_, res)| res.ok().map(|rendered| rendered.image))
                .collect::<Vec<_>>();
            guard.evictions += images.len() as u64;
            images
        };
        let count = drained.len();
        match window {
            Some(win) => {
                for image in drained {
                    let _ = win.drop_image(image);
                }
            }
            None => {
                for image in drained {
                    cx.drop_image(image, None);
                }
            }
        }
        count
    }

    pub fn stats(&self) -> TextureCacheStats {
        let guard = self.inner.lock().unwrap();
        let mut entry_count = 0;
        let mut total_pixel_bytes = 0;
        for res in guard.entries.values() {
            if let Ok(rendered) = res {
                entry_count += 1;
                total_pixel_bytes += rendered.pixel_bytes;
            }
        }
        TextureCacheStats {
            entry_count,
            total_pixel_bytes,
            evictions: guard.evictions,
        }
    }
}
