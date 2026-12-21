/// Annular-culled glowing-dot wavefront generator using the pre-baked FX atlas.
/// Visits only the active ring band between `inner_r` and `outer_r` (skipping the hollow interior
/// and exterior in O(1)), emitting 4-vertex AA disc + Gaussian halo quads into batched meshes.
#[allow(clippy::too_many_arguments)]
fn emit_wave_dots(
    halos: &mut epaint::Mesh,
    discs: &mut epaint::Mesh,
    fg_echo: Option<(&mut epaint::Mesh, f32)>,
    center: Pos2,
    origin_grid: Pos2,
    rect: Rect,
    pitch: f32,
    wave_r: f32,
    crest_w: f32,
    echo_r: f32,
    echo_w: f32,
    echo_weight: f32,
    decay: f32,
    disp_scale: f32,
    col_fn: impl Fn(f32, f32) -> Color32,
    dot_alpha: f32,
    glow_alpha: f32,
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
    let pad = pitch * 1.2;
    let inv_pitch = 1. / pitch;
    let inv_crest = 1. / crest_w.max(0.001);
    let inv_echo = 1. / echo_w.max(0.001);

    let y_lo = (center.y - r_outer).max(rect.top() - pad);
    let y_hi = (center.y + r_outer).min(rect.bottom() + pad);
    let j_min = ((y_lo - origin_grid.y) * inv_pitch).floor() as i32;
    let j_max = ((y_hi - origin_grid.y) * inv_pitch).ceil() as i32;
    let x_rect_lo = rect.left() - pad;
    let x_rect_hi = rect.right() + pad;

    let mut fg_pair = fg_echo;
    for j in j_min..=j_max {
        let py = origin_grid.y + j as f32 * pitch;
        let dy = py - center.y;
        let dy2 = dy * dy;
        if dy2 >= r_outer_sq {
            continue;
        }
        let x_span = (r_outer_sq - dy2).sqrt();
        let i_min = (((center.x - x_span).max(x_rect_lo) - origin_grid.x) * inv_pitch).floor() as i32;
        let i_max = (((center.x + x_span).min(x_rect_hi) - origin_grid.x) * inv_pitch).ceil() as i32;
        if i_min > i_max {
            continue;
        }
        // Skip the empty circular interior in O(1) when the trailing ring has expanded away from center.
        let ranges: [(i32, i32); 2] = if dy2 < r_inner_sq {
            let hole = (r_inner_sq - dy2).sqrt();
            let h_lo = (((center.x - hole) - origin_grid.x) * inv_pitch).ceil() as i32;
            let h_hi = (((center.x + hole) - origin_grid.x) * inv_pitch).floor() as i32;
            [(i_min, (h_lo - 1).min(i_max)), ((h_hi + 1).max(i_min), i_max)]
        } else {
            [(i_min, i_max), (1, 0)]
        };

        for (r0, r1) in ranges {
            if r0 > r1 {
                continue;
            }
            for i in r0..=r1 {
                let px = origin_grid.x + i as f32 * pitch;
                let dx = px - center.x;
                let d2 = dx * dx + dy2;
                if d2 >= r_outer_sq || d2 <= r_inner_sq {
                    continue;
                }
                let dist = d2.sqrt();
                let c1 = (1. - (dist - wave_r).abs() * inv_crest).max(0.);
                let c2 = if echo_r > 0. {
                    (1. - (dist - echo_r).abs() * inv_echo).max(0.) * echo_weight
                } else {
                    0.
                };
                let v = (c1 * c1 + c2 * c2) * decay;
                if v <= 0.012 {
                    continue;
                }
                let (qx, qy) = if dist > 0.5 {
                    let push = (c1 - c2 * 0.45) * pitch * disp_scale * decay / dist;
                    (px + dx * push, py + dy * push)
                } else {
                    (px, py)
                };
                let q = pos2(qx, qy);
                let vv = v.min(1.);
                let diam = pitch * (0.12 + 0.35 * vv);
                let col = col_fn(c1, vv);
                let glow_v = vv.powf(2.4);
                let halo_r = diam * (1.05 + 0.80 * vv);
                if glow_v > 0.015 {
                    let hc = add_glow(col, glow_alpha * glow_v);
                    sprite_glow(halos, q, halo_r, halo_r, hc);
                    if let Some((fg, echo_a)) = fg_pair.as_mut() {
                        sprite_glow(
                            fg,
                            q,
                            halo_r,
                            halo_r,
                            add_glow(col, glow_alpha * glow_v * *echo_a),
                        );
                    }
                }
                let dc = col.gamma_multiply(vv * dot_alpha);
                sprite_disc(discs, q, diam, dc);
                if let Some((fg, echo_a)) = fg_pair.as_mut() {
                    sprite_disc(fg, q, diam, dc.gamma_multiply(*echo_a));
                }
            }
        }
    }
}

impl App {
    /// Returns `(wave_norm, progress)` when the Climax Reveal Sound Pulse is actively sweeping
    /// open the live app, so every UI element enters in one continuous motion with the loading pulse.
    fn intro_wave(&self) -> Option<(f32, f32)> {
        let intro = self.shell.intro?;
        let rt = intro.reveal_elapsed?;
        let p = (rt / 1.28).clamp(0., 1.);
        let wave = (1. - (1. - p).powi(3)) * 1.28;
        Some((wave, p))
    }

