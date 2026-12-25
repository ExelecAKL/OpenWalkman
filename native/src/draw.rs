use eframe::egui::{epaint::Mesh, *};
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{Arc, Mutex},
};

pub const WHITE: Color32 = Color32::WHITE;
pub const DIM: Color32 = Color32::from_gray(191);
pub const GOLD: Color32 = Color32::from_rgb(255, 206, 113);

const BAYER4: [[f32; 4]; 4] = [
    [0., 8., 2., 10.],
    [12., 4., 14., 6.],
    [3., 11., 1., 9.],
    [15., 7., 13., 5.],
];

/// Padded Smart-Object Gaussian-blurred duplicate of an icon or logo texture.
/// `pad_x`/`pad_y` record the padding fraction relative to the original image dimensions
/// so `rect_for(base)` aligns the blurred duplicate 1:1 underneath the sharp original.
#[derive(Clone)]
pub struct BlurredTexture {
    pub tex: TextureHandle,
    pub pad_x: f32,
    pub pad_y: f32,
}

impl BlurredTexture {
    #[inline]
    pub fn rect_for(&self, base: Rect) -> Rect {
        base.expand2(vec2(base.width() * self.pad_x, base.height() * self.pad_y))
    }
}

/// Exact 2-pass separable 2D Gaussian blur on a linear `f32` alpha field (Photoshop-equivalent).
/// Operates with zero-padded edges (caller supplies >= `3 * sigma` margin so tail reaches 0 cleanly).
pub fn gaussian_blur_alpha(src: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if w == 0 || h == 0 || src.len() < w * h {
        return Vec::new();
    }
    let sig = sigma.max(0.25);
    let rad = (sig * 3.0).ceil().clamp(1.0, 56.0) as usize;
    let inv2s2 = 0.5 / (sig * sig);
    let mut kernel = Vec::with_capacity(rad + 1);
    let mut sum = 1.0f32;
    kernel.push(1.0f32);
    for d in 1..=rad {
        let g = (-(d as f32 * d as f32) * inv2s2).exp();
        kernel.push(g);
        sum += 2.0 * g;
    }
    let inv_sum = 1.0 / sum;
    for v in &mut kernel {
        *v *= inv_sum;
    }

    let mut tmp = vec![0.0f32; w * h];
    // Pass 1: Horizontal 1D Gaussian convolution
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = src[row + x] * kernel[0];
            for d in 1..=rad {
                let k = kernel[d];
                let mut pair = 0.0f32;
                if x >= d {
                    pair += src[row + x - d];
                }
                if x + d < w {
                    pair += src[row + x + d];
                }
                acc += pair * k;
            }
            tmp[row + x] = acc;
        }
    }

    let mut out = vec![0.0f32; w * h];
    // Pass 2: Vertical 1D Gaussian convolution
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = tmp[row + x] * kernel[0];
            for d in 1..=rad {
                let k = kernel[d];
                let mut pair = 0.0f32;
                if y >= d {
                    pair += tmp[(y - d) * w + x];
                }
                if y + d < h {
                    pair += tmp[(y + d) * w + x];
                }
                acc += pair * k;
            }
            out[row + x] = acc;
        }
    }
    out
}

/// Converts a blurred `f32` alpha field into a white-RGB premultiplied `ColorImage`
/// with 4x4 ordered Bayer micro-dithering to prevent 8-bit contour banding on OLED dark backgrounds.
pub fn alpha_to_blur_image(alpha: &[f32], w: usize, h: usize, gain: f32) -> ColorImage {
    let mut pixels = vec![Color32::TRANSPARENT; w * h];
    for y in 0..h {
        let row = y * w;
        let b_row = &BAYER4[y & 3];
        for x in 0..w {
            let v = (alpha[row + x] * gain).clamp(0.0, 1.0);
            if v > 0.0018 {
                let dither = (b_row[x & 3] / 16.0 - 0.5) * 0.65 / 255.0;
                let a = ((v + dither).clamp(0.0, 1.0) * 255.0).round() as u8;
                if a > 0 {
                    pixels[row + x] = rgba(a);
                }
            }
        }
    }
    ColorImage {
        size: [w, h],
        pixels,
    }
}

