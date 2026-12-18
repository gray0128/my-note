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
    pub scale_factor: f32,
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
        return Err("Mermaid diagram source is empty".to_string());
    }
    oxmaid::render(trimmed).map_err(|err| format!("oxmaid render failed: {err}"))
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

/// Pre-warm the system font database on a background thread so first Mermaid render
/// avoids blocking the UI thread.
pub fn prewarm_font_resolver() {
    static PREWARMED: OnceLock<()> = OnceLock::new();
    PREWARMED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("mermaid-font-prewarm".to_string())
            .spawn(|| {
                let _ = shared_font_resolver();
            });
    });
}

fn parse_hex_color(token: &str) -> Option<(u8, u8, u8)> {
    let hex = token.strip_prefix('#')?;
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
            Some((r * 17, g * 17, b * 17))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b))
        }
        _ => None,
    }
}

fn parse_rgb_fn(token: &str) -> Option<(u8, u8, u8, Option<String>)> {
    let lower = token.trim().to_ascii_lowercase();
    let (is_rgba, inner) = if let Some(rest) = lower.strip_prefix("rgba(") {
        (true, rest.strip_suffix(')')?)
    } else if let Some(rest) = lower.strip_prefix("rgb(") {
        (false, rest.strip_suffix(')')?)
    } else {
        return None;
    };
    let parts: Vec<&str> = inner.split(',').map(|s| s.trim()).collect();
    if (is_rgba && parts.len() != 4) || (!is_rgba && parts.len() != 3) {
        return None;
    }
    let r = parts[0].parse::<u8>().ok()?;
    let g = parts[1].parse::<u8>().ok()?;
    let b = parts[2].parse::<u8>().ok()?;
    let alpha = if is_rgba {
        Some(parts[3].to_string())
    } else {
        None
    };
    Some((r, g, b, alpha))
}

fn remap_rgb_for_dark(r: u8, g: u8, b: u8, is_bg_prop: bool) -> Option<&'static str> {
    match (r, g, b) {
        // Explicit Mermaid/oxmaid light-theme palette entries.
        (236, 236, 255) | (236, 236, 254) => Some("#2B2A33"),
        (255, 255, 222) | (251, 251, 255) | (233, 233, 241) => Some("#24231F"),
        (255, 245, 173) => Some("#3B3318"),
        (147, 112, 219) => Some("#9F82E2"),
        (170, 170, 51) => Some("#B4B44B"),
        (40, 37, 61) => Some("#8E86B8"),
        _ => {
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let chroma = max_c - min_c;
            let lum =
                (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0;
            if chroma < 48 && lum < 0.25 {
                if lum < 0.05 {
                    Some("#E8E4DC")
                } else {
                    Some("#E2DDD5")
                }
            } else if chroma < 48 && lum <= 0.65 {
                // Mid-grays (e.g. #444 / #555) would sink to ~1.8:1 on dark canvas; lift to readable muted ink.
                Some("#A8A298")
            } else if chroma < 48 && lum > 0.85 {
                if is_bg_prop {
                    Some("#131210")
                } else {
                    Some("#262421")
                }
            } else if chroma >= 48 && lum > 0.72 {
                // Bright pastel fills (e.g. #cce5ff / #fff3cd) would clash with remapped light text (#E8E4DC).
                // Darken them into muted Obsidian Carbon tints so light labels stay >= 7:1 readable.
                if b >= r && b >= g {
                    Some("#1F2F42")
                } else if r >= g && g >= b {
                    Some("#3B311C")
                } else if g >= r && g >= b {
                    Some("#1D3329")
                } else {
                    Some("#3A2429")
                }
            } else {
                None
            }
        }
    }
}