    /// Real-loading cinematic startup sequence (zero fake loading):
    /// 1) Pure OLED black (`#000000`) for >= 1.20s while real cover decoding, GPU warmup, and
    ///    background scanning settle (holds longer naturally if real loading is still in progress).
    /// 2) Solid PlayStation-clean Walkman logo slowly eases in over 2.25s.
    /// 3) Emits Pulse 1 (glowing-dot White Sound Pulse, 1.48s), then Pulse 2 sweeps open the
    ///    live app underneath in one continuous transition (`arrive`).
    fn launch_intro(&mut self, ctx: &Context, rect: Rect) -> bool {
        const BLACK_HOLD: f32 = 1.20;
        const LOGO_EASE: f32 = 2.25;
        const PULSE_1_DUR: f32 = 1.48;

        if self.page == Welcome {
            return false;
        }
        let Some(mut intro) = self.shell.intro else {
            return false;
        };
        if intro.reveal_elapsed.is_some() {
            return false;
        }
        let preview = std::env::var_os("WM_PREVIEW").is_some();
        if !preview {
            let raw_dt = ctx.input(|i| i.stable_dt);
            if !intro.ready {
                // Real parallel warmup during the pure-black opening beat: pre-decode active track
                // cover + first 4 Recently Added covers off-thread so the reveal has zero pop-in.
                if let Some(song) = self.lib.songs.get(self.id) {
                    let cover = song.cover.clone();
                    let _ = self.lib.cover(ctx, &cover);
                }
                let recent_covers: Vec<PathBuf> = (0..self.lib.songs.len())
                    .rev()
                    .filter(|&id| id != self.id)
                    .take(4)
                    .map(|id| self.lib.songs[id].cover.clone())
                    .collect();
                for cover in &recent_covers {
                    let _ = self.lib.cover(ctx, cover);
                }
                intro.black_wait += raw_dt.clamp(0., 0.05);
                if raw_dt > 0. && raw_dt < 0.036 {
                    intro.settled = intro.settled.saturating_add(1);
                } else {
                    intro.settled = 0;
                }
                let active_ready = self
                    .lib
                    .songs
                    .get(self.id)
                    .is_none_or(|s| self.lib.is_cached(&s.cover));
                let recents_ready = recent_covers.iter().all(|c| self.lib.is_cached(c));
                let real_ready = (intro.settled >= 3 && active_ready && recents_ready)
                    || (intro.settled >= 3 && active_ready && intro.black_wait >= 2.2)
                    || intro.black_wait >= 4.0;
                if real_ready && intro.black_wait >= BLACK_HOLD {
                    intro.ready = true;
                }
                self.shell.intro = Some(intro);
                self.draw_intro_stage(ctx, rect, 0., 0., false, 1.);
                ctx.request_repaint();
                return true;
            }
            intro.elapsed += raw_dt.clamp(0., 0.045);
        }
        let t = intro.elapsed;
        let skip = !preview
            && t > 1.0
            && ctx.input(|i| {
                i.pointer.primary_clicked()
                    || i.key_pressed(Key::Escape)
                    || i.key_pressed(Key::Space)
                    || i.key_pressed(Key::Enter)
            });
        // After logo ease-in (2.25s) + Pulse 1 (1.48s), Pulse 2 hands directly into the unified reveal!
        if t >= LOGO_EASE + PULSE_1_DUR || skip {
            intro.reveal_elapsed = Some(0.);
            self.shell.intro = Some(intro);
            self.navigated = self.time;
            ctx.request_repaint();
            return false;
        }
        let logo_a = ease(t / LOGO_EASE);
        let pulse_t = (t - LOGO_EASE).max(0.);
        let pulsing = t >= LOGO_EASE;
        self.shell.intro = Some(intro);
        self.draw_intro_stage(ctx, rect, logo_a, pulse_t, pulsing, 1.);
        ctx.request_repaint();
        true
    }

    fn welcome(&mut self, ctx: &Context, rect: Rect, safe: Rect) {
        const BLACK_HOLD: f32 = 1.20;
        const LOGO_EASE: f32 = 2.25;

        let mut intro = self.shell.intro.unwrap_or(Intro {
            black_wait: 0.,
            elapsed: 0.,
            reveal_elapsed: None,
            ready: false,
            settled: 0,
        });
        let preview = std::env::var_os("WM_PREVIEW").is_some();
        if self.motion_preview {
            intro.ready = true;
            intro.black_wait = BLACK_HOLD;
            intro.elapsed = LOGO_EASE + self.time as f32;
        } else if preview {
            intro.ready = true;
            intro.black_wait = BLACK_HOLD;
            intro.elapsed = LOGO_EASE + 0.72;
        } else {
            let raw_dt = ctx.input(|i| i.stable_dt);
            if !intro.ready {
                intro.black_wait += raw_dt.clamp(0., 0.05);
                if raw_dt > 0. && raw_dt < 0.036 {
                    intro.settled = intro.settled.saturating_add(1);
                } else {
                    intro.settled = 0;
                }
                if (intro.settled >= 3 && intro.black_wait >= BLACK_HOLD) || intro.black_wait >= 3.0
                {
                    intro.ready = true;
                }
            } else {
                intro.elapsed += raw_dt.clamp(0., 0.045);
            }
        }
        let mut t = intro.elapsed;
        let (click, enter, pos, down) = ctx.input(|i| {
            (
                i.pointer.primary_clicked(),
                i.key_pressed(Key::Enter) || i.key_pressed(Key::Space),
                i.pointer.interact_pos(),
                i.pointer.primary_down(),
            )
        });
        if intro.ready && t > 0.60 && t < LOGO_EASE && (click || enter) {
            intro.elapsed = LOGO_EASE;
            t = LOGO_EASE;
        }
        self.shell.intro = Some(intro);

        let logo_a = if intro.ready { ease(t / LOGO_EASE) } else { 0. };
        let pulse_t = (t - LOGO_EASE).max(0.);
        let pulsing = intro.ready && t >= LOGO_EASE;
        self.draw_intro_stage(ctx, rect, logo_a, pulse_t, pulsing, 1.);

        let a = if pulsing {
            ease((pulse_t - 0.12) / 0.56)
        } else {
            0.
        };
        if a > 0.002 {
            let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("launch")));
            let span = safe.width().min(safe.height()).min(680.);
            let s = (span / 460.).clamp(0.84, 1.24);