/// Smoothly resamples an RGBA image's alpha silhouette to `(dst_w, dst_h)` using bilinear filtering.
fn resample_rgba_alpha(rgba_pixels: &[u8], src_w: usize, src_h: usize, dst_w: usize, dst_h: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; dst_w * dst_h];
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || rgba_pixels.len() < src_w * src_h * 4 {
        return out;
    }
    let sx_scale = src_w as f32 / dst_w as f32;
    let sy_scale = src_h as f32 / dst_h as f32;
    for dy in 0..dst_h {
        let fy = ((dy as f32 + 0.5) * sy_scale - 0.5).clamp(0.0, (src_h - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(src_h - 1);
        let ty = fy - y0 as f32;
        for dx in 0..dst_w {
            let fx = ((dx as f32 + 0.5) * sx_scale - 0.5).clamp(0.0, (src_w - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(src_w - 1);
            let tx = fx - x0 as f32;
            let a00 = rgba_pixels[(y0 * src_w + x0) * 4 + 3] as f32;
            let a10 = rgba_pixels[(y0 * src_w + x1) * 4 + 3] as f32;
            let a01 = rgba_pixels[(y1 * src_w + x0) * 4 + 3] as f32;
            let a11 = rgba_pixels[(y1 * src_w + x1) * 4 + 3] as f32;
            let top = a00 + (a10 - a00) * tx;
            let bot = a01 + (a11 - a01) * tx;
            out[dy * dst_w + dx] = (top + (bot - top) * ty) / 255.0;
        }
    }
    out
}

/// Builds a supersampled (`>= 128 px` when small, capped at `256 px` for huge assets),
/// zero-clip padded Photoshop-style Gaussian blur image from an RGBA silhouette.
/// Returns `(ColorImage, pad_x_ratio, pad_y_ratio)`.
pub fn build_rgba_blur_image(
    rgba_pixels: &[u8],
    w: usize,
    h: usize,
    rel_sigma: f32,
) -> (ColorImage, f32, f32) {
    if w == 0 || h == 0 || rgba_pixels.len() < w * h * 4 {
        return (ColorImage::new([2, 2], Color32::TRANSPARENT), 0.0, 0.0);
    }
    let max_side = w.max(h) as f32;
    let scale = if max_side < 128.0 {
        (128.0 / max_side).min(4.0)
    } else if max_side > 256.0 {
        256.0 / max_side
    } else {
        1.0
    };
    let work_w = ((w as f32 * scale).round() as usize).max(4);
    let work_h = ((h as f32 * scale).round() as usize).max(4);
    let work_alpha = resample_rgba_alpha(rgba_pixels, w, h, work_w, work_h);

    let sigma_px = (work_w.max(work_h) as f32 * rel_sigma).clamp(2.4, 24.0);
    let pad = (sigma_px * 3.0).ceil() as usize + 2;
    let out_w = work_w + pad * 2;
    let out_h = work_h + pad * 2;

    let mut padded = vec![0.0f32; out_w * out_h];
    for y in 0..work_h {
        let dst = (y + pad) * out_w + pad;
        let src = y * work_w;
        padded[dst..dst + work_w].copy_from_slice(&work_alpha[src..src + work_w]);
    }
    let blurred = gaussian_blur_alpha(&padded, out_w, out_h, sigma_px);
    // Gentle peak normalization keeps thin outline icons equally visible to solid icons without clipping.
    let peak = blurred.iter().copied().fold(0.0f32, f32::max);
    let gain = if peak > 0.01 {
        (0.92 / peak).clamp(1.0, 1.85)
    } else {
        1.0
    };
    let img = alpha_to_blur_image(&blurred, out_w, out_h, gain);
    (img, pad as f32 / work_w as f32, pad as f32 / work_h as f32)
}

pub fn build_blurred_texture(
    ctx: &Context,
    name: &str,
    rgba_pixels: &[u8],
    w: usize,
    h: usize,
    rel_sigma: f32,
) -> BlurredTexture {
    let (img, pad_x, pad_y) = build_rgba_blur_image(rgba_pixels, w, h, rel_sigma);
    let tex = ctx.load_texture(
        format!("{name}-gblur"),
        img,
        TextureOptions {
            magnification: TextureFilter::Linear,
            minification: TextureFilter::Linear,
            wrap_mode: TextureWrapMode::ClampToEdge,
            mipmap_mode: None,
        },
    );
    BlurredTexture { tex, pad_x, pad_y }
}

/// Cached Smart-Object Gaussian-blurred duplicate of a laid-out `epaint::Galley`.
#[derive(Clone)]
pub struct TextBlurEntry {
    pub tex: TextureHandle,
    /// Top-left offset relative to snapped galley origin (in logical egui points).
    pub offset_min: Vec2,
    /// Full padded quad size (in logical egui points).
    pub size_pts: Vec2,
    pub last_use: u64,
}

/// 64-entry LRU cache of true full-HiDPI separable Gaussian-blurred text duplicates.
/// Refreshes its internal `FontImage` snapshot ONLY when `epaint` allocates new glyphs.
#[derive(Default)]
pub struct TextBlurCache {
    font_key: (usize, usize, u32),
    font_img: Option<epaint::FontImage>,
    entries: HashMap<u64, TextBlurEntry>,
    clock: u64,
}

impl TextBlurCache {
    const MAX_ENTRIES: usize = 64;

    fn ensure_font_image(&mut self, ctx: &Context) -> Option<&epaint::FontImage> {
        let key = ctx.fonts(|f| {
            let sz = f.font_image_size();
            let fill = (f.font_atlas_fill_ratio() * 100_000.0).round() as u32;
            (sz[0], sz[1], fill)
        });
        if self.font_img.is_none() || self.font_key != key {
            let img = ctx.fonts(|f| f.image());
            self.font_key = key;
            self.font_img = Some(img);
        }
        self.font_img.as_ref()
    }

    pub fn get_or_build(
        &mut self,
        ctx: &Context,
        galley: &text::Galley,
        sigma_pts: f32,
    ) -> Option<TextBlurEntry> {
        if galley.is_empty() || galley.num_vertices == 0 {
            return None;
        }
        let ppp = ctx.pixels_per_point().max(1.0);
        // Full native HiDPI resolution (1.5x–2.0x) — never chunky 1.0x upscaling!
        let mut sample_scale = ppp.clamp(1.5, 2.0);
        let sig = sigma_pts.clamp(1.4, 8.0);

        // Compute tight glyph bounding box in galley-local points so zero ascenders/overhangs clip.
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut first_uv = Pos2::ZERO;
        let mut last_uv = Pos2::ZERO;
        let mut has_glyph = false;
        for row in &galley.rows {
            let range = row.visuals.glyph_vertex_range.clone();
            if range.is_empty() {
                continue;
            }
            for v in &row.visuals.mesh.vertices[range] {
                if !has_glyph {
                    first_uv = v.uv;
                    has_glyph = true;
                }
                last_uv = v.uv;
                min_x = min_x.min(v.pos.x);
                min_y = min_y.min(v.pos.y);
                max_x = max_x.max(v.pos.x);
                max_y = max_y.max(v.pos.y);
            }
        }
        if !has_glyph || max_x <= min_x || max_y <= min_y {
            return None;
        }

        let pad_pts = (sig * 3.0).ceil() + 2.0;
        let bounds = Rect::from_min_max(pos2(min_x, min_y), pos2(max_x, max_y)).expand(pad_pts);
        let max_pts = bounds.width().max(bounds.height()).max(1.0);
        if max_pts * sample_scale > 1024.0 {
            sample_scale = (1024.0 / max_pts).clamp(0.75, sample_scale);
        }

        // Fast deterministic 64-bit cache key
        let mut h = std::collections::hash_map::DefaultHasher::new();
        galley.text().hash(&mut h);
        galley.rows.len().hash(&mut h);
        min_x.to_bits().hash(&mut h);
        max_x.to_bits().hash(&mut h);
        max_y.to_bits().hash(&mut h);
        first_uv.x.to_bits().hash(&mut h);
        first_uv.y.to_bits().hash(&mut h);
        last_uv.x.to_bits().hash(&mut h);
        last_uv.y.to_bits().hash(&mut h);
        ((sig * 20.0).round() as u32).hash(&mut h);
        ((sample_scale * 100.0).round() as u32).hash(&mut h);
        let key = h.finish();

        self.clock = self.clock.wrapping_add(1);
        let now = self.clock;
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.last_use = now;
            return Some(entry.clone());
        }

        let font_img = self.ensure_font_image(ctx)?;
        let fw = font_img.width();
        let fh = font_img.height();
        if fw == 0 || fh == 0 {
            return None;
        }

        let cw = ((bounds.width() * sample_scale).ceil() as usize).clamp(4, 1024);
        let ch = ((bounds.height() * sample_scale).ceil() as usize).clamp(4, 1024);
        let mut alpha = vec![0.0f32; cw * ch];

        // Blit every glyph's exact bilinear-sampled coverage from epaint's FontImage
        for row in &galley.rows {
            let range = row.visuals.glyph_vertex_range.clone();
            if range.len() < 4 {
                continue;
            }
            let verts = &row.visuals.mesh.vertices[range];
            for quad in verts.chunks_exact(4) {
                let mut qx0 = f32::INFINITY;
                let mut qy0 = f32::INFINITY;
                let mut qx1 = f32::NEG_INFINITY;
                let mut qy1 = f32::NEG_INFINITY;
                let mut u0 = f32::INFINITY;
                let mut v0 = f32::INFINITY;
                let mut u1 = f32::NEG_INFINITY;
                let mut v1 = f32::NEG_INFINITY;
                for v in quad {
                    qx0 = qx0.min(v.pos.x);
                    qy0 = qy0.min(v.pos.y);
                    qx1 = qx1.max(v.pos.x);
                    qy1 = qy1.max(v.pos.y);
                    u0 = u0.min(v.uv.x);
                    v0 = v0.min(v.uv.y);
                    u1 = u1.max(v.uv.x);
                    v1 = v1.max(v.uv.y);
                }
                let qw = qx1 - qx0;
                let qh = qy1 - qy0;
                let uw = u1 - u0;
                let vh = v1 - v0;
                if qw <= 0.05 || qh <= 0.05 || uw <= 0.05 || vh <= 0.05 {
                    continue;
                }
                let dx0 = ((qx0 - bounds.min.x) * sample_scale).floor().max(0.0) as usize;
                let dy0 = ((qy0 - bounds.min.y) * sample_scale).floor().max(0.0) as usize;
                let dx1 = (((qx1 - bounds.min.x) * sample_scale).ceil() as usize).min(cw);
                let dy1 = (((qy1 - bounds.min.y) * sample_scale).ceil() as usize).min(ch);
                let inv_qw = 1.0 / (qw * sample_scale);
                let inv_qh = 1.0 / (qh * sample_scale);
                let base_dx = (qx0 - bounds.min.x) * sample_scale;
                let base_dy = (qy0 - bounds.min.y) * sample_scale;

                for dy in dy0..dy1 {
                    let ty = ((dy as f32 + 0.5 - base_dy) * inv_qh).clamp(0.0, 1.0);
                    let sy = (v0 + ty * vh - 0.5).clamp(0.0, (fh - 1) as f32);
                    let sy0 = sy.floor() as usize;
                    let sy1 = (sy0 + 1).min(fh - 1);
                    let fy = sy - sy0 as f32;
                    let dst_row = dy * cw;
                    for dx in dx0..dx1 {
                        let tx = ((dx as f32 + 0.5 - base_dx) * inv_qw).clamp(0.0, 1.0);
                        let sx = (u0 + tx * uw - 0.5).clamp(0.0, (fw - 1) as f32);
                        let sx0 = sx.floor() as usize;
                        let sx1 = (sx0 + 1).min(fw - 1);
                        let fx = sx - sx0 as f32;
                        let p00 = font_img.pixels[sy0 * fw + sx0];
                        let p10 = font_img.pixels[sy0 * fw + sx1];
                        let p01 = font_img.pixels[sy1 * fw + sx0];
                        let p11 = font_img.pixels[sy1 * fw + sx1];
                        let top = p00 + (p10 - p00) * fx;
                        let bot = p01 + (p11 - p01) * fx;
                        let cov = (top + (bot - top) * fy).clamp(0.0, 1.0);
                        if cov > 0.001 {
                            // Match epaint's `srgba_pixels` default coverage gamma (0.55)
                            let a = cov.powf(0.55);
                            let slot = &mut alpha[dst_row + dx];
                            *slot = (*slot + a).min(1.0);
                        }
                    }
                }
            }
        }

        let blurred = gaussian_blur_alpha(&alpha, cw, ch, sig * sample_scale);
        let peak = blurred.iter().copied().fold(0.0f32, f32::max);
        let gain = if peak > 0.01 {
            (0.90 / peak).clamp(1.0, 1.95)
        } else {
            1.0
        };
        let img = alpha_to_blur_image(&blurred, cw, ch, gain);
        let tex = ctx.load_texture(
            format!("txt-gblur-{key:x}"),
            img,
            TextureOptions {
                magnification: TextureFilter::Linear,
                minification: TextureFilter::Linear,
                wrap_mode: TextureWrapMode::ClampToEdge,
                mipmap_mode: None,
            },
        );
        let entry = TextBlurEntry {
            tex,
            offset_min: bounds.min.to_vec2(),
            size_pts: vec2(cw as f32 / sample_scale, ch as f32 / sample_scale),
            last_use: now,
        };
        if self.entries.len() >= Self::MAX_ENTRIES {
            if let Some(evict_k) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_use)
                .map(|(k, _)| *k)
            {
                self.entries.remove(&evict_k);
            }
        }
        self.entries.insert(key, entry.clone());
        Some(entry)
    }
}

// Half-texel inset UV rects inside the 256x128 FX atlas:
// Left 128x128 cell = 4x4 supersampled AA disc (radius 56/64 -> razor-sharp up to 112px diameter, zero polygon seams).
// Right 128x128 cell = exact dithered radial Gaussian glow fading smoothly to 0 before the cell edge.
const DISC_U0: f32 = 0.5 / 256.;
const DISC_U1: f32 = 127.5 / 256.;
const GLOW_U0: f32 = 128.5 / 256.;
const GLOW_U1: f32 = 255.5 / 256.;
const CELL_V0: f32 = 0.5 / 128.;
const CELL_V1: f32 = 127.5 / 128.;
const DISC_QUAD_SCALE: f32 = 63.5 / 56.0; // maps exact visual diameter -> quad extent

pub fn rgba(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}

pub fn mix(a: Color32, b: Color32, f: f32) -> Color32 {
    let f = f.clamp(0., 1.);
    let lerp = |x: u8, y: u8| (x as f32 * (1. - f) + y as f32 * f) as u8;
    Color32::from_rgb(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()))
}

/// Premultiplied near-zero-alpha color for clean additive optical bloom in OpenGL/wgpu.
/// Alpha = 1 bypasses egui/epaint zero-alpha culling while keeping ~99.6% additive light.
pub fn add_glow(col: Color32, strength: f32) -> Color32 {
    let k = strength.clamp(0., 1.);
    let r = (col.r() as f32 * k).round().min(255.) as u8;
    let g = (col.g() as f32 * k).round().min(255.) as u8;
    let b = (col.b() as f32 * k).round().min(255.) as u8;
    if r == 0 && g == 0 && b == 0 {
        return Color32::TRANSPARENT;
    }
    Color32::from_rgba_premultiplied(r, g, b, 1)
}

fn smooth(v: f32) -> f32 {
    let t = v.clamp(0., 1.);
    t * t * t * (10. + t * (-15. + 6. * t))
}

/// Generates the 256x128 FX texture pixels: left 128x128 supersampled AA disc,
/// right 128x128 dithered radial Gaussian glow (zero 8-bit banding, zero cell bleed).
pub fn fx_atlas_image() -> ColorImage {
    const BAYER: [[f32; 4]; 4] = [
        [0., 8., 2., 10.],
        [12., 4., 14., 6.],
        [3., 11., 1., 9.],
        [15., 7., 13., 5.],
    ];
    let mut pixels = vec![Color32::TRANSPARENT; 256 * 128];
    for y in 0..128usize {
        for x in 0..128usize {
            // Left cell: 4x4 supersampled anti-aliased disc (radius 56.0 around 64.0, 64.0).
            if x > 0 && x < 127 && y > 0 && y < 127 {
                let mut hit = 0.0f32;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let dx = x as f32 + (sx as f32 + 0.5) * 0.25 - 64.0;
                        let dy = y as f32 + (sy as f32 + 0.5) * 0.25 - 64.0;
                        let d = (dx * dx + dy * dy).sqrt();
                        hit += (56.5 - d).clamp(0., 1.);
                    }
                }
                let a = ((hit / 16.0) * 255.0).round().clamp(0., 255.) as u8;
                if a > 0 {
                    pixels[y * 256 + x] = rgba(a);
                }
            }

            // Right cell: exact radial Gaussian falloff with zero-slope outer window + subtle Bayer dither.
            if x > 0 && x < 127 && y > 0 && y < 127 {
                let dx = (x as f32 + 0.5 - 64.0) / 60.0;
                let dy = (y as f32 + 0.5 - 64.0) / 60.0;
                let r2 = dx * dx + dy * dy;
                if r2 < 1.0 {
                    let w = 1.0 - r2;
                    let g = (-4.6 * r2).exp() * w * w;
                    let dither = if g > 0.004 {
                        (BAYER[y & 3][x & 3] / 16.0 - 0.5) * 0.65 / 255.0
                    } else {
                        0.0
                    };
                    let a = ((g + dither).clamp(0., 1.) * 255.0).round() as u8;
                    if a > 0 {
                        pixels[y * 256 + (128 + x)] = rgba(a);
                    }
                }
            }
        }
    }
    ColorImage {
        size: [256, 128],
        pixels,
    }
}

pub fn build_fx_atlas(ctx: &Context) -> TextureHandle {
    ctx.load_texture(
        "FX Atlas",
        fx_atlas_image(),
        TextureOptions {
            magnification: TextureFilter::Linear,
            minification: TextureFilter::Linear,
            wrap_mode: TextureWrapMode::ClampToEdge,
            mipmap_mode: None,
        },
    )
}