fn remap_css_value_colors(val: &str, is_bg_prop: bool) -> String {
    let bytes = val.as_bytes();
    let mut out = String::with_capacity(val.len());
    let mut i = 0;

    while i < bytes.len() {
        // Hex color token: #RGB or #RRGGBB
        if bytes[i] == b'#' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_hexdigit() {
                j += 1;
            }
            let token = &val[i..j];
            if let Some((r, g, b)) = parse_hex_color(token) {
                if let Some(mapped) = remap_rgb_for_dark(r, g, b, is_bg_prop) {
                    out.push_str(mapped);
                    i = j;
                    continue;
                }
            }
            out.push_str(token);
            i = j;
            continue;
        }

        // rgb(...) or rgba(...)
        if bytes[i].is_ascii_alphabetic() {
            let rest = &val[i..];
            let lower_prefix = rest
                .get(..5)
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if lower_prefix.starts_with("rgb(") || lower_prefix.starts_with("rgba(") {
                if let Some(close_rel) = rest.find(')') {
                    let token = &rest[..=close_rel];
                    if let Some((r, g, b, alpha)) = parse_rgb_fn(token) {
                        if let Some(mapped_hex) = remap_rgb_for_dark(r, g, b, is_bg_prop) {
                            if let Some(a) = alpha {
                                if let Some((mr, mg, mb)) = parse_hex_color(mapped_hex) {
                                    out.push_str(&format!("rgba({mr}, {mg}, {mb}, {a})"));
                                    i += close_rel + 1;
                                    continue;
                                }
                            } else {
                                out.push_str(mapped_hex);
                                i += close_rel + 1;
                                continue;
                            }
                        }
                    }
                }
            }

            // Identifier token (check exact standalone named colors `black` / `white`).
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-' || bytes[j] == b'_') {
                j += 1;
            }
            let ident = &val[i..j];
            let prev_is_ident = i > 0
                && (bytes[i - 1].is_ascii_alphanumeric()
                    || bytes[i - 1] == b'-'
                    || bytes[i - 1] == b'_');
            if !prev_is_ident && ident.eq_ignore_ascii_case("black") {
                out.push_str("#E8E4DC");
            } else if !prev_is_ident && ident.eq_ignore_ascii_case("white") {
                out.push_str(if is_bg_prop { "#1C1B19" } else { "#262421" });
            } else {
                out.push_str(ident);
            }
            i = j;
            continue;
        }

        let ch = val[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn remap_css_declarations(decls: &str) -> String {
    let mut out = String::with_capacity(decls.len());
    for (idx, chunk) in decls.split(';').enumerate() {
        if idx > 0 {
            out.push(';');
        }
        if let Some((prop, val)) = chunk.split_once(':') {
            let prop_trim = prop.trim();
            if prop_trim.eq_ignore_ascii_case("flood-color") {
                out.push_str(chunk);
                continue;
            }
            let is_color_prop = prop_trim.eq_ignore_ascii_case("fill")
                || prop_trim.eq_ignore_ascii_case("stroke")
                || prop_trim.eq_ignore_ascii_case("color")
                || prop_trim.eq_ignore_ascii_case("stop-color")
                || prop_trim.eq_ignore_ascii_case("background")
                || prop_trim.eq_ignore_ascii_case("background-color");
            if is_color_prop {
                let is_bg_prop = prop_trim.eq_ignore_ascii_case("background")
                    || prop_trim.eq_ignore_ascii_case("background-color");
                out.push_str(prop);
                out.push(':');
                out.push_str(&remap_css_value_colors(val, is_bg_prop));
            } else {
                out.push_str(chunk);
            }
        } else {
            out.push_str(chunk);
        }
    }
    out
}

fn remap_stylesheet_block(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..=open]);
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find('}') {
            let body = &after_open[..close];
            out.push_str(&remap_css_declarations(body));
            out.push('}');
            rest = &after_open[close + 1..];
        } else {
            out.push_str(after_open);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Remap light-mode Mermaid/oxmaid SVG colors onto an Obsidian Carbon dark palette
/// before `usvg` parsing, preserving diagram labels and `flood-color` shadows.
fn remap_svg_for_dark_mode(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len() + 64);
    let mut i = 0;
    let bytes = svg.as_bytes();

    while i < bytes.len() {
        // Handle `<style>...</style>` blocks explicitly.
        if svg[i..].starts_with("<style") {
            if let Some(tag_end_rel) = svg[i..].find('>') {
                let style_start = i + tag_end_rel + 1;
                out.push_str(&svg[i..style_start]);
                if let Some(close_rel) = svg[style_start..].find("</style>") {
                    let css = &svg[style_start..style_start + close_rel];
                    out.push_str(&remap_stylesheet_block(css));
                    out.push_str("</style>");
                    i = style_start + close_rel + "</style>".len();
                    continue;
                }
                i = style_start;
                continue;
            }
        }

        // Only rewrite attributes inside XML tags `<...>`.
        if bytes[i] == b'<' {
            let Some(tag_end_rel) = svg[i..].find('>') else {
                out.push_str(&svg[i..]);
                break;
            };
            let tag = &svg[i..=i + tag_end_rel];
            let mut t = 0;
            let tbytes = tag.as_bytes();
            while t < tbytes.len() {
                let matched_attr = [
                    ("style=\"", '"', false, true),
                    ("style='", '\'', false, true),
                    ("fill=\"", '"', false, false),
                    ("fill='", '\'', false, false),
                    ("stroke=\"", '"', false, false),
                    ("stroke='", '\'', false, false),
                    ("color=\"", '"', false, false),
                    ("color='", '\'', false, false),
                    ("stop-color=\"", '"', false, false),
                    ("stop-color='", '\'', false, false),
                ]
                .into_iter()
                .find(|(prefix, _, _, _)| {
                    let prev_ok = t == 0
                        || tbytes[t - 1].is_ascii_whitespace()
                        || tbytes[t - 1] == b'<';
                    prev_ok && tag[t..].starts_with(prefix)
                });

                if let Some((prefix, quote, is_bg, is_style)) = matched_attr {
                    let val_start = t + prefix.len();
                    if let Some(val_end_rel) = tag[val_start..].find(quote) {
                        let attr_val = &tag[val_start..val_start + val_end_rel];
                        out.push_str(prefix);
                        if is_style {
                            out.push_str(&remap_css_declarations(attr_val));
                        } else {
                            out.push_str(&remap_css_value_colors(attr_val, is_bg));
                        }
                        out.push(quote);
                        t = val_start + val_end_rel + 1;
                        continue;
                    }
                }

                let ch = tag[t..].chars().next().unwrap();
                out.push(ch);
                t += ch.len_utf8();
            }
            i += tag_end_rel + 1;
            continue;
        }

        // Copy text content outside tags verbatim.
        if let Some(next_tag_rel) = svg[i..].find('<') {
            out.push_str(&svg[i..i + next_tag_rel]);
            i += next_tag_rel;
        } else {
            out.push_str(&svg[i..]);
            break;
        }
    }

    out
}

