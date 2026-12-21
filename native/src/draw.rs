use eframe::egui::{epaint::Mesh, *};

pub const WHITE: Color32 = Color32::WHITE;
pub const DIM: Color32 = Color32::from_gray(191);
pub const GOLD: Color32 = Color32::from_rgb(255, 206, 113);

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
    pub fn new(
        p: Painter,
        bloom: Painter,
        fx: TextureId,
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
        if inside && hover_ok {
            self.attract(x, y, w, h, tint);
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        }
        let hover = smooth(ctx.animate_bool_with_time(id.with("h"), inside && hover_ok, 0.21));
        let press = ctx.animate_bool_with_time(id.with("p"), inside && self.held, 0.09);
        let clicked = inside && self.clicked;
        if clicked {
            let now = ctx.input(|i| i.time);
            ctx.data_mut(|d| {
                d.insert_temp(id.with("tap"), now);
                d.insert_temp(Id::new("tap-wave-pos"), ptr_screen);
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
        let ptr_screen = self.at(self.pointer.x, self.pointer.y);
        if self.inside(x, y, w, h) && self.p.clip_rect().contains(ptr_screen) {
            self.attract(x, y, w, h, GOLD);
            if can_hover(self.p.ctx()) {
                self.p.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if self.clicked {
                self.p.ctx().data_mut(|d| d.insert_temp(Id::new("tap-wave-pos"), ptr_screen));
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

    /// Renders crisp 4-tap luminous glyph edges + core text WITHOUT adding an unclipped ambient smoke bloom.
    /// Used by `glow_marquee` strips so edge fading never multiplies unclipped background smoke.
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
            if self.glint < 0.02 || g > self.glint * 0.90 {
                let edge = add_glow(mix(glow_col, WHITE, 0.28), 0.046 * g);
                if edge != Color32::TRANSPARENT {
                    let d = 0.95 * self.s;
                    for off in [vec2(d, d), vec2(-d, d), vec2(d, -d), vec2(-d, -d)] {
                        self.p
                            .galley_with_override_text_color(pos + off, galley.clone(), edge);
                    }
                }
            }
            let core = mix(col, WHITE, (0.14 * g).min(0.22));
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
        let g = glow.clamp(0., 1.3);
        if g > 0.015 {
            // Restrained 2-triangle Gaussian glow behind text (less diffuse smoke, crisp letter edges).
            let center = pos + galley.size() * 0.5;
            self.ambient_ellipse(
                center,
                (galley.size().x * 0.58).max(20. * self.s),
                (galley.size().y * 1.04).max(12. * self.s),
                glow_col,
                0.042 * g,
            );
            self.glow_galley_glyphs(pos, galley, col, glow_col, g);
            return;
        }
        self.p.galley(pos, galley, col);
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
        self.p.add(
            epaint::RectShape::filled(rect, r * self.s, WHITE)
                .with_texture(tex.id(), Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))),
        );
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

    pub fn glow_sprite(
        &self,
        tex: &TextureHandle,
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
            self.ambient_glow(
                self.at(x, y),
                w.max(h) * 0.88 * self.s,
                glow_col,
                0.068 * g,
            );
            if self.glint < 0.02 || g > self.glint * 0.90 {
                let edge = add_glow(mix(glow_col, WHITE, 0.34), 0.080 * g);
                if edge != Color32::TRANSPARENT {
                    let d = 1.0 * self.s;
                    for off in [vec2(d, d), vec2(-d, d), vec2(d, -d), vec2(-d, -d)] {
                        self.p.image(tex.id(), base_rect.translate(off), uv, edge);
                    }
                }
            }
        }
        self.p.image(tex.id(), base_rect, uv, col);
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
        // Emit AT MOST ONE restrained luminance glow strictly constrained inside the visible marquee
        // viewport (never centered on off-screen title length, never stacked across fade strips!).
        let g_clamped = glow.clamp(0., 1.3);
        if g_clamped > 0.015 {
            self.ambient_ellipse(
                viewport.center(),
                (w * 0.44).min(length * 0.48).max(18.) * self.s,
                (g.size().y * 0.85).max(11. * self.s),
                glow_col,
                0.026 * g_clamped,
            );
        }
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

    /// Unclipped smooth Gaussian ambient glow (1 textured quad = 2 triangles, zero panel clipping).
    pub fn ambient_glow(&self, center: Pos2, r: f32, col: Color32, power: f32) {
        self.ambient_ellipse(center, r, r, col, power);
    }

    /// Unclipped smooth elliptical Gaussian bloom (1 textured quad = 2 triangles).
    pub fn ambient_ellipse(&self, center: Pos2, rx: f32, ry: f32, col: Color32, power: f32) {
        let p = power * self.opacity;
        if p < 0.002 || rx <= 0.5 || ry <= 0.5 {
            return;
        }
        let mut mesh = Mesh::with_texture(self.fx);
        sprite_glow(&mut mesh, center, rx, ry, add_glow(col, p));
        self.bloom.add(mesh);
    }

    pub fn halo(&self, center: Pos2, r: f32, col: Color32, power: f32) {
        self.ambient_glow(center, r, col, power);
    }

    /// Borderless, dot-free surface luminance for tiles, rows, and navigation items.
    /// Batches outer + core Gaussian bloom into ONE 2-quad mesh on the unclipped bloom layer.
    pub fn surface_glow(
        &self,
        x: f32,
        y: f32,
        width: f32,
        h: f32,
        feel: Feel,
        active: bool,
        tint: Color32,
    ) {
        let g = feel.glow;
        let base = if active { 0.24 } else { 0. };
        let strength = g.max(base);
        if strength < 0.005 {
            return;
        }
        let center = pos2(x + width * 0.44, y);
        let target = if feel.hover > 0.01 && can_hover(self.p.ctx()) {
            let near = pos2(
                self.pointer.x.clamp(x + width * 0.14, x + width * 0.86),
                self.pointer.y.clamp(y - h * 0.26, y + h * 0.26),
            );
            center.lerp(near, 0.34 * feel.hover)
        } else {
            center
        };
        let pos = self.at(target.x, target.y);
        let rx = self.s * (width * 0.54).clamp(54., 156.);
        let ry = self.s * (h * 0.72).clamp(28., 80.);
        let mut mesh = Mesh::with_texture(self.fx);
        sprite_glow(
            &mut mesh,
            pos,
            rx,
            ry,
            add_glow(tint, 0.055 * strength * self.opacity),
        );
        let core = (g * 0.85 + feel.impact * 0.60).min(1.3);
        if core > 0.02 {
            sprite_glow(
                &mut mesh,
                pos,
                rx * 0.54,
                ry * 0.56,
                add_glow(
                    mix(tint, WHITE, 0.28 + 0.34 * feel.impact),
                    0.036 * core * self.opacity,
                ),
            );
        }
        self.bloom.add(mesh);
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
            let boost = 0.14 + 0.20 * feel.hover + 0.24 * feel.press + 0.30 * feel.impact;
            self.ambient_ellipse(
                center,
                (width * 0.60 + r * 0.50) * self.s,
                r * 1.78 * self.s,
                mix(GOLD, WHITE, 0.28 * feel.impact),
                boost.min(0.48),
            );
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
            if feel.glow > 0.01 {
                self.ambient_ellipse(
                    center,
                    (width * 0.56 + r * 0.52) * self.s,
                    r * 1.72 * self.s,
                    mix(GOLD, WHITE, 0.30 * feel.impact),
                    (0.095 * feel.glow + 0.11 * feel.impact).min(0.32),
                );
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