            // Luminous gold CTA pill anchored cleanly above the bottom safe area (Android nav bar).
            let bottom_pad = (58. * s).clamp(50., 76.);
            let center = pos2(safe.center().x, safe.bottom() - bottom_pad + 10. * (1. - a));
            let width = (span * 0.54).clamp(224., 278.).min(safe.width() - 32.);
            let height = (48. * s).clamp(44., 52.);
            let bounds = Rect::from_center_size(center, vec2(width, height));
            let near = pos.is_some_and(|v| bounds.contains(v));
            let hover = ease(ctx.animate_bool_with_time(
                Id::new("picker-hot"),
                can_hover(ctx) && near,
                0.22,
            ));
            let press = ctx.animate_bool_with_time(Id::new("picker-down"), near && down, 0.10);
            if near && can_hover(ctx) {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
            }

            // Fast 2-triangle Gaussian glow behind CTA pill.
            let mut halo_mesh = epaint::Mesh::with_texture(self.shell.fx.id());
            sprite_glow(
                &mut halo_mesh,
                center,
                width * 0.78,
                height * 1.75,
                add_glow(
                    mix(GOLD, WHITE, 0.24 * hover),
                    (0.17 + 0.24 * hover + 0.18 * press) * a,
                ),
            );
            p.add(halo_mesh);