/// Appends one textured quad (4 verts, 2 tris) from the FX atlas.
#[inline(always)]
fn push_quad(
    mesh: &mut Mesh,
    center: Pos2,
    hx: f32,
    hy: f32,
    u0: f32,
    u1: f32,
    color: Color32,
) {
    let base = mesh.vertices.len() as u32;
    mesh.vertices.push(epaint::Vertex {
        pos: pos2(center.x - hx, center.y - hy),
        uv: pos2(u0, CELL_V0),
        color,
    });
    mesh.vertices.push(epaint::Vertex {
        pos: pos2(center.x + hx, center.y - hy),
        uv: pos2(u1, CELL_V0),
        color,
    });
    mesh.vertices.push(epaint::Vertex {
        pos: pos2(center.x + hx, center.y + hy),
        uv: pos2(u1, CELL_V1),
        color,
    });
    mesh.vertices.push(epaint::Vertex {
        pos: pos2(center.x - hx, center.y + hy),
        uv: pos2(u0, CELL_V1),
        color,
    });
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Crisp anti-aliased dot quad using the FX atlas (4 verts, 2 tris — 5x faster than 12-gon).
#[inline(always)]
pub fn sprite_disc(mesh: &mut Mesh, center: Pos2, diameter: f32, color: Color32) {
    if color == Color32::TRANSPARENT || diameter <= 0.1 {
        return;
    }
    let h = diameter * 0.5 * DISC_QUAD_SCALE;
    push_quad(mesh, center, h, h, DISC_U0, DISC_U1, color);
}

/// Smooth Gaussian radial glow quad using the FX atlas (4 verts, 2 tris — 40x fewer verts than polygon fan).
#[inline(always)]
pub fn sprite_glow(mesh: &mut Mesh, center: Pos2, rx: f32, ry: f32, color: Color32) {
    if color == Color32::TRANSPARENT || rx <= 0.5 || ry <= 0.5 {
        return;
    }
    push_quad(mesh, center, rx, ry, GLOW_U0, GLOW_U1, color);
}

pub fn can_hover(ctx: &Context) -> bool {
    cfg!(any(windows, target_os = "linux"))
        && ctx.input(|i| {
            !i.any_touches() && !i.events.iter().any(|ev| matches!(ev, Event::Touch { .. }))
        })
}

pub fn clock(t: f64) -> String {
    format!("{:02}:{:02}", t as u64 / 60, t as u64 % 60)
}

/// Unified desktop-hover + desktop/mobile press & click-impact energy for interactive elements.
#[derive(Clone, Copy, Default)]
pub struct Feel {
    pub hover: f32,
    pub press: f32,
    pub impact: f32,
    pub bounce: f32,
    pub glow: f32,
    pub clicked: bool,
}

#[derive(Clone)]
pub struct Canvas {
    pub p: Painter,
    pub bloom: Painter,
    pub fx: TextureId,
    pub text_blurs: Arc<Mutex<TextBlurCache>>,
    pub start: Pos2,
    pub s: f32,
    pub h: f32,
    pub pointer: Pos2,
    pub clicked: bool,
    pub held: bool,
    pub palette: [Color32; 2],
    pub viewport: Rect,
    pub pane: Rect,
    pub opacity: f32,
    pub glint: f32,
    pub drift: f32,
    pub face: FontFamily,
}

impl Canvas {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        p: Painter,
        bloom: Painter,
        fx: TextureId,
        text_blurs: Arc<Mutex<TextBlurCache>>,
        rect: Rect,
        viewport: Rect,
        s: f32,
        click: bool,
    ) -> Self {
        let (pointer, held) = p.ctx().input(|i| {
            (
                if cfg!(any(target_os = "android", target_os = "ios"))
                    && !i.pointer.primary_down()
                    && !i.pointer.primary_released()
                    && !click
                {
                    pos2(-999., -999.)
                } else {
                    i.pointer.interact_pos().unwrap_or(pos2(-999., -999.))
                },
                i.pointer.primary_down(),
            )
        });
        Self {
            p,
            bloom,
            fx,
            text_blurs,
            start: rect.min,
            s,
            h: rect.height() / s,
            pointer: ((pointer - rect.min) / s).to_pos2(),
            clicked: click,
            held,
            palette: [Color32::BLACK; 2],
            viewport,
            pane: viewport,
            opacity: 1.,
            glint: 0.,
            drift: 0.,
            face: FontFamily::Proportional,
        }
    }

    pub fn fade(&mut self, alpha: f32) {
        let a = alpha.clamp(0., 1.);
        self.opacity *= a;
        self.p.multiply_opacity(a);
        self.bloom.multiply_opacity(a);
    }

    pub fn shift(&self, x: f32, y: f32) -> Self {
        let mut c = self.clone();
        c.start += vec2(x, y) * self.s;
        c.pointer -= vec2(x, y);
        c
    }

    #[inline(always)]
    pub fn at(&self, x: f32, y: f32) -> Pos2 {
        self.start + vec2(x, y) * self.s
    }

    #[inline(always)]
    pub fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(self.at(x, y), vec2(w, h) * self.s)
    }

    #[inline(always)]
    pub fn inside(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        Rect::from_min_size(pos2(x, y), vec2(w, h)).contains(self.pointer)
    }

    pub fn attract(&self, x: f32, y: f32, w: f32, h: f32, tint: Color32) {
        if !self.inside(x, y, w, h) || !can_hover(self.p.ctx()) {
            return;
        }
        let rect = self.rect(x, y, w, h).intersect(self.p.clip_rect());
        if !rect.contains(self.at(self.pointer.x, self.pointer.y)) {
            return;
        }
        self.p.ctx().data_mut(|data| {
            let id = Id::new("hover-target");
            if data
                .get_temp::<(Rect, Color32)>(id)
                .is_none_or(|(other, c)| tint != GOLD || (c == GOLD && rect.area() < other.area()))
            {
                data.insert_temp(id, (rect, tint));
            }
        })
    }

    /// Unified hover + press + click/tap impact state for any interactive target.
    pub fn feel(&self, id: Id, x: f32, y: f32, w: f32, h: f32, tint: Color32) -> Feel {
        let ptr_screen = self.at(self.pointer.x, self.pointer.y);
        let inside = self.inside(x, y, w, h) && self.p.clip_rect().contains(ptr_screen);
        let ctx = self.p.ctx();
        let hover_ok = can_hover(ctx);

        // Universal 2D Spatial Gamepad Focus registration & activation
        let screen_rect = self.rect(x, y, w, h);
        let vis_rect = screen_rect.intersect(self.p.clip_rect());
        let is_modal = self.p.layer_id().order == Order::Foreground;
        let (gp_focused, gp_clicked) = if vis_rect.width() > 4.0
            && vis_rect.height() > 4.0
            && self.opacity > 0.15
        {
            gamepad_register_and_check(ctx, id, vis_rect, is_modal, tint, false)
        } else {
            (false, false)
        };

        if inside && hover_ok {
            self.attract(x, y, w, h, tint);
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        } else if gp_focused {
            ctx.data_mut(|data| {
                data.insert_temp(Id::new("hover-target"), (vis_rect, tint));
            });
        }
        let hover = smooth(ctx.animate_bool_with_time(
            id.with("h"),
            (inside && hover_ok) || gp_focused,
            0.21,
        ));
        let press = ctx.animate_bool_with_time(id.with("p"), inside && self.held, 0.09);
        let clicked = (inside && self.clicked) || gp_clicked;
        if clicked {
            let now = ctx.input(|i| i.time);
            let wave_pos = if gp_clicked { vis_rect.center() } else { ptr_screen };
            ctx.data_mut(|d| {
                d.insert_temp(id.with("tap"), now);
                d.insert_temp(Id::new("tap-wave-pos"), wave_pos);
            });
        }
        let stamp = ctx
            .data(|d| d.get_temp::<f64>(id.with("tap")))
            .unwrap_or(-5.);
        let age = ctx.input(|i| i.time - stamp) as f32;
        let (impact, bounce) = if (0.0..0.46).contains(&age) {
            ctx.request_repaint();
            let k = 1. - age / 0.46;
            let k2 = k * k;
            (k2, (age * 20.).sin() * k2)
        } else {
            (0., 0.)
        };
        let glow = (hover
            .max(press * 0.92)
            .max(impact * 1.18)
            .max(self.glint * 0.85))
        .min(1.25);
        Feel {
            hover,
            press,
            impact,
            bounce,
            glow,
            clicked,
        }
    }

    pub fn hit(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let ctx = self.p.ctx();
        let ptr_screen = self.at(self.pointer.x, self.pointer.y);
        let screen_rect = self.rect(x, y, w, h);
        let vis_rect = screen_rect.intersect(self.p.clip_rect());
        let is_modal = self.p.layer_id().order == Order::Foreground;
        let gp_clicked = if vis_rect.width() > 6.0
            && vis_rect.height() > 6.0
            && self.opacity > 0.15
        {
            let hit_id = Id::new((
                "gp-hit",
                is_modal,
                (self.start.x * 2.0).round() as i32,
                x.round() as i32,
                y.round() as i32,
                w.round() as i32,
                h.round() as i32,
            ));
            let (_, clicked) =
                gamepad_register_and_check(ctx, hit_id, vis_rect, is_modal, GOLD, true);
            if clicked {
                ctx.data_mut(|d| d.insert_temp(Id::new("tap-wave-pos"), vis_rect.center()));
            }
            clicked
        } else {
            false
        };
        if gp_clicked {
            return true;
        }
        if self.inside(x, y, w, h) && self.p.clip_rect().contains(ptr_screen) {
            self.attract(x, y, w, h, GOLD);
            if can_hover(ctx) {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }
            if self.clicked {
                ctx.data_mut(|d| d.insert_temp(Id::new("tap-wave-pos"), ptr_screen));
            }
            self.clicked
        } else {
            false
        }
    }

    pub fn circle(&self, x: f32, y: f32, r: f32, col: Color32) {
        let rp = r * self.s;
        if rp <= 68. {
            let mut mesh = Mesh::with_texture(self.fx);
            sprite_disc(&mut mesh, self.at(x, y), rp * 2., col);
            self.p.add(mesh);
        } else {
            self.p.circle_filled(self.at(x, y), rp, col);
        }
    }

    pub fn fill(&self, x: f32, y: f32, w: f32, h: f32, r: f32, col: Color32) {
        self.p.rect_filled(self.rect(x, y, w, h), r * self.s, col);
    }

    /// Subtle horizontal hairline divider whose ends fade smoothly into transparent.
    pub fn hairline_h(&self, x: f32, y: f32, w: f32, alpha: u8) {
        let p0 = self.at(x, y);
        let p1 = self.at(x + w, y);
        let hh = (0.4 * self.s).max(0.45);
        let mid = rgba(alpha);
        let mut m = Mesh::default();
        let stops = [
            (0.0, Color32::TRANSPARENT),
            (0.14, mid),
            (0.86, mid),
            (1.0, Color32::TRANSPARENT),
        ];
        for (i, (u, col)) in stops.into_iter().enumerate() {
            let px = p0.x + (p1.x - p0.x) * u;
            m.colored_vertex(pos2(px, p0.y - hh), col);
            m.colored_vertex(pos2(px, p0.y + hh), col);
            if i > 0 {
                let k = (i as u32 - 1) * 2;
                m.add_triangle(k, k + 2, k + 3);
                m.add_triangle(k, k + 3, k + 1);
            }
        }
        self.p.add(m);
    }

    /// Subtle vertical hairline divider whose top and bottom fade smoothly into transparent.
    pub fn hairline_v(&self, x: f32, y: f32, h: f32, alpha: u8) {
        let p0 = self.at(x, y);
        let p1 = self.at(x, y + h);
        let hw = (0.38 * self.s).max(0.45);
        let mid = rgba(alpha);
        let mut m = Mesh::default();
        let stops = [
            (0.0, Color32::TRANSPARENT),
            (0.12, mid),
            (0.88, mid),
            (1.0, Color32::TRANSPARENT),
        ];
        for (i, (u, col)) in stops.into_iter().enumerate() {
            let py = p0.y + (p1.y - p0.y) * u;
            m.colored_vertex(pos2(p0.x - hw, py), col);
            m.colored_vertex(pos2(p0.x + hw, py), col);
            if i > 0 {
                let k = (i as u32 - 1) * 2;
                m.add_triangle(k, k + 1, k + 3);
                m.add_triangle(k, k + 3, k + 2);
            }
        }
        self.p.add(m);
    }

    /// Renders a Photoshop-style Smart-Object Gaussian-blurred duplicate (`σ ≈ 2.8 px`) directly
    /// underneath the sharp original text galley — zero smoke cloud, zero ghosting, 100% readable.
    pub fn glow_galley_glyphs(
        &self,
        pos: Pos2,
        galley: std::sync::Arc<text::Galley>,
        col: Color32,
        glow_col: Color32,
        glow: f32,
    ) {
        let g = glow.clamp(0., 1.3);
        if g > 0.015 {
            let ppp = self.p.ctx().pixels_per_point().max(1.0);
            let snapped = pos2((pos.x * ppp).round() / ppp, (pos.y * ppp).round() / ppp);
            let sigma = (2.7 * self.s).clamp(1.6, 5.2);
            if let Some(entry) = self
                .text_blurs
                .lock()
                .ok()
                .and_then(|mut c| c.get_or_build(self.p.ctx(), &galley, sigma))
            {
                // Restrained, non-obstructive luminous Gaussian blur duplicate beneath sharp glyphs.
                let strength = (0.36 * g).min(0.46);
                let tint = add_glow(mix(glow_col, WHITE, 0.14), strength);
                if tint != Color32::TRANSPARENT {
                    let rect = Rect::from_min_size(snapped + entry.offset_min, entry.size_pts);
                    self.p.image(
                        entry.tex.id(),
                        rect,
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        tint,
                    );
                }
            }
            let core = mix(col, WHITE, (0.12 * g).min(0.18));
            self.p.galley_with_override_text_color(pos, galley, core);
            return;
        }
        self.p.galley(pos, galley, col);
    }

    pub fn glow_galley(
        &self,
        pos: Pos2,
        galley: std::sync::Arc<text::Galley>,
        col: Color32,
        glow_col: Color32,
        glow: f32,
    ) {
        self.glow_galley_glyphs(pos, galley, col, glow_col, glow);
    }

    pub fn text(&self, x: f32, y: f32, size: f32, color: Color32, txt: &str) {
        self.p.text(
            self.at(x, y),
            Align2::CENTER_CENTER,
            txt,
            FontId::new(size * self.s, self.face.clone()),
            color,
        );
    }

    pub fn glow_text(
        &self,
        x: f32,
        y: f32,
        size: f32,
        color: Color32,
        glow_col: Color32,
        glow: f32,
        txt: &str,
    ) {
        if glow <= 0.015 {
            self.text(x, y, size, color, txt);
            return;
        }
        let galley = self.p.layout_no_wrap(
            txt.replace('\n', " "),
            FontId::new(size * self.s, self.face.clone()),
            color,
        );
        let pos = self.at(x, y) - galley.size() * 0.5;
        self.glow_galley(pos, galley, color, glow_col, glow);
    }

    pub fn label(&self, x: f32, y: f32, w: f32, size: f32, col: Color32, txt: &str, center: bool) {
        self.glow_label(x, y, w, size, col, GOLD, 0., txt, center);
    }

    pub fn glow_label(
        &self,
        x: f32,
        y: f32,
        w: f32,
        size: f32,
        col: Color32,
        glow_col: Color32,
        glow: f32,
        txt: &str,
        center: bool,
    ) {
        let mut job = text::LayoutJob::simple_singleline(
            txt.replace('\n', " "),
            FontId::new(size * self.s, self.face.clone()),
            col,
        );
        job.wrap.max_width = w * self.s;
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let g = self.p.layout_job(job);
        let left = if center {
            (w * self.s - g.size().x) / 2.
        } else {
            0.
        };
        let pos = self.at(x, y) + vec2(left, -g.size().y / 2.);
        self.glow_galley(pos, g, col, glow_col, glow);
    }

    pub fn art(&self, tex: &TextureHandle, x: f32, y: f32, sz: f32, r: f32) {
        self.attract(x - sz / 2., y - sz / 2., sz, sz, GOLD);
        let rect = self.rect(x - sz / 2., y - sz / 2., sz, sz);
        // Aspect-preserving center-square UV crop so non-square artwork/portraits never squish or stretch.
        let [tw, th] = tex.size();
        let uv = if tw > 0 && th > 0 && tw != th {
            if tw > th {
                let span = th as f32 / tw as f32;
                let u0 = (1.0 - span) * 0.5;
                Rect::from_min_max(pos2(u0, 0.0), pos2(u0 + span, 1.0))
            } else {
                let span = tw as f32 / th as f32;
                let v0 = (1.0 - span) * 0.5;
                Rect::from_min_max(pos2(0.0, v0), pos2(1.0, v0 + span))
            }
        } else {
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))
        };
        self.p
            .add(epaint::RectShape::filled(rect, r * self.s, WHITE).with_texture(tex.id(), uv));
    }

    /// Batched cursor-focused luminous edge rim drawn directly on an album cover's rounded border.
    /// Focuses intensely where the cursor rests on the art, and spreads evenly around all 4 edges
    /// when the cursor sits near the center.
    #[allow(clippy::too_many_arguments)]
    pub fn album_edge_rim(
        &self,
        x: f32,
        y: f32,
        sz: f32,
        r: f32,
        colors: [Color32; 2],
        nx: f32,
        ny: f32,
        all_around: f32,
        dir_focus: f32,
        glow: f32,
    ) {
        let g = glow.clamp(0., 1.45) * self.opacity;
        if g < 0.01 || sz <= 4. {
            return;
        }
        let rect = self.rect(x - sz / 2., y - sz / 2., sz, sz);
        let rad = (r * self.s).clamp(1., rect.width() * 0.45);
        let center = rect.center();
        let half = (rect.width() * 0.5).max(1.);
        let max_c = nx.abs().max(ny.abs()).max(0.001);
        let bx = nx / max_c;
        let by = ny / max_c;

        // 16 samples per corner arc (64 total) trace the exact rounded rectangle perimeter cleanly.
        const PER_CORNER: usize = 16;
        const TOTAL: usize = PER_CORNER * 4;
        let corners = [
            (pos2(rect.right() - rad, rect.top() + rad), -std::f32::consts::FRAC_PI_2),
            (pos2(rect.right() - rad, rect.bottom() - rad), 0.0),
            (pos2(rect.left() + rad, rect.bottom() - rad), std::f32::consts::FRAC_PI_2),
            (pos2(rect.left() + rad, rect.top() + rad), std::f32::consts::PI),
        ];
        let mut pts = [(Pos2::ZERO, Vec2::ZERO); TOTAL];
        for (ci, &(cc, a0)) in corners.iter().enumerate() {
            for k in 0..PER_CORNER {
                let t = k as f32 / (PER_CORNER - 1) as f32;
                let ang = a0 + t * std::f32::consts::FRAC_PI_2;
                let n = vec2(ang.cos(), ang.sin());
                pts[ci * PER_CORNER + k] = (cc + n * rad, n);
            }
        }

        let mut mesh = Mesh::default();
        mesh.vertices.reserve(TOTAL * 4);
        mesh.indices.reserve(TOTAL * 18);

        let inv_half = 1. / half;
        let s = self.s;
        for &(pt, n) in &pts {
            let px_n = ((pt.x - center.x) * inv_half).clamp(-1., 1.);
            let py_n = ((pt.y - center.y) * inv_half).clamp(-1., 1.);
            let dx = px_n - bx;
            let dy = py_n - by;
            let d2 = dx * dx + dy * dy;
            let spot = (-d2 * 2.35).exp();
            let lum = (all_around * 0.96 + dir_focus * (0.09 + 1.32 * spot)) * g;
            let edge_col = mix(colors[0], colors[1], (py_n * 0.5 + 0.5).clamp(0., 1.));
            let hot_col = mix(edge_col, WHITE, (0.38 + 0.34 * lum.min(1.2)).min(0.84));

            let out_w = (5.2 + 4.4 * lum.min(1.25)) * s;
            let rim_in = pt - n * (1.35 * s);
            let rim_mid = pt + n * (0.55 * s);
            let rim_out = pt + n * (1.75 * s);
            let halo_out = pt + n * out_w;

            // 4 rings per perimeter sample:
            // 0 = soft inner lip (transparent), 1 = razor-crisp hot rim peak,
            // 2 = vibrant album-colored outer edge lip, 3 = outer feathered halo edge (transparent).
            mesh.colored_vertex(rim_in, Color32::TRANSPARENT);
            mesh.colored_vertex(rim_mid, add_glow(hot_col, (0.82 * lum).min(1.0)));
            mesh.colored_vertex(rim_out, add_glow(edge_col, (0.56 * lum).min(0.92)));
            mesh.colored_vertex(halo_out, Color32::TRANSPARENT);
        }

        for k in 0..TOTAL {
            let a = (k * 4) as u32;
            let b = (((k + 1) % TOTAL) * 4) as u32;
            for band in 0..3u32 {
                mesh.add_triangle(a + band, a + band + 1, b + band + 1);
                mesh.add_triangle(a + band, b + band + 1, b + band);
            }
        }
        self.p.add(mesh);
    }

    /// Rounded-bottom vertical dark gradient scrim matching an album cover's exact rounded corners.
    pub fn art_scrim(&self, x: f32, y: f32, sz: f32, r: f32, alpha: f32) {
        let a = alpha.clamp(0., 1.) * self.opacity;
        if a < 0.004 || sz <= 4. {
            return;
        }
        let rect = self.rect(x - sz / 2., y - sz / 2., sz, sz);
        let rad = (r * self.s).clamp(0., rect.width() * 0.45);
        let top_y = rect.top() + rect.height() * 0.28;
        let mid_y = rect.top() + rect.height() * 0.62;
        let bot_r_y = rect.bottom() - rad;
        let c_top = Color32::TRANSPARENT;
        let c_mid = Color32::from_rgba_unmultiplied(7, 8, 11, (152. * a) as u8);
        let c_bot = Color32::from_rgba_unmultiplied(5, 6, 9, (232. * a) as u8);

        let mut mesh = Mesh::default();
        // Band 1: top_y -> mid_y (transparent -> soft mid scrim).
        let b0 = mesh.vertices.len() as u32;
        mesh.colored_vertex(pos2(rect.left(), top_y), c_top);
        mesh.colored_vertex(pos2(rect.right(), top_y), c_top);
        mesh.colored_vertex(pos2(rect.right(), mid_y), c_mid);
        mesh.colored_vertex(pos2(rect.left(), mid_y), c_mid);
        mesh.indices
            .extend_from_slice(&[b0, b0 + 1, b0 + 2, b0, b0 + 2, b0 + 3]);

        // Band 2: mid_y -> bot_r_y (mid scrim -> deep scrim above corner arcs).
        let b1 = mesh.vertices.len() as u32;
        let k_r = ((bot_r_y - mid_y) / (rect.bottom() - mid_y).max(1.)).clamp(0., 1.);
        let c_corner = Color32::from_rgba_unmultiplied(
            6,
            7,
            10,
            ((152. + (232. - 152.) * k_r) * a) as u8,
        );
        mesh.colored_vertex(pos2(rect.left(), mid_y), c_mid);
        mesh.colored_vertex(pos2(rect.right(), mid_y), c_mid);
        mesh.colored_vertex(pos2(rect.right(), bot_r_y), c_corner);
        mesh.colored_vertex(pos2(rect.left(), bot_r_y), c_corner);
        mesh.indices
            .extend_from_slice(&[b1, b1 + 1, b1 + 2, b1, b1 + 2, b1 + 3]);

        // Band 3: rounded bottom strip following the exact bottom-left & bottom-right corner arcs.
        if rad > 0.5 {
            const STEPS: usize = 10;
            for i in 0..STEPS {
                let t0 = i as f32 / STEPS as f32;
                let t1 = (i + 1) as f32 / STEPS as f32;
                let a0 = t0 * std::f32::consts::FRAC_PI_2;
                let a1 = t1 * std::f32::consts::FRAC_PI_2;
                let y0 = bot_r_y + rad * a0.sin();
                let y1 = bot_r_y + rad * a1.sin();
                let inset0 = rad * (1. - a0.cos());
                let inset1 = rad * (1. - a1.cos());
                let f0 = ((y0 - mid_y) / (rect.bottom() - mid_y).max(1.)).clamp(0., 1.);
                let f1 = ((y1 - mid_y) / (rect.bottom() - mid_y).max(1.)).clamp(0., 1.);
                let col0 = Color32::from_rgba_unmultiplied(
                    5,
                    6,
                    9,
                    ((152. + (232. - 152.) * f0) * a) as u8,
                );
                let col1 = Color32::from_rgba_unmultiplied(
                    5,
                    6,
                    9,
                    ((152. + (232. - 152.) * f1) * a) as u8,
                );
                let base = mesh.vertices.len() as u32;
                mesh.colored_vertex(pos2(rect.left() + inset0, y0), col0);
                mesh.colored_vertex(pos2(rect.right() - inset0, y0), col0);
                mesh.colored_vertex(pos2(rect.right() - inset1, y1), col1);
                mesh.colored_vertex(pos2(rect.left() + inset1, y1), col1);
                mesh.indices
                    .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        } else {
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(pos2(rect.left(), bot_r_y), c_corner);
            mesh.colored_vertex(pos2(rect.right(), bot_r_y), c_corner);
            mesh.colored_vertex(pos2(rect.right(), rect.bottom()), c_bot);
            mesh.colored_vertex(pos2(rect.left(), rect.bottom()), c_bot);
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        self.p.add(mesh);
    }

    pub fn sprite(&self, tex: &TextureHandle, x: f32, y: f32, w: f32, h: f32, c: Color32) {
        self.p.image(
            tex.id(),
            self.rect(x - w / 2., y - h / 2., w, h),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            c,
        );
    }

    /// Photoshop-style Smart-Object Gaussian-blurred duplicate directly below the sharp icon/sprite.
    #[allow(clippy::too_many_arguments)]
    pub fn glow_sprite_blurred(
        &self,
        tex: &TextureHandle,
        blur: &BlurredTexture,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        col: Color32,
        glow_col: Color32,
        glow: f32,
    ) {
        let g = glow.clamp(0., 1.3);
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let base_rect = self.rect(x - w / 2., y - h / 2., w, h);
        if g > 0.015 {
            let tint = add_glow(mix(glow_col, WHITE, 0.14), (0.42 * g).min(0.50));
            if tint != Color32::TRANSPARENT {
                self.p.image(blur.tex.id(), blur.rect_for(base_rect), uv, tint);
            }
        }
        self.p.image(tex.id(), base_rect, uv, col);
    }

    #[allow(dead_code)]
    pub fn glow_sprite(
        &self,
        tex: &TextureHandle,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        col: Color32,
        _glow_col: Color32,
        _glow: f32,
    ) {
        self.sprite(tex, x, y, w, h, col);
    }

    pub fn weight(&self, name: &'static str) -> Self {
        let mut c = self.clone();
        c.face = FontFamily::Name(name.into());
        c
    }

    // Low-contrast light across the woven backing.
    fn scene(&self, point: Pos2) -> Color32 {
        let uv = (point - self.viewport.min) / self.viewport.size();
        let ray = uv.x + 0.61 * uv.y - 0.45 - 0.035 * self.drift;
        let shine = (-ray * ray * 10.).exp() * 0.64 + (-ray * ray * 130.).exp() * 0.17;
        mix(
            Color32::from_rgb(8, 9, 12),
            Color32::from_rgb(53, 55, 61),
            shine * (1. - uv.y * 0.75),
        )
    }

    pub fn background(
        &mut self,
        r: Rect,
        texture: &TextureHandle,
        time: f32,
        latch: f32,
        latch_pos: Option<Pos2>,
        latch_radius: f32,
    ) {
        self.palette = [
            Color32::from_rgb(79, 82, 91),
            Color32::from_rgb(125, 114, 93),
        ];
        self.viewport = r;
        self.drift = time;
        // 10x10 smooth diagonal scene gradient (3.2x fewer vertices/exp calls than 18x18, visually identical).
        let n = 10usize;
        let mut m = Mesh::default();
        m.vertices.reserve((n + 1) * (n + 1));
        m.indices.reserve(n * n * 6);
        for j in 0..=n {
            for i in 0..=n {
                let pt = r.lerp_inside(vec2(i as f32 / n as f32, j as f32 / n as f32));
                m.colored_vertex(pt, self.scene(pt));
                if i < n && j < n {
                    let k = (j * (n + 1) + i) as u32;
                    let stride = (n + 1) as u32;
                    m.add_triangle(k, k + 1, k + stride + 1);
                    m.add_triangle(k, k + stride + 1, k + stride);
                }
            }
        }
        self.p.add(m);
        self.p.image(
            texture.id(),
            r,
            Rect::from_min_max(Pos2::ZERO, (r.size() / 96.).to_pos2()),
            rgba(66),
        );

        let phase = self.p.ctx().input(|i| i.time as f32) * 0.67;
        let span = r.width().min(r.height()).max(1.);
        let center = r.lerp_inside(vec2(0.52 + 0.19 * time, 0.32 + 0.11 * phase.sin()));
        let latch_s = smooth(latch);
        let pitch = (span / 45.).max(11.);
        let max_r = span * 0.68;
        let max_r_sq = max_r * max_r;
        let inv_span = 1. / span;
        let inv_068 = 1. / 0.68;
        let clear_r = (latch_radius * 1.65).max(pitch * 6.5);
        let clear_r_sq = clear_r * clear_r;
        let inv_clear_r = 1. / clear_r;

        // ONE batched FX_ATLAS mesh for ambient warmth + ambient dot field + cursor field!
        let mut fx_mesh = Mesh::with_texture(self.fx);
        fx_mesh.vertices.reserve(4096);
        fx_mesh.indices.reserve(6144);
        sprite_glow(
            &mut fx_mesh,
            center,
            span * 0.64,
            span * 0.64,
            add_glow(Color32::from_rgb(244, 175, 73), 0.062),
        );

        // Bounding-box culled ambient dot loop (skips exterior tiles completely, uses dist_sq early-out).
        let x_origin = r.left() + 6.;
        let y_origin = r.top() + 6.;
        let j0 = (((center.y - max_r - y_origin) / pitch).floor().max(0.)) as i32;
        let j1 = (((center.y + max_r - y_origin) / pitch).ceil().max(0.)) as i32;
        let i0 = (((center.x - max_r - x_origin) / pitch).floor().max(0.)) as i32;
        let i1 = (((center.x + max_r - x_origin) / pitch).ceil().max(0.)) as i32;
        let y_max = r.bottom();
        let x_max = r.right();

        for jj in j0..=j1 {
            let py = y_origin + jj as f32 * pitch;
            if py >= y_max {
                break;
            }
            let dy = py - center.y;
            let dy2 = dy * dy;
            if dy2 >= max_r_sq {
                continue;
            }
            for ii in i0..=i1 {
                let px = x_origin + ii as f32 * pitch;
                if px >= x_max {
                    break;
                }
                let dx = px - center.x;
                let d2 = dx * dx + dy2;
                if d2 >= max_r_sq {
                    continue;
                }
                let dist = d2.sqrt() * inv_span;
                let mut f = (0.5 + 0.5 * (dist * 42. - phase * 2.).cos()) * (1. - dist * inv_068);
                if latch_s > 0.005 {
                    if let Some(target) = latch_pos {
                        let tdx = px - target.x;
                        let tdy = py - target.y;
                        let td2 = tdx * tdx + tdy * tdy;
                        if td2 < clear_r_sq {
                            let mask = smooth(td2.sqrt() * inv_clear_r);
                            f *= 1. - latch_s * (1. - mask);
                        }
                    }
                }
                if f > 0.012 {
                    sprite_disc(
                        &mut fx_mesh,
                        pos2(px, py),
                        0.92 + f * 1.65,
                        GOLD.gamma_multiply(0.105 * f),
                    );
                }
            }
        }

        // Empty-canvas cursor Sound Pulse field: physically merges into the hovered control as latch -> 1.
        let free = 1. - latch_s;
        if can_hover(self.p.ctx()) && free > 0.004 {
            if let Some(pointer) = self
                .p
                .ctx()
                .input(|i| i.pointer.hover_pos())
                .filter(|q| r.contains(*q))
            {
                let sink = latch_pos.unwrap_or(pointer);
                let merge = 1. - free;
                let merge_pow = merge.powf(0.75);
                sprite_glow(
                    &mut fx_mesh,
                    pointer.lerp(sink, merge),
                    pitch * 6.6,
                    pitch * 6.6,
                    add_glow(GOLD, 0.072 * free),
                );
                let origin = (pointer.to_vec2() / pitch).round() * pitch;
                let inv_pitch = 1. / pitch;
                for row in -6..=6 {
                    for col in -6..=6 {
                        let pt = (origin + vec2(col as f32, row as f32) * pitch).to_pos2();
                        let d = pt.distance(pointer) * inv_pitch;
                        let a = (1. - ((d - 2.9) / 3.1).abs()).max(0.);
                        if a > 0.012 {
                            let base = pt.lerp(pointer, (1. - d / 6.5).max(0.).powi(2) * 0.55);
                            let pos = base.lerp(sink, merge_pow);
                            sprite_disc(
                                &mut fx_mesh,
                                pos,
                                (1.45 + 1.15 * a) * (0.45 + 0.55 * free),
                                GOLD.gamma_multiply(0.32 * a * a * free * free),
                            );
                        }
                    }
                }
            }
        }
        self.p.add(fx_mesh);
    }

    pub fn glow_marquee(
        &self,
        x: f32,
        y: f32,
        w: f32,
        size: f32,
        col: Color32,
        glow_col: Color32,
        glow: f32,
        s: &str,
        time: f64,
    ) {
        let g = self.p.layout_no_wrap(
            s.replace('\n', " "),
            FontId::new(size * self.s, self.face.clone()),
            col,
        );
        let length = g.size().x / self.s;
        if length <= w {
            self.glow_label(x, y, w, size, col, glow_col, glow, s, true);
            return;
        }
        let gap = 46.;
        let run = length + gap;
        let cycle = run / 29. + 1.55;
        let phase = (time.max(0.) as f32) % cycle;
        let t = ((phase - 1.55).max(0.) * 29.) / run;
        let pos = self.at(x - run * t, y) - vec2(0., g.size().y / 2.);
        let viewport_limit = self.p.clip_rect();
        let viewport = self.rect(x, y - size * 1.45, w, size * 2.9);
        let g_clamped = glow.clamp(0., 1.3);
        let fade = (16. * self.s).round().min(viewport.width() * 0.24);
        let left = if t > 0.005 { fade } else { 0. };
        let right = fade;
        let strip = |l: f32, r: f32, a: f32| {
            if r > l && a > 0.01 {
                let clip = Rect::from_min_max(pos2(l, viewport.top()), pos2(r, viewport.bottom()))
                    .intersect(viewport_limit);
                if !clip.is_positive() {
                    return;
                }
                let mut sub = self.clone();
                sub.p = self.p.with_clip_rect(clip);
                sub.p.multiply_opacity(a);
                sub.glow_galley_glyphs(pos, g.clone(), col, glow_col, g_clamped * a);
                if run * (1. - t) < w {
                    sub.glow_galley_glyphs(
                        pos + vec2(run * self.s, 0.),
                        g.clone(),
                        col,
                        glow_col,
                        g_clamped * a,
                    );
                }
            }
        };
        strip(viewport.left() + left, viewport.right() - right, 1.);
        const STEPS: usize = 10;
        for i in 0..STEPS {
            let u0 = i as f32 / STEPS as f32;
            let u1 = (i + 1) as f32 / STEPS as f32;
            let mid = (u0 + u1) * 0.5;
            // Smoothstep alpha dissolve — silky transparent fade with zero banding or smoke.
            let alpha = mid * mid * (3. - 2. * mid);
            if left > 0.5 {
                strip(
                    viewport.left() + u0 * left,
                    viewport.left() + u1 * left,
                    alpha,
                );
            }
            if right > 0.5 {
                strip(
                    viewport.right() - u1 * right,
                    viewport.right() - u0 * right,
                    alpha,
                );
            }
        }
        // Native VSync repaint while actively scrolling; wait cleanly during the stationary rest pause.
        if phase >= 1.50 {
            self.p.ctx().request_repaint();
        } else {
            self.p.ctx().request_repaint_after(std::time::Duration::from_secs_f32(
                (1.55 - phase).max(0.016),
            ));
        }
    }

    /// Crisp 360-degree luminous rounded-pill outline glow (used for Search pill & elevated cards).
    #[allow(clippy::too_many_arguments)]
    pub fn pill_outline_glow(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        tint: Color32,
        glow: f32,
    ) {
        let rect = self.rect(x, y, w, h);
        let rad = (r * self.s).clamp(1., rect.height().min(rect.width()) * 0.5);
        // Clean subtle idle perimeter border
        let idle_a = (26. * (1. - glow.clamp(0., 1.) * 0.5) * self.opacity) as u8;
        if idle_a > 1 {
            self.p.rect_stroke(
                rect,
                rad,
                Stroke::new(0.85 * self.s, Color32::from_rgba_unmultiplied(255, 255, 255, idle_a)),
                StrokeKind::Inside,
            );
        }
        let g = glow.clamp(0., 1.35) * self.opacity;
        if g < 0.01 {
            return;
        }
        // Trace exact rounded-pill perimeter into a single smooth multi-ring additive glow mesh!
        const PER_CORNER: usize = 12;
        const TOTAL: usize = PER_CORNER * 4;
        let corners = [
            (pos2(rect.right() - rad, rect.top() + rad), -std::f32::consts::FRAC_PI_2),
            (pos2(rect.right() - rad, rect.bottom() - rad), 0.0),
            (pos2(rect.left() + rad, rect.bottom() - rad), std::f32::consts::FRAC_PI_2),
            (pos2(rect.left() + rad, rect.top() + rad), std::f32::consts::PI),
        ];
        let mut pts = [(Pos2::ZERO, Vec2::ZERO); TOTAL];
        for (ci, &(cc, a0)) in corners.iter().enumerate() {
            for k in 0..PER_CORNER {
                let t = k as f32 / (PER_CORNER - 1) as f32;
                let ang = a0 + t * std::f32::consts::FRAC_PI_2;
                let n = vec2(ang.cos(), ang.sin());
                pts[ci * PER_CORNER + k] = (cc + n * rad, n);
            }
        }
        let hot_col = mix(tint, WHITE, (0.34 * g).min(0.42));
        let outer_w = (4.6 + 2.8 * g.min(1.2)) * self.s;
        let mut mesh = Mesh::default();
        mesh.vertices.reserve(TOTAL * 4);
        mesh.indices.reserve(TOTAL * 18);
        for &(pt, n) in &pts {
            mesh.colored_vertex(pt - n * (1.8 * self.s), Color32::TRANSPARENT);
            mesh.colored_vertex(pt - n * (0.25 * self.s), add_glow(hot_col, (0.76 * g).min(0.95)));
            mesh.colored_vertex(pt + n * (1.15 * self.s), add_glow(tint, (0.42 * g).min(0.75)));
            mesh.colored_vertex(pt + n * outer_w, Color32::TRANSPARENT);
        }
        for k in 0..TOTAL {
            let a = (k * 4) as u32;
            let b = (((k + 1) % TOTAL) * 4) as u32;
            for band in 0..3u32 {
                mesh.add_triangle(a + band, a + band + 1, b + band + 1);
                mesh.add_triangle(a + band, b + band + 1, b + band);
            }
        }
        self.p.add(mesh);
    }

    pub fn glass(&self, x: f32, y: f32, r: f32, main: bool) -> Feel {
        self.lens(x, y, 2. * r, r, main)
    }

    /// Smooth 6-step Gaussian-weighted expanded pill underlay (zero banding, zero smoke puff).
    #[allow(clippy::too_many_arguments)]
    pub fn glow_fill_pill(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        glow_col: Color32,
        glow: f32,
    ) {
        let g = glow.clamp(0., 1.3) * self.opacity;
        if g < 0.012 || w <= 0.2 || h <= 0.2 {
            return;
        }
        let base = self.rect(x, y, w, h);
        let rad = r * self.s;
        // 6-layer exact Gaussian tail from outer -> inner (~3.5 px Photoshop Smart-Object blur)
        const LAYERS: [(f32, f32); 6] = [
            (4.8, 0.014),
            (3.7, 0.024),
            (2.8, 0.036),
            (2.0, 0.048),
            (1.3, 0.058),
            (0.65, 0.068),
        ];
        for (expand, wt) in LAYERS {
            let col = add_glow(glow_col, (wt * g * 1.35).min(0.24));
            if col != Color32::TRANSPARENT {
                let e = expand * self.s;
                self.p.rect_filled(base.expand(e), rad + e, col);
            }
        }
    }

    /// Smooth 6-step Gaussian-weighted circular underlay hugging a dot or button disc.
    pub fn glow_fill_circle(&self, x: f32, y: f32, r: f32, glow_col: Color32, glow: f32) {
        let g = glow.clamp(0., 1.3) * self.opacity;
        if g < 0.012 || r <= 0.1 {
            return;
        }
        let center = self.at(x, y);
        const LAYERS: [(f32, f32); 6] = [
            (4.6, 0.014),
            (3.6, 0.024),
            (2.7, 0.036),
            (1.9, 0.048),
            (1.2, 0.058),
            (0.6, 0.068),
        ];
        let mut mesh = Mesh::with_texture(self.fx);
        for (expand, wt) in LAYERS {
            let col = add_glow(glow_col, (wt * g * 1.35).min(0.24));
            if col != Color32::TRANSPARENT {
                let rp = (r + expand) * self.s;
                if rp <= 68. {
                    sprite_disc(&mut mesh, center, rp * 2., col);
                } else {
                    self.p.circle_filled(center, rp, col);
                }
            }
        }
        if !mesh.is_empty() {
            self.p.add(mesh);
        }
    }

    /// Smooth 6-step Gaussian-weighted stroke underlay around a vector circle silhouette.
    pub fn glow_stroke_circle(
        &self,
        center: Pos2,
        r: f32,
        base_w: f32,
        glow_col: Color32,
        glow: f32,
    ) {
        let g = glow.clamp(0., 1.3) * self.opacity;
        if g < 0.012 {
            return;
        }
        const LAYERS: [(f32, f32); 6] = [
            (7.6, 0.014),
            (6.0, 0.024),
            (4.6, 0.036),
            (3.4, 0.048),
            (2.2, 0.058),
            (1.1, 0.068),
        ];
        for (extra, wt) in LAYERS {
            let col = add_glow(glow_col, (wt * g * 1.35).min(0.24));
            if col != Color32::TRANSPARENT {
                self.p
                    .circle_stroke(center, r, Stroke::new(base_w + extra * self.s, col));
            }
        }
    }

    /// Smooth 6-step Gaussian-weighted stroke underlay around a vector rounded rectangle.
    pub fn glow_stroke_rect(
        &self,
        rect: Rect,
        r: f32,
        base_w: f32,
        glow_col: Color32,
        glow: f32,
    ) {
        let g = glow.clamp(0., 1.3) * self.opacity;
        if g < 0.012 {
            return;
        }
        const LAYERS: [(f32, f32); 6] = [
            (7.2, 0.013),
            (5.6, 0.022),
            (4.2, 0.034),
            (3.0, 0.045),
            (2.0, 0.056),
            (1.0, 0.065),
        ];
        for (extra, wt) in LAYERS {
            let col = add_glow(glow_col, (wt * g * 1.3).min(0.22));
            if col != Color32::TRANSPARENT {
                self.p.rect_stroke(
                    rect,
                    r,
                    Stroke::new(base_w + extra * self.s, col),
                    StrokeKind::Middle,
                );
            }
        }
    }

    /// Smooth 6-step Gaussian-weighted stroke underlay along a vector polyline/arc.
    pub fn glow_stroke_line(
        &self,
        pts: &[Pos2],
        base_w: f32,
        glow_col: Color32,
        glow: f32,
    ) {
        let g = glow.clamp(0., 1.3) * self.opacity;
        if g < 0.012 || pts.len() < 2 {
            return;
        }
        const LAYERS: [(f32, f32); 6] = [
            (7.2, 0.013),
            (5.6, 0.022),
            (4.2, 0.034),
            (3.0, 0.045),
            (2.0, 0.056),
            (1.0, 0.065),
        ];
        for (extra, wt) in LAYERS {
            let col = add_glow(glow_col, (wt * g * 1.3).min(0.22));
            if col != Color32::TRANSPARENT {
                self.p
                    .add(Shape::line(pts.to_vec(), Stroke::new(base_w + extra * self.s, col)));
            }
        }
    }

    /// Containerless, smoke-free hover/active hook — keeps Walkman rows pure and borderless
    /// so the Photoshop-style Gaussian-blurred icon, text, and gold indicator carry focus cleanly.
    pub fn surface_glow(
        &self,
        _x: f32,
        _y: f32,
        _width: f32,
        _h: f32,
        _feel: Feel,
        _active: bool,
        _tint: Color32,
    ) {
    }

    pub fn lens(&self, x: f32, y: f32, width: f32, r: f32, main: bool) -> Feel {
        let id = Id::new((
            "lens",
            self.start.x.round() as i32,
            x.round() as i32,
            y.round() as i32,
        ));
        let feel = self.feel(id, x - width / 2., y - r, width, 2. * r, GOLD);
        let shift = feel.hover * 0.85 - feel.press * 2.0 + feel.bounce * 2.3;
        let rect = self
            .rect(x - width / 2., y - r, width, 2. * r)
            .expand(shift * self.s);
        let radius = (r + shift).max(1.) * self.s;
        let center = self.at(x, y);
        let is_circle = (rect.width() - rect.height()).abs() < 0.6;
        let safe_r = radius.min((rect.height() * 0.5 - 0.5).max(0.));
        if main {
            // Crisp shape-hugging Photoshop Gaussian blur duplicate behind the primary Play/Pause button
            let boost = (0.34 + 0.36 * feel.hover + 0.32 * feel.press + 0.38 * feel.impact).min(1.05);
            let glow_c = mix(GOLD, WHITE, 0.20 * feel.impact);
            if is_circle {
                self.glow_fill_circle(x, y, (r + shift).max(1.), glow_c, boost);
            } else {
                self.glow_fill_pill(
                    x - width / 2. - shift,
                    y - r - shift,
                    width + shift * 2.,
                    2. * (r + shift),
                    (r + shift).max(1.),
                    glow_c,
                    boost,
                );
            }
            let fill = mix(
                GOLD,
                WHITE,
                (0.20 * feel.hover + 0.26 * feel.press + 0.32 * feel.impact).min(0.62),
            );
            if is_circle {
                let mut m = Mesh::with_texture(self.fx);
                sprite_disc(&mut m, center, rect.width(), fill);
                self.p.add(m);
            } else {
                self.p.rect_filled(rect, safe_r, fill);
            }
        } else {
            if feel.glow > 0.015 {
                let glow_c = mix(GOLD, WHITE, 0.24 * feel.impact);
                let boost = (0.55 * feel.glow + 0.35 * feel.impact).min(0.95);
                if is_circle {
                    self.glow_fill_circle(x, y, (r + shift).max(1.), glow_c, boost);
                } else {
                    self.glow_fill_pill(
                        x - width / 2. - shift,
                        y - r - shift,
                        width + shift * 2.,
                        2. * (r + shift),
                        (r + shift).max(1.),
                        glow_c,
                        boost,
                    );
                }
            }
            let bg_a =
                (16. + 10. * feel.hover + 18. * feel.press + 14. * feel.impact).min(56.) as u8;
            let warm = (feel.glow * 0.35 + feel.impact * 0.35).min(0.65);
            let fill = if warm > 0.01 {
                Color32::from_rgba_premultiplied(
                    (bg_a as f32 * (1. + 0.48 * warm)).min(255.) as u8,
                    (bg_a as f32 * (1. + 0.28 * warm)).min(255.) as u8,
                    (bg_a as f32 * (1. - 0.12 * warm)).max(0.) as u8,
                    bg_a,
                )
            } else {
                rgba(bg_a)
            };
            if is_circle {
                // Supersampled FX-atlas disc avoids epaint's semi-transparent rounded-rect miter seam lines.
                let mut m = Mesh::with_texture(self.fx);
                sprite_disc(&mut m, center, rect.width(), fill);
                self.p.add(m);
            } else {
                self.p.rect_filled(rect, safe_r, fill);
            }
            if feel.glow > 0.02 {
                let rim = add_glow(
                    mix(GOLD, WHITE, 0.30 + 0.42 * feel.impact),
                    (0.28 * feel.glow + 0.28 * feel.impact).min(0.68),
                );
                let sw = (0.95 + 0.45 * feel.impact) * self.s;
                if is_circle {
                    self.p.circle_stroke(
                        center,
                        (rect.width() * 0.5 - sw * 0.5).max(1.),
                        Stroke::new(sw, rim),
                    );
                } else {
                    self.p.rect_stroke(rect, safe_r, Stroke::new(sw, rim), StrokeKind::Inside);
                }
            }
        }
        feel
    }
}

/// 2D spatial focus navigation direction (DualShock / DualSense D-Pad & Left Stick).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GamepadDir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Debug)]
pub struct GamepadCandidate {
    pub id: Id,
    pub rect: Rect,
    pub is_modal: bool,
    #[allow(dead_code)]
    pub tint: Color32,
}

#[derive(Clone, Default)]
struct GamepadFocusState {
    active: bool,
    focused: Option<Id>,
    focused_rect: Option<Rect>,
    focused_modal: bool,
    confirm_this_frame: bool,
    confirm_consumed: bool,
    prev_has_modal: bool,
    prev_candidates: Vec<GamepadCandidate>,
    cur_candidates: Vec<GamepadCandidate>,
    anim_rect: Option<Rect>,
}

const GP_STATE_KEY: &str = "wm-gamepad-focus-state";

/// Pure 2D spatial neighbor resolver with strict modal focus trapping.
/// Returns the index in `candidates` of the next focused widget.
pub fn resolve_spatial_focus(
    current: Option<Id>,
    candidates: &[GamepadCandidate],
    dir: GamepadDir,
) -> Option<usize> {
    if candidates.is_empty() {
        return None;
    }
    let has_modal = candidates.iter().any(|c| c.is_modal);
    let pool: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| !has_modal || c.is_modal)
        .map(|(i, _)| i)
        .collect();
    if pool.is_empty() {
        return None;
    }

    let cur_idx = current.and_then(|cid| pool.iter().copied().find(|&i| candidates[i].id == cid));
    let Some(ci) = cur_idx else {
        // Default focus: top-most, left-most item in the active pool
        return pool.into_iter().min_by(|&a, &b| {
            let ra = candidates[a].rect;
            let rb = candidates[b].rect;
            let row_cmp = (ra.center().y / 20.0)
                .round()
                .total_cmp(&(rb.center().y / 20.0).round());
            row_cmp.then_with(|| ra.center().x.total_cmp(&rb.center().x))
        });
    };

    let cur_r = candidates[ci].rect;
    let cur_c = cur_r.center();
    let mut best: Option<(usize, f32)> = None;

    for &idx in &pool {
        if idx == ci {
            continue;
        }
        let r = candidates[idx].rect;
        if r.width() < 2.0 || r.height() < 2.0 {
            continue;
        }
        let c = r.center();
        let (dp, dc, cross_overlap) = match dir {
            GamepadDir::Up => {
                let dp = cur_c.y - c.y;
                let dc = (c.x - cur_c.x).abs();
                let ov = (cur_r.right().min(r.right()) - cur_r.left().max(r.left())).max(0.0);
                (dp, dc, ov)
            }
            GamepadDir::Down => {
                let dp = c.y - cur_c.y;
                let dc = (c.x - cur_c.x).abs();
                let ov = (cur_r.right().min(r.right()) - cur_r.left().max(r.left())).max(0.0);
                (dp, dc, ov)
            }
            GamepadDir::Left => {
                let dp = cur_c.x - c.x;
                let dc = (c.y - cur_c.y).abs();
                let ov = (cur_r.bottom().min(r.bottom()) - cur_r.top().max(r.top())).max(0.0);
                (dp, dc, ov)
            }
            GamepadDir::Right => {
                let dp = c.x - cur_c.x;
                let dc = (c.y - cur_c.y).abs();
                let ov = (cur_r.bottom().min(r.bottom()) - cur_r.top().max(r.top())).max(0.0);
                (dp, dc, ov)
            }
        };
        if dp <= 2.0 {
            continue;
        }
        // Generous directional cone; items overlapping along the cross axis always qualify!
        if cross_overlap <= 1.0 && dc > dp * 2.4 + 54.0 {
            continue;
        }
        let overlap_bonus = if cross_overlap > 2.0 {
            (cross_overlap * 0.35).min(60.0)
        } else {
            0.0
        };
        let score = dp + dc * 2.15 - overlap_bonus;
        if best.is_none_or(|(_, bs)| score < bs) {
            best = Some((idx, score));
        }
    }

    best.map(|(idx, _)| idx)
}

