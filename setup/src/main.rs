#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use eframe::egui::{self, epaint, *};
use std::{
    path::PathBuf,
    process::Command,
    sync::mpsc::{self, Receiver},
    thread,
};

const GOLD: Color32 = Color32::from_rgb(255, 206, 113);
const WHITE: Color32 = Color32::WHITE;
const DISC_U0: f32 = 0.5 / 256.;
const DISC_U1: f32 = 127.5 / 256.;
const GLOW_U0: f32 = 128.5 / 256.;
const GLOW_U1: f32 = 255.5 / 256.;
const CELL_V0: f32 = 0.5 / 128.;
const CELL_V1: f32 = 127.5 / 128.;
const DISC_QUAD_SCALE: f32 = 63.5 / 56.0;

#[cfg(target_os = "windows")]
const PAYLOAD: &[u8] = include_bytes!("../../dist/Walkman-Windows-x64.msi");
#[cfg(target_os = "linux")]
const PAYLOAD: &[u8] = include_bytes!("../../dist/Walkman-Linux-x64.tar.gz");
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
const PAYLOAD: &[u8] = &[];

const MARK_PNG: &[u8] = include_bytes!("../../native/assets/mark.png");
const ICON_PNG: &[u8] = include_bytes!("../../native/assets/icon.png");

fn rgba(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}

fn mix(a: Color32, b: Color32, f: f32) -> Color32 {
    let f = f.clamp(0., 1.);
    let lerp = |x: u8, y: u8| (x as f32 * (1. - f) + y as f32 * f) as u8;
    Color32::from_rgb(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()))
}

fn add_glow(col: Color32, strength: f32) -> Color32 {
    let k = strength.clamp(0., 1.);
    let r = (col.r() as f32 * k).round().min(255.) as u8;
    let g = (col.g() as f32 * k).round().min(255.) as u8;
    let b = (col.b() as f32 * k).round().min(255.) as u8;
    if r == 0 && g == 0 && b == 0 {
        return Color32::TRANSPARENT;
    }
    Color32::from_rgba_premultiplied(r, g, b, 1)
}

fn ease(v: f32) -> f32 {
    let t = v.clamp(0., 1.);
    t * t * t * (10. + t * (-15. + 6. * t))
}

fn build_fx_atlas(ctx: &Context) -> TextureHandle {
    const BAYER: [[f32; 4]; 4] = [
        [0., 8., 2., 10.],
        [12., 4., 14., 6.],
        [3., 11., 1., 9.],
        [15., 7., 13., 5.],
    ];
    let mut pixels = vec![Color32::TRANSPARENT; 256 * 128];
    for y in 0..128usize {
        for x in 0..128usize {
            if x > 0 && x < 127 && y > 0 && y < 127 {
                let mut hit = 0.0f32;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let dx = x as f32 + (sx as f32 + 0.5) * 0.25 - 64.0;
                        let dy = y as f32 + (sy as f32 + 0.5) * 0.25 - 64.0;
                        hit += (56.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                    }
                }
                let a = ((hit / 16.0) * 255.0).round().clamp(0., 255.) as u8;
                if a > 0 {
                    pixels[y * 256 + x] = rgba(a);
                }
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
                    let ga = ((g + dither).clamp(0., 1.) * 255.0).round() as u8;
                    if ga > 0 {
                        pixels[y * 256 + (128 + x)] = rgba(ga);
                    }
                }
            }
        }
    }
    ctx.load_texture(
        "FX Atlas",
        ColorImage {
            size: [256, 128],
            pixels,
        },
        TextureOptions {
            magnification: TextureFilter::Linear,
            minification: TextureFilter::Linear,
            wrap_mode: TextureWrapMode::ClampToEdge,
            mipmap_mode: None,
        },
    )
}