            let pill_rect = bounds.expand((1.5 * hover - 2.0 * press) * s);
            let radius = (pill_rect.height() * 0.5 - 0.5).max(1.);
            let fill = mix(GOLD, WHITE, 0.20 * hover + 0.26 * press).gamma_multiply(a);
            p.rect_filled(pill_rect, radius, fill);
            p.rect_stroke(
                pill_rect,
                radius,
                Stroke::new(0.9 * s, add_glow(WHITE, (0.07 + 0.18 * hover) * a)),
                StrokeKind::Inside,
            );
            p.text(
                center,
                Align2::CENTER_CENTER,
                if cfg!(target_os = "ios") {
                    "Scan music folder"
                } else {
                    "Choose music folder"
                },
                FontId::new(15.5 * s, FontFamily::Name("SST Medium".into())),
                Color32::from_rgba_unmultiplied(20, 16, 10, (a * 255.) as u8),
            );
            if a > 0.45 && ((click && near) || enter) {
                if click && near {
                    ctx.data_mut(|d| d.insert_temp(Id::new("tap-wave-pos"), pos.unwrap_or(center)));
                }
                self.choose_folder();
            }
        }
        #[cfg(target_os = "android")]
        if intro.ready && !self.shell.onboarding_perms_asked {
            self.shell.onboarding_perms_asked = true;
            crate::android_bt::request_onboarding_permissions();
        }
        ctx.request_repaint();
    }

    /// Renders the pure-black opening -> slow Walkman logo ease-in -> glowing-dot White Sound Pulse.
    fn draw_intro_stage(
        &self,
        ctx: &Context,
        rect: Rect,
        logo_alpha: f32,
        pulse_t: f32,
        pulsing: bool,
        stage_alpha: f32,
    ) {
        let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("launch")));
        let center = rect.center();
        let span = rect.width().min(rect.height()).min(680.);
        let far = rect.size().length() * 0.54;
        let la = logo_alpha.clamp(0., 1.);
        let w = span * 0.43 * (0.945 + 0.055 * la);

        // Pure OLED black during initial hold, warming imperceptibly to obsidian #050608 as logo eases in.
        let bg = mix(Color32::BLACK, Color32::from_rgb(5, 6, 8), la);
        p.rect_filled(rect, 0., bg.gamma_multiply(stage_alpha));
        let weave_a = ease((la - 0.25) / 0.75) * stage_alpha;
        if weave_a > 0.01 {
            p.image(
                self.shell.carbon.id(),
                rect,
                Rect::from_min_max(Pos2::ZERO, (rect.size() / 96.).to_pos2()),
                rgba((28. * weave_a) as u8),
            );
        }

        let pitch = (rect.width().min(rect.height()) / 45.).max(11.);

        if pulsing {
            let cycle = 1.72;
            let duration = 1.54;
            let local = pulse_t % cycle;
            if local < duration {
                let age = local / duration;
                let wave_r = far * (1. - (1. - age).powi(3));
                let echo_r = (wave_r - far * 0.17).max(0.);
                let decay = (1. - ease((age - 0.22) / 0.78)) * stage_alpha * ease(age * 9.);
                let crest_w = (pitch * 3.4).max(far * 0.095);
                let echo_w = crest_w * 0.85;
                let fx = self.shell.fx.id();
                let mut halos = epaint::Mesh::with_texture(fx);
                let mut discs = epaint::Mesh::with_texture(fx);
                halos.vertices.reserve(2048);
                halos.indices.reserve(3072);
                discs.vertices.reserve(4096);
                discs.indices.reserve(6144);
                emit_wave_dots(
                    &mut halos,
                    &mut discs,
                    None,
                    center,
                    center,
                    rect,
                    pitch,
                    wave_r,
                    crest_w,
                    echo_r,
                    echo_w,
                    0.48,
                    decay,
                    0.52,
                    |_, _| WHITE,
                    0.98,
                    0.52,
                );
                p.add(halos);
                p.add(discs);
            }
        }

        self.logo(&p, center, w, la * stage_alpha);
    }

    /// Solid Walkman emblem with PlayStation-clean ease-in / ease-out and a gentle, understated optical glow.
    fn logo(&self, p: &Painter, center: Pos2, w: f32, fade: f32) {
        if fade <= 0.002 {
            return;
        }
        let a = fade.clamp(0., 1.);
        let [tw, th] = self.shell.header.size();
        let size = vec2(w, w * th as f32 / tw.max(1) as f32);
        let rect = Rect::from_center_size(center, size);
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let tex = self.shell.header.id();

        let mut back = epaint::Mesh::with_texture(self.shell.fx.id());
        sprite_glow(
            &mut back,
            center,
            w * 0.74,
            w * 0.48,
            add_glow(GOLD, 0.092 * a),
        );
        p.add(back);
        let soft = add_glow(GOLD, 0.024 * a);
        if soft != Color32::TRANSPARENT {
            let r = w * 0.0065;
            for off in [vec2(r, r), vec2(-r, r), vec2(r, -r), vec2(-r, -r)] {
                p.image(tex, rect.translate(off), uv, soft);
            }
        }
        p.image(tex, rect, uv, rgba((a * 255.) as u8));
    }

    /// Unified Climax Reveal White Sound Pulse overlay — runs OVER the live rendering app
    /// so the loading wave and app entry are literally one continuous acoustic event.
    fn arrive(&mut self, ctx: &Context, rect: Rect) {
        let Some(mut intro) = self.shell.intro else {
            return;
        };
        let Some(mut rt) = intro.reveal_elapsed else {
            return;
        };
        let dt = if self.motion_preview {
            1. / 30.
        } else {
            ctx.input(|i| i.stable_dt).clamp(0., 0.045)
        };
        let p = (rt / 1.28).clamp(0., 1.);
        if p >= 1. {
            self.shell.intro = None;
            return;
        }
        rt += dt;
        intro.reveal_elapsed = Some(rt);
        self.shell.intro = Some(intro);

        let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("launch")));
        let span = rect.width().min(rect.height()).min(680.);
        let center = rect.center();
        let far = rect.size().length() * 0.54;
        let wave_norm = (1. - (1. - p).powi(3)) * 1.28;
        let wave_r = wave_norm * far;

        // 1) 24x24 smooth radial obsidian veil opening cleanly right behind the expanding crest (4x faster).
        let n = 24u32;
        let mut mask = epaint::Mesh::default();
        mask.vertices.reserve(((n + 1) * (n + 1)) as usize);
        mask.indices.reserve((n * n * 6) as usize);
        let mask_fade = 1. - ease((p - 0.68) / 0.32);
        let inv_n = 1. / n as f32;
        let inv_far = 1. / far;
        for y in 0..=n {
            for x in 0..=n {
                let pt = rect.lerp_inside(vec2(x as f32 * inv_n, y as f32 * inv_n));
                let d = pt.distance(center) * inv_far;
                let a = ease((d - wave_norm + 0.22) / 0.24) * mask_fade;
                mask.colored_vertex(pt, Color32::from_rgb(5, 6, 8).gamma_multiply(a));
                if x < n && y < n {
                    let i = y * (n + 1) + x;
                    mask.add_triangle(i, i + 1, i + n + 1);
                    mask.add_triangle(i + 1, i + n + 2, i + n + 1);
                }
            }
        }
        painter.add(mask);

        // 2) Full-viewport annular-culled glowing White -> Walkman Gold dot lattice (FX atlas batched).
        let pitch = (rect.width().min(rect.height()) / 45.).max(11.);
        let wave_fade = 1. - ease((p - 0.52) / 0.48);
        let temp = ease((p - 0.28) / 0.52);
        let crest_col = mix(WHITE, GOLD, temp);
        let echo_r = (wave_r - far * 0.16).max(0.);
        let crest_w = (pitch * 3.5).max(far * 0.105);
        let echo_w = crest_w * 0.85;
        let fx = self.shell.fx.id();
        let mut halos = epaint::Mesh::with_texture(fx);
        let mut lights = epaint::Mesh::with_texture(fx);
        halos.vertices.reserve(2048);
        halos.indices.reserve(3072);
        lights.vertices.reserve(4096);
        lights.indices.reserve(6144);
        emit_wave_dots(
            &mut halos,
            &mut lights,
            None,
            center,
            center,
            rect,
            pitch,
            wave_r,
            crest_w,
            echo_r,
            echo_w,
            0.45,
            wave_fade,
            0.55,
            |_, _| crest_col,
            0.96,
            0.54,
        );
        painter.add(halos);
        painter.add(lights);

        // 3) Pure solid Walkman emblem eases out cleanly as the unified Sound Pulse opens the app.
        if p < 0.36 {
            let dp = p / 0.36;
            let w = span * 0.43;
            self.logo(&painter, center, w, 1. - ease(dp));
        }
        ctx.request_repaint();
    }

    /// PC-only subtle HUD capsule shown while holding `Esc` to exit with no modal prompt.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn render_esc_hold_hud(&self, ctx: &Context, rect: Rect) {
        let secs = self.shell.esc_hold_secs;
        if secs < 0.14 || self.shell.quit_outro.is_some() {
            return;
        }
        let prog = ((secs - 0.14) / (0.72 - 0.14)).clamp(0., 1.);
        let fade = ease(((secs - 0.14) / 0.12).clamp(0., 1.));
        let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("esc-hold-hud")));
        let w = 186.;
        let h = 34.;
        let center = pos2(rect.center().x, rect.top() + 34. + (1. - fade) * 6.);
        let pill = Rect::from_center_size(center, vec2(w, h));
        p.rect_filled(
            pill.expand(2.5),
            19.,
            Color32::from_black_alpha((125. * fade) as u8),
        );
        p.rect_filled(
            pill,
            17.,
            Color32::from_rgba_unmultiplied(15, 16, 21, (242. * fade) as u8),
        );
        // Subtle gold progress sweep along bottom inside edge
        let bar_x0 = pill.left() + 14.;
        let bar_w = (w - 28.) * prog;
        let bar_y = pill.bottom() - 4.5;
        p.rect_filled(
            Rect::from_min_size(pos2(bar_x0, bar_y), vec2(w - 28., 2.0)),
            1.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, (28. * fade) as u8),
        );
        if bar_w > 1.0 {
            p.rect_filled(
                Rect::from_min_size(pos2(bar_x0, bar_y), vec2(bar_w, 2.0)),
                1.0,
                GOLD.gamma_multiply(fade),
            );
        }
        p.rect_stroke(
            pill,
            17.,
            Stroke::new(0.95_f32, GOLD.gamma_multiply((0.35 + 0.55 * prog) * fade)),
            StrokeKind::Inside,
        );
        p.text(
            center - vec2(0., 1.5),
            Align2::CENTER_CENTER,
            "Hold Esc to exit…",
            FontId::new(12.2, FontFamily::Name("SST Medium".into())),
            mix(WHITE, GOLD, prog * 0.65).gamma_multiply(fade),
        );
        ctx.request_repaint();
    }

    /// PC-only Reverse-Opening Walkman Sound Pulse Exit Animation (1.02s total, emblem-free):
    /// 1) 0.00–0.64s: Smooth 24×24 radial obsidian curtain sweeps inward from screen edges while
    ///    the glowing Gold -> White Sound Pulse dot lattice converges cleanly to center.
    /// 2) 0.60–0.90s: Soft final White Sound Pulse dissipates over pure OLED black.
    /// 3) 0.90–1.02s: Pure OLED black beat, stops playback cleanly, saves final state & closes window.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn render_quit_outro(&mut self, ctx: &Context, rect: Rect) {
        const TOTAL_DUR: f32 = 1.02;
        let Some(mut elapsed) = self.shell.quit_outro else {
            return;
        };
        let preview = std::env::var_os("WM_PREVIEW").is_some();
        if !preview {
            let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.045);
            elapsed += dt;
            let skip = elapsed > 0.22
                && ctx.input(|i| {
                    i.pointer.primary_clicked()
                        || i.key_pressed(Key::Enter)
                        || i.key_pressed(Key::Space)
                });
            if elapsed >= TOTAL_DUR || skip {
                self.stop_player();
                self.shell.tail = None;
                self.save();
                self.shell.quit_outro = None;
                self.shell.quit_ready = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            self.shell.quit_outro = Some(elapsed);
        }

        let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("quit-outro")));
        let center = rect.center();
        let far = rect.size().length() * 0.54;
        let pitch = (rect.width().min(rect.height()) / 45.).max(11.);

        // Phase 1 (0.00..0.64s): Inward radial curtain + converging Gold -> White dot lattice
        let p1 = (elapsed / 0.64).clamp(0.0, 1.0);
        let inward_norm = (1.0 - ease(p1)) * 1.28;
        let black_mix = ease(((elapsed - 0.54) / 0.36).clamp(0.0, 1.0));
        let curtain_col = mix(Color32::from_rgb(5, 6, 8), Color32::BLACK, black_mix);

        if p1 < 0.999 {
            let n = 24u32;
            let mut mask = epaint::Mesh::default();
            mask.vertices.reserve(((n + 1) * (n + 1)) as usize);
            mask.indices.reserve((n * n * 6) as usize);
            let inv_n = 1. / n as f32;
            let inv_far = 1. / far;
            let base_veil = ease(p1 * 1.65) * 0.34;
            for y in 0..=n {
                for x in 0..=n {
                    let pt = rect.lerp_inside(vec2(x as f32 * inv_n, y as f32 * inv_n));
                    let d = pt.distance(center) * inv_far;
                    let radial_a = ease((d - inward_norm + 0.24) / 0.26);
                    let a = radial_a.max(base_veil).clamp(0.0, 1.0);
                    mask.colored_vertex(pt, curtain_col.gamma_multiply(a));
                    if x < n && y < n {
                        let i = y * (n + 1) + x;
                        mask.add_triangle(i, i + 1, i + n + 1);
                        mask.add_triangle(i + 1, i + n + 2, i + n + 1);
                    }
                }
            }
            painter.add(mask);
        } else {
            painter.rect_filled(rect, 0.0, curtain_col);
        }

        // Converging dot wave (Phase 1) + soft final closing White echo (Phase 2)
        let fx = self.shell.fx.id();
        let mut halos = epaint::Mesh::with_texture(fx);
        let mut lights = epaint::Mesh::with_texture(fx);
        halos.vertices.reserve(2048);
        halos.indices.reserve(3072);
        lights.vertices.reserve(4096);
        lights.indices.reserve(6144);

        if p1 < 0.98 {
            let wave_r = inward_norm * far;
            let echo_r = (wave_r + far * 0.16).min(far * 1.35);
            let decay = ease((p1 * 5.0).min(1.0)) * (1.0 - ease(((p1 - 0.68) / 0.32).clamp(0.0, 1.0)));
            let crest_col = mix(GOLD, WHITE, ease(p1));
            let crest_w = (pitch * 3.5).max(far * 0.105);
            emit_wave_dots(
                &mut halos,
                &mut lights,
                None,
                center,
                center,
                rect,
                pitch,
                wave_r,
                crest_w,
                echo_r,
                crest_w * 0.85,
                0.45,
                decay,
                0.55,
                |_, _| crest_col,
                0.96,
                0.54,
            );
        } else if elapsed < 0.92 {
            let p2 = ((elapsed - 0.60) / 0.32).clamp(0.0, 1.0);
            let wave_r = far * 0.34 * (1.0 - (1.0 - p2).powi(3));
            let decay = (1.0 - ease((p2 - 0.12) / 0.88)) * ease(p2 * 7.0) * 0.58;
            let crest_w = (pitch * 2.8).max(far * 0.08);
            emit_wave_dots(
                &mut halos,
                &mut lights,
                None,
                center,
                center,
                rect,
                pitch,
                wave_r,
                crest_w,
                0.0,
                crest_w,
                0.0,
                decay,
                0.40,
                |_, _| WHITE,
                0.92,
                0.48,
            );
        }
        if !halos.vertices.is_empty() {
            painter.add(halos);
        }
        if !lights.vertices.is_empty() {
            painter.add(lights);
        }

        ctx.request_repaint();
    }

    /// Materializes every UI element in exact concentric synchrony with the Climax Reveal White Sound Pulse.
    fn entrance(&self, c: &Canvas, x: f32, y: f32) -> Canvas {
        let Some((wave, p)) = self.intro_wave() else {
            return c.clone();
        };
        let center = c.viewport.center();
        let far = (c.viewport.size().length() * 0.54).max(1.);
        let pos = c.at(x, y);
        let delta = pos - center;
        let dist = delta.length() / far;
        let local = ease(((wave - dist + 0.14) / 0.30).clamp(0., 1.));
        let dir = if delta.length() > 1. {
            delta.normalized()
        } else {
            vec2(0., 1.)
        };
        let settle = (1. - local) * 11.;
        let mut part = c.shift(-dir.x * settle / c.s, -dir.y * settle / c.s);
        part.fade(local);
        part.glint = ((local * std::f32::consts::PI).sin() * (1. - p * 0.42)).clamp(0., 1.);
        part.clicked = false;
        part
    }
}