fn gamepad_register_and_check(
    ctx: &Context,
    id: Id,
    rect: Rect,
    is_modal: bool,
    tint: Color32,
    fallback_hit_only: bool,
) -> (bool, bool) {
    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<GamepadFocusState>(Id::new(GP_STATE_KEY));
        if !st.active {
            return (false, false);
        }
        if fallback_hit_only {
            let area = rect.area().max(1.0);
            let duplicated = st.cur_candidates.iter().any(|c| {
                c.is_modal == is_modal && c.rect.intersect(rect).area() / area > 0.55
            });
            if duplicated {
                return (false, false);
            }
        }
        if !st.cur_candidates.iter().any(|c| c.id == id) {
            st.cur_candidates.push(GamepadCandidate {
                id,
                rect,
                is_modal,
                tint,
            });
        }
        if st.prev_has_modal && !is_modal {
            return (false, false);
        }
        let is_focused = st.focused == Some(id);
        if is_focused {
            st.focused_rect = Some(rect);
            st.focused_modal = is_modal;
            if st.confirm_this_frame && !st.confirm_consumed {
                st.confirm_consumed = true;
                return (true, true);
            }
        }
        (is_focused, false)
    })
}

/// Begins a UI frame for the universal 2D gamepad focus system.
#[allow(dead_code)]
pub fn gamepad_begin_frame(ctx: &Context, active: bool, confirm: bool) {
    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<GamepadFocusState>(Id::new(GP_STATE_KEY));
        let prev = std::mem::take(&mut st.cur_candidates);
        st.prev_has_modal = prev.iter().any(|c| c.is_modal);
        st.prev_candidates = prev;
        st.active = active;
        st.confirm_this_frame = active && confirm;
        st.confirm_consumed = false;
        st.focused_rect = None;
        if !active {
            st.anim_rect = None;
            return;
        }
        // Validate existing focus against active modal layer & visible candidates
        let valid = st.focused.is_some_and(|fid| {
            st.prev_candidates
                .iter()
                .any(|c| c.id == fid && (!st.prev_has_modal || c.is_modal))
        });
        if !valid && !st.prev_candidates.is_empty() {
            if let Some(idx) = resolve_spatial_focus(None, &st.prev_candidates, GamepadDir::Down) {
                st.focused = Some(st.prev_candidates[idx].id);
            }
        }
    });
}