/// Rasterize an offline SVG string into a BGRA `gpui::RenderImage` in memory (light mode).
///
/// Explicitly disables external resource loading (`image_href` resolvers return `None`)
/// so SVG payloads can never trigger network or filesystem reads.
pub fn rasterize_svg_to_render_image(
    svg: &str,
    max_width_px: u32,
) -> Result<RenderedMermaid, String> {
    rasterize_svg_to_render_image_themed(svg, max_width_px, false)
}

/// Theme-aware variant of [`rasterize_svg_to_render_image`].
///
/// Light mode uses Warm Alabaster (`250, 248, 244, 255`); dark mode uses
/// Obsidian Carbon (`#1C1B19` -> `28, 27, 25, 255`) with dark-ink SVG color remapping.
pub fn rasterize_svg_to_render_image_themed(
    svg: &str,
    max_width_px: u32,
    is_dark: bool,
) -> Result<RenderedMermaid, String> {
    let remapped;
    let svg_src = if is_dark {
        remapped = remap_svg_for_dark_mode(svg);
        remapped.as_str()
    } else {
        svg
    };

    let mut opt = usvg::Options::default();
    opt.resources_dir = None;
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
        font: shared_font_resolver(),
    };

    let tree = usvg::Tree::from_str(svg_src, &opt, &resolvers)
        .map_err(|err| format!("SVG parse failed: {err}"))?;
    let size = tree.size();
    let src_w = size.width().max(1.0);
    let src_h = size.height().max(1.0);

    // Render at up to 2x when small for crisp HiDPI text, preserving aspect ratio.
    let desired_scale = (max_width_px as f32 / src_w)
        .min(2048.0 / src_h)
        .clamp(0.5, 2.0);
    let out_w = ((src_w * desired_scale).ceil() as u32).clamp(1, max_width_px.max(64));
    let out_h = ((src_h * desired_scale).ceil() as u32).clamp(1, 2048);
    let scale_factor = (out_w as f32 / src_w).min(out_h as f32 / src_h).max(0.5);

    let mut pixmap = Pixmap::new(out_w, out_h)
        .ok_or_else(|| format!("Failed allocating {out_w}x{out_h} raster buffer"))?;
    let canvas_bg = if is_dark {
        // Obsidian Carbon card canvas (#1C1B19)
        resvg::tiny_skia::Color::from_rgba8(28, 27, 25, 255)
    } else {
        // Warm Alabaster card canvas
        resvg::tiny_skia::Color::from_rgba8(250, 248, 244, 255)
    };
    pixmap.fill(canvas_bg);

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
        .ok_or_else(|| "Failed constructing BGRA image buffer".to_string())?;
    let render_image = Arc::new(RenderImage::new(vec![Frame::new(img_buf)]));

    Ok(RenderedMermaid {
        image: render_image,
        width_px: out_w,
        height_px: out_h,
        scale_factor,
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

    fn key_for(source: &str, max_width_px: u32, is_dark: bool) -> u64 {
        let mut hasher = DefaultHasher::new();
        source.hash(&mut hasher);
        max_width_px.hash(&mut hasher);
        is_dark.hash(&mut hasher);
        hasher.finish()
    }

    pub fn render_or_cached(
        &self,
        source: &str,
        max_width_px: u32,
    ) -> Result<RenderedMermaid, String> {
        self.render_or_cached_themed(source, max_width_px, false)
    }

    pub fn render_or_cached_themed(
        &self,
        source: &str,
        max_width_px: u32,
        is_dark: bool,
    ) -> Result<RenderedMermaid, String> {
        let key = Self::key_for(source, max_width_px, is_dark);
        if let Some(hit) = self.inner.lock().unwrap().entries.get(&key).cloned() {
            return hit;
        }
        let result = render_mermaid_svg(source)
            .and_then(|svg| rasterize_svg_to_render_image_themed(&svg, max_width_px, is_dark));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_svg_remap_preserves_whitespace_and_remaps_ink_and_fills() {
        let svg = r##"<svg style="background-color: white;"><style>.edge { stroke: #333; fill: none; } .node rect { fill: #ECECFF; stroke: #9370DB; }</style><g style="white-space: nowrap; fill: #000000;"><text>white #000 label</text></g></svg>"##;
        let remapped = remap_svg_for_dark_mode(svg);
        assert!(remapped.contains("background-color: #1C1B19"));
        assert!(remapped.contains("stroke: #E2DDD5"));
        assert!(remapped.contains("fill: #2B2A33"));
        assert!(remapped.contains("white-space: nowrap"));
        assert!(remapped.contains("<text>white #000 label</text>"));
    }

    #[test]
    fn themed_mermaid_cache_separates_light_and_dark_canvases() {
        prewarm_font_resolver();
        let cache = MermaidTextureCache::new();
        let src = "flowchart LR\n  A[Start] --> B[End]";
        let light = cache.render_or_cached_themed(src, 640, false).unwrap();
        let dark = cache.render_or_cached_themed(src, 640, true).unwrap();
        assert_eq!(cache.stats().entry_count, 2);
        assert!(light.scale_factor >= 0.5);
        assert!(dark.scale_factor >= 0.5);
        // Corner pixel in BGRA: Warm Alabaster (244, 248, 250, 255) vs Obsidian Carbon (25, 27, 28, 255)
        let light_corner = &light.image.as_bytes(0).unwrap()[0..4];
        let dark_corner = &dark.image.as_bytes(0).unwrap()[0..4];
        assert_eq!(light_corner, &[244, 248, 250, 255]);
        assert_eq!(dark_corner, &[25, 27, 28, 255]);
    }
}