#[derive(Clone, Copy)]
struct AlbumFocus {
    feel: Feel,
    nx: f32,
    ny: f32,
    all_around: f32,
    dir_focus: f32,
    colors: [Color32; 2],
}

impl AlbumFocus {
    fn rim(&self, c: &Canvas, x: f32, y: f32, sz: f32, r: f32) {
        let energy = self.feel.hover.max(self.feel.press * 0.9).max(self.feel.impact * 1.2);
        if energy > 0.008 {
            c.album_edge_rim(
                x,
                y,
                sz,
                r,
                self.colors,
                self.nx,
                self.ny,
                self.all_around,
                self.dir_focus,
                energy,
            );
        }
    }
}

impl App {
    /// Intense cursor-focused album edge glow: when hovering near an edge or corner, concentrates
    /// bright album-colored light tightly along that border; when hovering near the center, lights
    /// all 4 edges evenly. Call `c.album_edge_rim(...)` right after `c.art(...)` for the crisp rim.
    fn album_pulse(
        &self,
        c: &Canvas,
        x: f32,
        y: f32,
        size: f32,
        colors: [Color32; 2],
        id: Id,
    ) -> AlbumFocus {
        let half = (size * 0.5).max(1.);
        let feel = c.feel(
            id,
            x - half,
            y - half,
            size,
            size,
            mix(colors[0], colors[1], 0.35),
        );
        let ctx = c.p.ctx();
        let ptr_screen = c.at(c.pointer.x, c.pointer.y);
        let inside = c.inside(x - half, y - half, size, size)
            && c.p.clip_rect().contains(ptr_screen)
            && can_hover(ctx);
        let dt = ctx.input(|i| i.stable_dt.clamp(0.001, 0.05));
        let focus_id = id.with("edge-focus");
        let prev = ctx.data(|d| d.get_temp::<Vec2>(focus_id)).unwrap_or(Vec2::ZERO);
        let (target, rate) = if inside {
            (
                vec2(
                    ((c.pointer.x - x) / half).clamp(-1., 1.),
                    ((c.pointer.y - y) / half).clamp(-1., 1.),
                ),
                18.,
            )
        } else {
            (Vec2::ZERO, 5.5)
        };
        let k = 1. - (-rate * dt).exp();
        let cur = prev + (target - prev) * k;
        if (target - cur).length() > 0.004 && (inside || feel.hover > 0.01) {
            ctx.request_repaint();
        }
        ctx.data_mut(|d| d.insert_temp(focus_id, cur));

        let radial = cur.length().clamp(0., 1.42);
        let dir_focus = ease(((radial - 0.16) / 0.54).clamp(0., 1.));
        let all_around = 1. - dir_focus * 0.86;

        let t = (self.time - self.change) as f32;
        let reveal = if t < 1. { ease(t) } else { 1. };
        let boosted = colors.map(|col| {
            let boost = 1.56f32
                .max(232. / f32::from(col.r().max(col.g()).max(col.b()).max(1)))
                .min(3.2);
            Color32::from_rgb(
                (col.r() as f32 * boost).min(255.) as u8,
                (col.g() as f32 * boost).min(255.) as u8,
                (col.b() as f32 * boost).min(255.) as u8,
            )
        });
        let center = c.at(x, y);
        let half_px = half * c.s;
        let breath = if self.is_playing() {
            0.052 + 0.018 * (self.time as f32 * 1.4).sin()
        } else {
            0.036
        };
        let rest_e = breath * reveal * c.opacity;
        let hover_e =
            (feel.hover * 0.98 + feel.press * 0.34 + feel.impact * 0.88).min(1.48) * reveal * c.opacity;

        if rest_e > 0.003 || hover_e > 0.004 {
            let mut mesh = epaint::Mesh::with_texture(c.fx);
            // Quiet, tight resting aura (much less background smoke so hover pops dramatically).
            if rest_e > 0.003 {
                let spread = half_px * 1.32;
                sprite_glow(
                    &mut mesh,
                    center + vec2(0., -half_px * 0.24),
                    spread,
                    spread * 0.86,
                    add_glow(boosted[0], rest_e * 0.72),
                );
                sprite_glow(
                    &mut mesh,
                    center + vec2(0., half_px * 0.26),
                    spread * 0.98,
                    spread * 0.84,
                    add_glow(boosted[1], rest_e * 0.72),
                );
            }
            // Intense edge-hugging bloom (occluded in the middle by the opaque cover art).
            if hover_e > 0.004 {
                let mid_col = mix(boosted[0], boosted[1], 0.5);
                if all_around > 0.04 {
                    let e = 0.44 * hover_e * all_around;
                    let along = half_px * 1.16;
                    let thick = half_px * 0.44;
                    sprite_glow(
                        &mut mesh,
                        center + vec2(0., -half_px),
                        along,
                        thick,
                        add_glow(boosted[0], e),
                    );
                    sprite_glow(
                        &mut mesh,
                        center + vec2(0., half_px),
                        along,
                        thick,
                        add_glow(boosted[1], e),
                    );
                    sprite_glow(
                        &mut mesh,
                        center + vec2(-half_px, 0.),
                        thick,
                        along,
                        add_glow(mid_col, e),
                    );
                    sprite_glow(
                        &mut mesh,
                        center + vec2(half_px, 0.),
                        thick,
                        along,
                        add_glow(mid_col, e),
                    );
                }
                if dir_focus > 0.015 {
                    let max_c = cur.x.abs().max(cur.y.abs()).max(0.001);
                    let bx = cur.x / max_c;
                    let by = cur.y / max_c;
                    let border_pt = center + vec2(bx * half_px, by * half_px);
                    let spot_col = mix(boosted[0], boosted[1], (by * 0.5 + 0.5).clamp(0., 1.));
                    // Elongated tightly along the active edge rather than blooming outward into haze.
                    let rx = half_px * (0.48 + 0.42 * by.abs());
                    let ry = half_px * (0.48 + 0.42 * bx.abs());
                    sprite_glow(
                        &mut mesh,
                        border_pt,
                        rx,
                        ry,
                        add_glow(spot_col, 0.64 * hover_e * dir_focus),
                    );
                    sprite_glow(
                        &mut mesh,
                        border_pt,
                        half_px * 0.34,
                        half_px * 0.34,
                        add_glow(mix(spot_col, WHITE, 0.36), 0.52 * hover_e * dir_focus),
                    );
                }
            }
            c.bloom.add(mesh);
        }
        AlbumFocus {
            feel,
            nx: cur.x,
            ny: cur.y,
            all_around,
            dir_focus,
            colors: boosted,
        }
    }