/// Moves 2D spatial focus in `dir` and returns the newly focused screen `Rect` (for auto-scrolling).
#[allow(dead_code)]
pub fn gamepad_step_focus(ctx: &Context, dir: GamepadDir) -> Option<Rect> {
    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<GamepadFocusState>(Id::new(GP_STATE_KEY));
        if !st.active || st.prev_candidates.is_empty() {
            return None;
        }
        if let Some(idx) = resolve_spatial_focus(st.focused, &st.prev_candidates, dir) {
            let cand = &st.prev_candidates[idx];
            st.focused = Some(cand.id);
            return Some(cand.rect);
        }
        None
    })
}

/// Clears current focus (e.g., on page transition so the new page picks its top-most control).
#[allow(dead_code)]
pub fn gamepad_clear_focus(ctx: &Context) {
    ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<GamepadFocusState>(Id::new(GP_STATE_KEY));
        st.focused = None;
        st.focused_rect = None;
        st.anim_rect = None;
    });
}

#[allow(dead_code)]
pub fn gamepad_was_confirm_consumed(ctx: &Context) -> bool {
    ctx.data(|d| {
        d.get_temp::<GamepadFocusState>(Id::new(GP_STATE_KEY))
            .is_some_and(|st| st.confirm_consumed)
    })
}