fn push_quad(mesh: &mut epaint::Mesh, center: Pos2, hx: f32, hy: f32, u0: f32, u1: f32, col: Color32) {
    let base = mesh.vertices.len() as u32;
    mesh.vertices.push(epaint::Vertex { pos: pos2(center.x - hx, center.y - hy), uv: pos2(u0, CELL_V0), color: col });
    mesh.vertices.push(epaint::Vertex { pos: pos2(center.x + hx, center.y - hy), uv: pos2(u1, CELL_V0), color: col });
    mesh.vertices.push(epaint::Vertex { pos: pos2(center.x + hx, center.y + hy), uv: pos2(u1, CELL_V1), color: col });
    mesh.vertices.push(epaint::Vertex { pos: pos2(center.x - hx, center.y + hy), uv: pos2(u0, CELL_V1), color: col });
    mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn sprite_disc(mesh: &mut epaint::Mesh, center: Pos2, diameter: f32, col: Color32) {
    if col == Color32::TRANSPARENT || diameter <= 0.1 {
        return;
    }
    let h = diameter * 0.5 * DISC_QUAD_SCALE;
    push_quad(mesh, center, h, h, DISC_U0, DISC_U1, col);
}

fn sprite_glow(mesh: &mut epaint::Mesh, center: Pos2, rx: f32, ry: f32, col: Color32) {
    if col == Color32::TRANSPARENT || rx <= 0.5 || ry <= 0.5 {
        return;
    }
    push_quad(mesh, center, rx, ry, GLOW_U0, GLOW_U1, col);
}

#[allow(clippy::too_many_arguments)]
fn emit_wave_dots(
    halos: &mut epaint::Mesh,
    discs: &mut epaint::Mesh,
    center: Pos2,
    rect: Rect,
    pitch: f32,
    wave_r: f32,
    crest_w: f32,
    echo_r: f32,
    echo_w: f32,
    decay: f32,
    col: Color32,
) {
    let r_outer = wave_r + crest_w;
    if r_outer <= 0.5 || decay <= 0.004 {
        return;
    }
    let r_outer_sq = r_outer * r_outer;
    let r_inner = if echo_r > echo_w {
        (echo_r - echo_w).min((wave_r - crest_w).max(0.))
    } else {
        0.
    };
    let r_inner_sq = r_inner * r_inner;
    let inv_pitch = 1. / pitch;
    let inv_crest = 1. / crest_w.max(0.001);
    let inv_echo = 1. / echo_w.max(0.001);
    let pad = pitch * 1.2;

    let j_min = (((center.y - r_outer).max(rect.top() - pad) - center.y) * inv_pitch).floor() as i32;
    let j_max = (((center.y + r_outer).min(rect.bottom() + pad) - center.y) * inv_pitch).ceil() as i32;
    for j in j_min..=j_max {
        let py = center.y + j as f32 * pitch;
        let dy = py - center.y;
        let dy2 = dy * dy;
        if dy2 >= r_outer_sq {
            continue;
        }
        let x_span = (r_outer_sq - dy2).sqrt();
        let i_min = (((center.x - x_span).max(rect.left() - pad) - center.x) * inv_pitch).floor() as i32;
        let i_max = (((center.x + x_span).min(rect.right() + pad) - center.x) * inv_pitch).ceil() as i32;
        for i in i_min..=i_max {
            let px = center.x + i as f32 * pitch;
            let dx = px - center.x;
            let d2 = dx * dx + dy2;
            if d2 >= r_outer_sq || d2 <= r_inner_sq {
                continue;
            }
            let dist = d2.sqrt();
            let c1 = (1. - (dist - wave_r).abs() * inv_crest).max(0.);
            let c2 = if echo_r > 0. {
                (1. - (dist - echo_r).abs() * inv_echo).max(0.) * 0.48
            } else {
                0.
            };
            let v = (c1 * c1 + c2 * c2) * decay;
            if v <= 0.012 {
                continue;
            }
            let q = if dist > 0.5 {
                let push = (c1 - c2 * 0.45) * pitch * 0.52 * decay / dist;
                pos2(px + dx * push, py + dy * push)
            } else {
                pos2(px, py)
            };
            let vv = v.min(1.);
            let diam = pitch * (0.12 + 0.35 * vv);
            let glow_v = vv.powf(2.4);
            if glow_v > 0.015 {
                let hr = diam * (1.05 + 0.80 * vv);
                sprite_glow(halos, q, hr, hr, add_glow(col, 0.54 * glow_v));
            }
            sprite_disc(discs, q, diam, col.gamma_multiply(vv * 0.98));
        }
    }
}

enum Stage {
    Ready,
    Installing(Receiver<Result<PathBuf, String>>),
    Done(PathBuf),
    Failed(String),
}

struct SetupApp {
    fx: TextureHandle,
    mark: TextureHandle,
    carbon: TextureHandle,
    elapsed: f32,
    burst_at: f32,
    stage: Stage,
    auto_mode: bool,
    preview_frames: usize,
}

impl SetupApp {
    fn new(ctx: &Context) -> Self {
        let mut fonts = FontDefinitions::default();
        fonts.font_data.insert(
            "SST Medium".into(),
            FontData::from_static(include_bytes!("../../native/assets/fonts/SSTMedium.TTF")).into(),
        );
        fonts.font_data.insert(
            "SST".into(),
            FontData::from_static(include_bytes!("../../native/assets/fonts/SSTRg.TTF")).into(),
        );
        fonts
            .families
            .get_mut(&FontFamily::Proportional)
            .unwrap()
            .insert(0, "SST".into());
        let mut med = fonts.families[&FontFamily::Proportional].clone();
        med.insert(0, "SST Medium".into());
        fonts.families.insert(FontFamily::Name("SST Medium".into()), med);
        ctx.set_fonts(fonts);

        let im = image::load_from_memory(MARK_PNG).unwrap().into_rgba8();
        let mark = ctx.load_texture(
            "Walkman gold",
            ColorImage::from_rgba_unmultiplied([im.width() as usize, im.height() as usize], &im),
            TextureOptions::LINEAR,
        );
        let mut pixels = Vec::with_capacity(192 * 192);
        for y in 0..192u32 {
            for x in 0..192u32 {
                let u = x + y;
                let v = x + 192 - y;
                let alt = ((u / 8 + v / 8) % 2) == 0;
                let strand = if alt { u % 8 } else { v % 8 };
                let grain = (x * 6037 + y * 4211 + x * y * 71) % 5;
                let val = ([0, 2, 3, 6, 5, 3, 2, 0][strand as usize] + grain) as u8;
                pixels.push(if alt {
                    Color32::from_rgba_premultiplied(val / 2, val / 2, val / 2, 4)
                } else {
                    Color32::from_black_alpha(2 * val)
                });
            }
        }
        let carbon = ctx.load_texture(
            "Carbon",
            ColorImage { size: [192, 192], pixels },
            TextureOptions::LINEAR_REPEAT,
        );
        let preview = std::env::var_os("WM_SETUP_PREVIEW").is_some();
        let auto_mode = !preview && std::env::args().any(|a| a == "--auto");
        let mut app = Self {
            fx: build_fx_atlas(ctx),
            mark,
            carbon,
            elapsed: if preview { 0.68 } else { 0. },
            burst_at: -5.,
            stage: Stage::Ready,
            auto_mode,
            preview_frames: 0,
        };
        if auto_mode {
            app.begin_install();
        }
        app
    }

    fn begin_install(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.burst_at = self.elapsed;
        self.stage = Stage::Installing(rx);
        thread::spawn(move || {
            let res = run_install();
            let _ = tx.send(res);
        });
    }
}

#[cfg(target_os = "windows")]
fn run_install() -> Result<PathBuf, String> {
    let tmp = std::env::temp_dir().join("Walkman-Windows-x64.msi");
    std::fs::write(&tmp, PAYLOAD).map_err(|e| format!("Could not stage MSI: {e}"))?;
    let log = std::env::temp_dir().join("walkman-msi.log");
    let status = Command::new("msiexec.exe")
        .args([
            "/i",
            tmp.to_str().ok_or("Invalid temp path")?,
            "/qn",
            "/norestart",
            "/l*v",
            log.to_str().unwrap_or(""),
        ])
        .status()
        .map_err(|e| format!("Failed to start Windows Installer: {e}"))?;
    let _ = std::fs::remove_file(&tmp);
    if !status.success() {
        return Err(format!(
            "Installer returned code {} (see {})",
            status.code().unwrap_or(-1),
            log.display()
        ));
    }
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("LOCALAPPDATA unavailable")?;
    Ok(local.join("Programs").join("Walkman").join("Walkman.exe"))
}

#[cfg(target_os = "linux")]
fn run_install() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("HOME environment variable missing")?;
    let share_dir = home.join(".local/share/wm-music");
    let bin_dir = home.join(".local/bin");
    let icon_dir = home.join(".local/share/icons/hicolor/192x192/apps");
    let apps_dir = home.join(".local/share/applications");
    for d in [&share_dir, &bin_dir, &icon_dir, &apps_dir] {
        std::fs::create_dir_all(d).map_err(|e| format!("Failed creating {}: {e}", d.display()))?;
    }
    let tmp = std::env::temp_dir().join("wm-music-linux-x64.tar.gz");
    std::fs::write(&tmp, PAYLOAD).map_err(|e| format!("Failed staging archive: {e}"))?;
    let status = Command::new("tar")
        .args([
            "-xzf",
            tmp.to_str().ok_or("Invalid temp path")?,
            "--strip-components=1",
            "-C",
            share_dir.to_str().ok_or("Invalid share path")?,
        ])
        .status()
        .map_err(|e| format!("Failed running tar: {e}"))?;
    let _ = std::fs::remove_file(&tmp);
    if !status.success() {
        return Err("Archive extraction failed".into());
    }
    let exe = share_dir.join("wm-native");
    let _ = std::fs::write(icon_dir.join("walkman.png"), ICON_PNG);
    let link = bin_dir.join("walkman");
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        if let Ok(m) = std::fs::metadata(&exe) {
            let mut perms = m.permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(&exe, perms);
        }
        let _ = symlink(&exe, &link);
    }
    let desktop = format!(
        "[Desktop Entry]\nType=Application\nName=Walkman\nComment=Native high-resolution music player\nExec=\"{}\"\nIcon=walkman\nTerminal=false\nCategories=AudioVideo;Audio;Player;\n",
        exe.display()
    );
    let _ = std::fs::write(apps_dir.join("walkman.desktop"), desktop);
    let uninstall = format!(
        "#!/bin/sh\nrm -rf \"{}\" \"{}\" \"{}\" \"{}\"\n",
        share_dir.display(),
        link.display(),
        icon_dir.join("walkman.png").display(),
        apps_dir.join("walkman.desktop").display()
    );
    let un_path = share_dir.join("uninstall.sh");
    let _ = std::fs::write(&un_path, uninstall);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = std::fs::metadata(&un_path) {
            let mut perms = m.permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(&un_path, perms);
        }
    }
    Ok(exe)
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn run_install() -> Result<PathBuf, String> {
    Err("Unsupported platform".into())
}