    /// Coordinates cursor-to-element latch state so empty-canvas cursor dots merge cleanly
    /// into the hovered element and vanish (0 dots while hovering any UI target).
    fn hover_wave(&mut self, ctx: &Context) {
        let key = Id::new("hover-target");
        let target = ctx.data_mut(|d| {
            let area = d.get_temp::<(Rect, Color32)>(key);
            d.remove::<(Rect, Color32)>(key);
            area
        });
        if !can_hover(ctx) {
            self.shell.latch = 0.;
            self.shell.latch_pos = None;
            return;
        }
        let dt = ctx.input(|i| i.stable_dt.min(0.06));
        if let Some((rect, _tint)) = target {
            let center = rect.center();
            let rad = rect.width().max(rect.height()) * 0.55;
            let k = 1. - (-22. * dt).exp();
            self.shell.latch_pos = Some(
                self.shell
                    .latch_pos
                    .map_or(center, |prev| prev.lerp(center, k)),
            );
            self.shell.latch_radius += (rad - self.shell.latch_radius) * k;
            self.shell.latch = (self.shell.latch + dt / 0.15).min(1.);
            if self.shell.latch < 1. {
                ctx.request_repaint();
            }
        } else if self.shell.latch > 0. {
            self.shell.latch = (self.shell.latch - dt / 0.26).max(0.);
            if self.shell.latch <= 0. {
                self.shell.latch_pos = None;
            } else {
                ctx.request_repaint();
            }
        }
    }