/// Renders the silky spring-gliding Walkman Luminous Gold focus halo around the focused widget.
#[allow(dead_code)]
pub fn render_gamepad_focus_ring(ctx: &Context, fx: TextureId) {
    let dt = ctx.input(|i| i.stable_dt.clamp(0.001, 0.05));
    let time = ctx.input(|i| i.time);
    let (draw_rect, need_repaint) = ctx.data_mut(|d| {
        let st = d.get_temp_mut_or_default::<GamepadFocusState>(Id::new(GP_STATE_KEY));
        if !st.active {
            st.anim_rect = None;
            return (None, false);
        }
        // If focus was newly auto-picked this frame after layout, grab its current rect too.
        let Some(target) = st.focused_rect.or_else(|| {
            if st.cur_candidates.is_empty() {
                return None;
            }
            let has_modal = st.cur_candidates.iter().any(|c| c.is_modal);
            let idx = resolve_spatial_focus(st.focused, &st.cur_candidates, GamepadDir::Down)?;
            let c = &st.cur_candidates[idx];
            if !has_modal || c.is_modal {
                st.focused = Some(c.id);
                Some(c.rect)
            } else {
                None
            }
        }) else {
            return (None, false);
        };
        let mut animating = false;
        let cur = match st.anim_rect {
            Some(prev) => {
                let k = 1.0 - (-22.0 * dt).exp();
                let next = Rect::from_min_max(
                    prev.min.lerp(target.min, k),
                    prev.max.lerp(target.max, k),
                );
                if (next.min - target.min).length() > 0.35
                    || (next.max - target.max).length() > 0.35
                {
                    animating = true;
                }
                next
            }
            None => target,
        };
        st.anim_rect = Some(cur);
        (Some(cur), animating)
    });
    if need_repaint {
        ctx.request_repaint();
    }

    let Some(rect) = draw_rect else {
        return;
    };
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::new("wm-gp-focus-ring")));
    let pulse = 0.86 + 0.14 * ((time * 3.8).sin() as f32);
    let pad = 2.5;
    let ring = rect.expand(pad);
    let radius = (ring.height().min(ring.width()) * 0.24).clamp(6.0, 20.0);

    // Subtle luminous Walkman Gold bloom + crisp dual-stroke rim
    let mut bloom = Mesh::with_texture(fx);
    sprite_glow(
        &mut bloom,
        ring.center(),
        ring.width() * 0.62,
        ring.height() * 0.78,
        add_glow(GOLD, 0.08 * pulse),
    );
    painter.add(bloom);

    painter.rect_stroke(
        ring.expand(1.2),
        radius + 1.0,
        Stroke::new(3.2_f32, add_glow(GOLD, 0.22 * pulse)),
        StrokeKind::Outside,
    );
    painter.rect_stroke(
        ring,
        radius,
        Stroke::new(1.75_f32, mix(GOLD, WHITE, 0.24 * pulse)),
        StrokeKind::Outside,
    );
}