impl eframe::App for SetupApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let preview = std::env::var_os("WM_SETUP_PREVIEW").is_some();
        if !preview {
            let dt = ctx.input(|i| i.stable_dt.clamp(0., 0.045));
            self.elapsed += dt;
        }

        if let Stage::Installing(rx) = &self.stage {
            if let Ok(res) = rx.try_recv() {
                self.burst_at = self.elapsed;
                match res {
                    Ok(exe) => {
                        if self.auto_mode {
                            let _ = Command::new(&exe).spawn();
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                        self.stage = Stage::Done(exe);
                    }
                    Err(e) => self.stage = Stage::Failed(e),
                }
            }
        }

        let rect = ctx.screen_rect();
        let p = ctx.layer_painter(LayerId::background());
        let center = pos2(rect.center().x, rect.center().y - rect.height() * 0.06);
        let span = rect.width().min(rect.height()).min(540.);
        let s = (span / 460.).clamp(0.84, 1.18);
        let far = rect.size().length() * 0.56;
        let la = ease((self.elapsed / 0.85).clamp(0., 1.));

        p.rect_filled(rect, 0., mix(Color32::BLACK, Color32::from_rgb(5, 6, 8), la));
        if la > 0.02 {
            p.image(
                self.carbon.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, (rect.size() / 96.).to_pos2()),
                rgba((28. * la) as u8),
            );
        }

        let pitch = (rect.width().min(rect.height()) / 42.).max(11.);
        let installing = matches!(self.stage, Stage::Installing(_));
        let done = matches!(self.stage, Stage::Done(_));
        let wave_col = if installing || done { GOLD } else { WHITE };
        let cycle = if installing { 1.18 } else { 1.80 };
        let duration = if installing { 1.12 } else { 1.62 };
        let local = (self.elapsed - 0.18).max(0.) % cycle;
        if self.elapsed > 0.18 && local < duration {
            let age = local / duration;
            let wave_r = far * (1. - (1. - age).powi(3));
            let echo_r = (wave_r - far * 0.17).max(0.);
            let decay = (1. - ease((age - 0.22) / 0.78)) * ease(age * 9.) * la;
            let crest_w = (pitch * 3.3).max(far * 0.095);
            let mut halos = epaint::Mesh::with_texture(self.fx.id());
            let mut discs = epaint::Mesh::with_texture(self.fx.id());
            emit_wave_dots(&mut halos, &mut discs, center, rect, pitch, wave_r, crest_w, echo_r, crest_w * 0.85, decay, wave_col);
            p.add(halos);
            p.add(discs);
        }
        // Extra burst pulse on Install click / completion.
        let burst_age = self.elapsed - self.burst_at;
        if (0.0..1.1).contains(&burst_age) {
            let age = burst_age / 1.1;
            let wave_r = far * 1.12 * (1. - (1. - age).powi(3));
            let decay = (1. - ease(age)) * 1.05;
            let mut halos = epaint::Mesh::with_texture(self.fx.id());
            let mut discs = epaint::Mesh::with_texture(self.fx.id());
            emit_wave_dots(&mut halos, &mut discs, center, rect, pitch, wave_r, pitch * 3.4, (wave_r - far * 0.15).max(0.), pitch * 2.8, decay, mix(GOLD, WHITE, 0.45));
            p.add(halos);
            p.add(discs);
        }

        // Solid PlayStation-clean gold Walkman emblem with subtle understated glow.
        let w = span * 0.44 * (0.95 + 0.05 * la);
        let [tw, th] = self.mark.size();
        let size = vec2(w, w * th as f32 / tw.max(1) as f32);
        let lrect = Rect::from_center_size(center, size);
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let mut back = epaint::Mesh::with_texture(self.fx.id());
        sprite_glow(&mut back, center, w * 0.74, w * 0.48, add_glow(GOLD, (0.095 + if done { 0.08 } else { 0. }) * la));
        p.add(back);
        let soft = add_glow(GOLD, 0.024 * la);
        let r = w * 0.0065;
        for off in [vec2(r, r), vec2(-r, r), vec2(r, -r), vec2(-r, -r)] {
            p.image(self.mark.id(), lrect.translate(off), uv, soft);
        }
        p.image(self.mark.id(), lrect, uv, rgba((la * 255.) as u8));

        // Bottom CTA pill (Install -> Installing... -> Launch WM Music) + subtle status caption.
        let cta_a = ease(((self.elapsed - 0.30) / 0.55).clamp(0., 1.));
        if cta_a > 0.002 {
            let bottom_pad = (58. * s).clamp(48., 72.);
            let btn_center = pos2(rect.center().x, rect.bottom() - bottom_pad + 10. * (1. - cta_a));
            let width = (span * 0.52).clamp(216., 264.).min(rect.width() - 36.);
            let height = (48. * s).clamp(44., 52.);
            let bounds = Rect::from_center_size(btn_center, vec2(width, height));

            let (click, enter, pos, down) = ctx.input(|i| {
                (
                    i.pointer.primary_clicked(),
                    i.key_pressed(Key::Enter) || i.key_pressed(Key::Space),
                    i.pointer.interact_pos(),
                    i.pointer.primary_down(),
                )
            });
            let near = !installing && pos.is_some_and(|v| bounds.contains(v));
            let hover = ease(ctx.animate_bool_with_time(Id::new("inst-hot"), near, 0.22));
            let press = ctx.animate_bool_with_time(Id::new("inst-down"), near && down, 0.10);
            if near {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }

            let caption = match &self.stage {
                Stage::Ready => {
                    if cfg!(target_os = "windows") {
                        concat!("Walkman ", env!("CARGO_PKG_VERSION"), "  ·  Windows x64")
                    } else {
                        concat!("Walkman ", env!("CARGO_PKG_VERSION"), "  ·  Linux x64")
                    }
                }
                Stage::Installing(_) => {
                    if self.auto_mode {
                        "Updating Walkman…"
                    } else {
                        "Installing Walkman…"
                    }
                }
                Stage::Done(_) => "Installation complete",
                Stage::Failed(e) => e.as_str(),
            };
            p.text(
                pos2(rect.center().x, btn_center.y - height * 0.92),
                Align2::CENTER_CENTER,
                caption,
                FontId::new(12.2 * s, FontFamily::Proportional),
                if matches!(self.stage, Stage::Failed(_)) {
                    Color32::from_rgb(255, 138, 128).gamma_multiply(cta_a)
                } else {
                    Color32::from_gray(172).gamma_multiply(cta_a)
                },
            );

            let mut halo = epaint::Mesh::with_texture(self.fx.id());
            sprite_glow(
                &mut halo,
                btn_center,
                width * 0.76,
                height * 1.68,
                add_glow(
                    mix(GOLD, WHITE, 0.22 * hover),
                    (0.15 + 0.22 * hover + 0.16 * press) * cta_a,
                ),
            );
            p.add(halo);

            let pill_rect = bounds.expand((1.5 * hover - 2.0 * press) * s);
            let radius = (pill_rect.height() * 0.5 - 0.5).max(1.);
            let fill = if installing {
                mix(Color32::from_rgb(48, 40, 24), GOLD, 0.25 + 0.15 * (self.elapsed * 4.5).sin()).gamma_multiply(cta_a)
            } else {
                mix(GOLD, WHITE, 0.20 * hover + 0.26 * press).gamma_multiply(cta_a)
            };
            p.rect_filled(pill_rect, radius, fill);
            p.rect_stroke(
                pill_rect,
                radius,
                Stroke::new(0.95 * s, add_glow(mix(GOLD, WHITE, 0.4), (0.14 + 0.22 * hover) * cta_a)),
                StrokeKind::Inside,
            );
            let label = match &self.stage {
                Stage::Ready => "Install",
                Stage::Installing(_) => {
                    if self.auto_mode {
                        "Updating…"
                    } else {
                        "Installing…"
                    }
                }
                Stage::Done(_) => "Launch Walkman",
                Stage::Failed(_) => "Retry Install",
            };
            p.text(
                btn_center,
                Align2::CENTER_CENTER,
                label,
                FontId::new(15.5 * s, FontFamily::Name("SST Medium".into())),
                if installing {
                    GOLD.gamma_multiply(cta_a)
                } else {
                    Color32::from_rgba_unmultiplied(20, 16, 10, (cta_a * 255.) as u8)
                },
            );

            if !preview && cta_a > 0.45 && ((click && near) || enter) {
                match &self.stage {
                    Stage::Ready | Stage::Failed(_) => self.begin_install(),
                    Stage::Done(exe) => {
                        let _ = Command::new(exe).spawn();
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                    Stage::Installing(_) => {}
                }
            }
        }

        if preview {
            self.preview_frames += 1;
            if self.preview_frames == 4 {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            }
            let captured = ctx.input(|i| {
                for ev in &i.events {
                    if let Event::Screenshot { image, .. } = ev {
                        let pixels: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
                        let _ = std::fs::create_dir_all("test-results");
                        let _ = image::save_buffer(
                            "test-results/native-setup.png",
                            &pixels,
                            image.width() as u32,
                            image.height() as u32,
                            image::ColorType::Rgba8,
                        );
                        return true;
                    }
                }
                false
            });
            if captured || self.preview_frames > 20 {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        ctx.request_repaint();
    }
}

fn main() {
    let icon = eframe::icon_data::from_png_bytes(ICON_PNG).unwrap();
    let opts = eframe::NativeOptions {
        vsync: true,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        viewport: egui::ViewportBuilder::default()
            .with_title("Walkman Setup")
            .with_inner_size([460., 540.])
            .with_resizable(false)
            .with_icon(icon),
        ..Default::default()
    };
    let _ = eframe::run_native(
        "Walkman Setup",
        opts,
        Box::new(|cc| Ok(Box::new(SetupApp::new(&cc.egui_ctx)))),
    );
}