    /// Spawns the tactile dot-wave ripple + mobile haptic ONLY when a genuine click/tap
    /// hit an interactive UI element (never on scroll drags, slider drags, or empty canvas touches).
    fn consume_tap_wave(&mut self, ctx: &Context) {
        let key = Id::new("tap-wave-pos");
        let tapped = ctx.data_mut(|d| {
            let p = d.get_temp::<Pos2>(key);
            d.remove::<Pos2>(key);
            p
        });
        let Some(pos) = tapped else {
            return;
        };
        if self.shell.taps.back().is_some_and(|(_, t)| *t == self.time) {
            return;
        }
        self.add_wave(pos);
        #[cfg(target_os = "android")]
        crate::android_bt::haptic();
        #[cfg(target_os = "ios")]
        {
            extern "C" {
                fn wm_tap();
            }
            unsafe {
                wm_tap();
            }
        }
    }

    fn add_wave(&mut self, pos: Pos2) {
        if self.shell.taps.len() == 5 {
            self.shell.taps.pop_front();
        }
        self.shell.taps.push_back((pos, self.time));
    }

    fn click_wave(&mut self, ctx: &Context) {
        self.shell.taps.retain(|(_, t)| self.time - *t < 0.74);
        if self.shell.taps.is_empty() {
            return;
        }
        let rect = ctx.screen_rect();
        let pitch = (rect.width().min(rect.height()) / 45.).max(11.);
        let origin = rect.min + vec2(6., 6.);
        let intro_active = self.page == Welcome
            || self
                .shell
                .intro
                .is_some_and(|intro| intro.reveal_elapsed.is_none());
        let fx = self.shell.fx.id();
        let mut bg_halos = epaint::Mesh::with_texture(fx);
        let mut bg_discs = epaint::Mesh::with_texture(fx);
        let mut fg_echo = epaint::Mesh::with_texture(fx);
        bg_halos.vertices.reserve(1024);
        bg_halos.indices.reserve(1536);
        bg_discs.vertices.reserve(2048);
        bg_discs.indices.reserve(3072);

        // Batch ALL active taps into ONE single background pass + ONE foreground echo pass (zero mesh clones!).
        for &(pos, start) in &self.shell.taps {
            let age = ((self.time - start) / 0.74).clamp(0., 1.) as f32;
            let radius = pitch * 19.5 * (1. - (1. - age).powi(4));
            let echo_r = (radius - pitch * 4.4).max(0.);
            let decay = 1. - ease(age);
            let fg_opt = if age < 0.52 && !intro_active {
                Some((&mut fg_echo, 0.38 * (1. - ease(age / 0.52))))
            } else {
                None
            };
            emit_wave_dots(
                &mut bg_halos,
                &mut bg_discs,
                fg_opt,
                pos,
                origin,
                rect,
                pitch,
                radius,
                pitch * 2.6,
                echo_r,
                pitch * 2.8,
                0.44,
                decay,
                0.48,
                |crest, _| mix(GOLD, WHITE, (crest * 0.68 + (1. - age) * 0.25).min(1.)),
                0.94,
                0.52,
            );
        }
        let bg_painter = ctx.layer_painter(if intro_active {
            LayerId::new(Order::Foreground, Id::new("launch"))
        } else {
            LayerId::background()
        });
        if !bg_halos.vertices.is_empty() {
            bg_painter.add(bg_halos);
        }
        if !bg_discs.vertices.is_empty() {
            bg_painter.add(bg_discs);
        }
        if !fg_echo.vertices.is_empty() {
            ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("echo")))
                .add(fg_echo);
        }
        ctx.request_repaint();
    }
}