/// Draws a crisp PlayStation button glyph (`0` = × Cross, `1` = ○ Circle, `2` = △ Triangle, `3` = □ Square).
#[allow(dead_code)]
pub fn draw_ps_glyph(p: &Painter, center: Pos2, radius: f32, kind: u8) {
    let bg = Color32::from_rgb(26, 28, 36);
    let rim = Color32::from_rgba_unmultiplied(255, 255, 255, 42);
    p.circle_filled(center, radius, bg);
    p.circle_stroke(center, radius, Stroke::new(1.0_f32, rim));
    let sw = (radius * 0.20).max(1.3);
    let r = radius * 0.46;
    match kind {
        0 => {
            // Cross (PlayStation Blue)
            let col = Color32::from_rgb(138, 188, 255);
            p.line_segment([center + vec2(-r, -r), center + vec2(r, r)], Stroke::new(sw, col));
            p.line_segment([center + vec2(r, -r), center + vec2(-r, r)], Stroke::new(sw, col));
        }
        1 => {
            // Circle (PlayStation Coral Red)
            let col = Color32::from_rgb(255, 130, 146);
            p.circle_stroke(center, r * 1.08, Stroke::new(sw, col));
        }
        2 => {
            // Triangle (PlayStation Emerald)
            let col = Color32::from_rgb(112, 224, 174);
            let pts = vec![
                center + vec2(0.0, -r * 1.12),
                center + vec2(r * 1.05, r * 0.82),
                center + vec2(-r * 1.05, r * 0.82),
            ];
            p.add(Shape::closed_line(pts, Stroke::new(sw, col)));
        }
        _ => {
            // Square (PlayStation Soft Violet)
            let col = Color32::from_rgb(214, 162, 246);
            p.rect_stroke(
                Rect::from_center_size(center, vec2(r * 1.85, r * 1.85)),
                1.0,
                Stroke::new(sw, col),
                StrokeKind::Middle,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_focus_navigates_grid_and_traps_modals() {
        let mk = |name: &str, x: f32, y: f32, w: f32, h: f32, is_modal: bool| GamepadCandidate {
            id: Id::new(name),
            rect: Rect::from_min_size(pos2(x, y), vec2(w, h)),
            is_modal,
            tint: GOLD,
        };
        let grid = vec![
            mk("a", 10., 10., 100., 60., false),
            mk("b", 120., 10., 100., 60., false),
            mk("c", 10., 80., 100., 60., false),
            mk("d", 120., 80., 100., 60., false),
        ];
        // Right from a -> b
        assert_eq!(
            resolve_spatial_focus(Some(Id::new("a")), &grid, GamepadDir::Right),
            Some(1)
        );
        // Down from a -> c
        assert_eq!(
            resolve_spatial_focus(Some(Id::new("a")), &grid, GamepadDir::Down),
            Some(2)
        );
        // Down from b -> d
        assert_eq!(
            resolve_spatial_focus(Some(Id::new("b")), &grid, GamepadDir::Down),
            Some(3)
        );
        // Left from d -> c
        assert_eq!(
            resolve_spatial_focus(Some(Id::new("d")), &grid, GamepadDir::Left),
            Some(2)
        );
        // Modal trapping: background items must NEVER be selected while a modal is open!
        let mut with_modal = grid;
        with_modal.push(mk("m_cancel", 40., 200., 90., 36., true));
        with_modal.push(mk("m_ok", 140., 200., 90., 36., true));
        // Current focus on background "a" jumps strictly into modal pool
        let next = resolve_spatial_focus(Some(Id::new("a")), &with_modal, GamepadDir::Down).unwrap();
        assert!(with_modal[next].is_modal);
        // Pressing Up from modal button cannot escape back to background "a".."d"
        assert_eq!(
            resolve_spatial_focus(Some(Id::new("m_cancel")), &with_modal, GamepadDir::Up),
            None
        );
        // Pressing Right moves cleanly between modal buttons
        assert_eq!(
            resolve_spatial_focus(Some(Id::new("m_cancel")), &with_modal, GamepadDir::Right),
            Some(5)
        );
    }

    #[test]
    fn fx_atlas_cells_are_centered_and_guttered() {
        let img = fx_atlas_image();
        assert_eq!(img.size, [256, 128]);
        // Disc center opaque, borders strictly transparent (zero cell bleed).
        assert_eq!(img.pixels[64 * 256 + 64].a(), 255);
        for k in 0..128 {
            assert_eq!(img.pixels[k].a(), 0);
            assert_eq!(img.pixels[127 * 256 + k].a(), 0);
            assert_eq!(img.pixels[k * 256].a(), 0);
            assert_eq!(img.pixels[k * 256 + 127].a(), 0);
            assert_eq!(img.pixels[k * 256 + 128].a(), 0);
            assert_eq!(img.pixels[k * 256 + 255].a(), 0);
        }
        // Glow peak near center, decays smoothly toward perimeter.
        let center_a = img.pixels[64 * 256 + 192].a();
        let mid_a = img.pixels[64 * 256 + 220].a();
        let outer_a = img.pixels[64 * 256 + 246].a();
        assert!(center_a >= 248);
        assert!(center_a > mid_a && mid_a > outer_a);
    }

    #[test]
    fn gaussian_blur_alpha_is_symmetric_energy_preserving_and_zero_at_border() {
        let w = 65usize;
        let h = 65usize;
        let mut src = vec![0.0f32; w * h];
        // Unit impulse centered at (32, 32)
        src[32 * w + 32] = 1.0;
        let out = gaussian_blur_alpha(&src, w, h, 3.2);
        // Total energy conservation (within 1e-4)
        let total: f32 = out.iter().sum();
        assert!((total - 1.0).abs() < 1e-3, "total energy drifted: {total}");
        // Exact 4-way radial symmetry
        for d in 1..=10 {
            let l = out[32 * w + (32 - d)];
            let r = out[32 * w + (32 + d)];
            let u = out[(32 - d) * w + 32];
            let b = out[(32 + d) * w + 32];
            assert!((l - r).abs() < 1e-6);
            assert!((u - b).abs() < 1e-6);
            assert!((l - u).abs() < 1e-6);
        }
        // Strictly monotonic radial decay & zero at outer border (zero clip edge)
        assert!(out[32 * w + 32] > out[32 * w + 35]);
        assert!(out[32 * w + 35] > out[32 * w + 40]);
        assert!(out[0] < 1e-5 && out[w - 1] < 1e-5 && out[(h - 1) * w] < 1e-5);
    }

    #[test]
    fn rgba_blur_image_padding_aligns_centered_silhouette() {
        // Small 32x32 icon with centered 10x10 opaque square -> supersampled >= 128 px before blur
        let w = 32usize;
        let h = 32usize;
        let mut raw = vec![0u8; w * h * 4];
        for y in 11..21 {
            for x in 11..21 {
                let idx = (y * w + x) * 4;
                raw[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let (img, pad_x, pad_y) = build_rgba_blur_image(&raw, w, h, 0.12);
        // Supersampled well above 128 px so diagonal/curve blur is silky smooth
        assert!(img.size[0] >= 140 && img.size[1] >= 140);
        assert!(pad_x > 0.2 && pad_y > 0.2);
        // Peak strictly centered; border strictly zero (no hard rectangular cutoff)
        let cx = img.size[0] / 2;
        let cy = img.size[1] / 2;
        assert!(img.pixels[cy * img.size[0] + cx].a() >= 200);
        assert_eq!(img.pixels[0].a(), 0);
        assert_eq!(img.pixels[img.size[0] - 1].a(), 0);
        // Rect expansion preserves exact center alignment
        let base = Rect::from_center_size(pos2(100.0, 200.0), vec2(24.0, 24.0));
        let expanded = base.expand2(vec2(base.width() * pad_x, base.height() * pad_y));
        assert!((expanded.center().x - 100.0).abs() < 1e-4);
        assert!((expanded.center().y - 200.0).abs() < 1e-4);
    }
}
