impl App {
    fn choice(&self, c: &Canvas, y: f32, label: &str, on: bool) -> bool {
        let feel = c.feel(Id::new(("choice-row", label)), 15., y - 20., 330., 40., GOLD);
        c.surface_glow(15., y, 330., 40., feel, false, GOLD);
        c.glow_label(
            22. + feel.hover * 1.5,
            y,
            249.,
            14.5,
            mix(WHITE, GOLD, feel.glow * 0.78),
            GOLD,
            feel.glow,
            label,
            false,
        );
        let t =
            c.p.ctx()
                .animate_bool_with_time(Id::new(("switch", label)), on, 0.24);
        if feel.glow > 0.02 || on {
            c.ambient_ellipse(
                c.at(314.5, y),
                36. * c.s,
                22. * c.s,
                GOLD,
                0.14 * feel.glow + if on { 0.12 } else { 0. },
            );
        }
        c.fill(
            293.,
            y - 11.,
            43.,
            22.,
            11.,
            mix(Color32::from_gray(67), GOLD, t),
        );
        c.circle(
            304. + 21. * t,
            y,
            8.4 + feel.hover * 0.5 - feel.press * 0.7 + feel.bounce * 0.8,
            WHITE,
        );
        feel.clicked
    }
    fn inear(&mut self) {
        if self.shell.ceiling == 120 {
            if self.opts.exclusive {
                self.stop_player();
                self.opts.exclusive = false;
                self.route.clear()
            }
            self.shell.ceiling = 84;
            self.set_volume(self.volume().min(60));
        } else {
            self.shell.ceiling = 120;
        }
        self.save()
    }
    fn ticks(&self, c: &Canvas, x: f32, y: f32, r: f32, count: usize, progress: f32) {
        let center = c.at(x, y);
        let half_w = 0.5 * c.s * if count > 30 { 1.8 } else { 0.9 };
        let mut mesh = epaint::Mesh::default();
        mesh.vertices.reserve((count + 1) * 4);
        mesh.indices.reserve((count + 1) * 6);
        let inv_count = 1. / count.max(1) as f32;
        for i in 0..=count {
            let t = i as f32 * inv_count;
            let v = Vec2::angled((120. + 300. * t).to_radians());
            let perp = vec2(-v.y, v.x) * half_w;
            let n = if count > 30 {
                if i % 10 == 0 {
                    12.
                } else {
                    7.
                }
            } else {
                2.5
            };
            let a = center + v * ((r - n) * c.s);
            let b = center + v * (r * c.s);
            let col = if t <= progress { GOLD } else { rgba(92) };
            let base = mesh.vertices.len() as u32;
            mesh.colored_vertex(a - perp, col);
            mesh.colored_vertex(a + perp, col);
            mesh.colored_vertex(b + perp, col);
            mesh.colored_vertex(b - perp, col);
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        c.p.add(mesh);
    }
    fn dial_texture(&mut self, ctx: &Context) -> TextureHandle {
        if let Some(tex) = &self.shell.dial_tex {
            return tex.clone();
        }
        const SZ: usize = 256;
        let half = SZ as f32 * 0.5;
        let max_r = half - 3.0;
        let mut pixels = vec![Color32::TRANSPARENT; SZ * SZ];
        for py in 0..SZ {
            for px in 0..SZ {
                let dx = px as f32 + 0.5 - half;
                let dy = py as f32 + 0.5 - half;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist > max_r + 1.5 {
                    continue;
                }
                let u = (dist / max_r).clamp(0., 1.);
                let edge_aa = (max_r + 1.0 - dist).clamp(0., 1.);
                let col = if dist > max_r - 1.2 {
                    rgba((130. * edge_aa) as u8)
                } else if dist > max_r - 2.4 {
                    Color32::from_rgb(10, 11, 13)
                } else {
                    let a = dy.atan2(dx);
                    let shade = if u < 0.60 {
                        0.55 + (0.36 - 0.55) * (u / 0.60)
                    } else if u < 0.95 {
                        0.36 + (0.53 - 0.36) * ((u - 0.60) / 0.35)
                    } else if u < 0.973 {
                        0.53 + (0.94 - 0.53) * ((u - 0.95) / 0.023)
                    } else if u < 0.992 {
                        0.94 + (0.19 - 0.94) * ((u - 0.973) / 0.019)
                    } else {
                        0.19 + (0.83 - 0.19) * ((u - 0.992) / 0.008)
                    };
                    let silver = (a + 1.9).cos() * 0.20
                        + (2. * a + 1.).cos() * 0.12
                        + (4. * a + 2.4).cos() * 0.14
                        + (10. * a).cos() * 0.042;
                    // Concentric brushed-metal micro-grooves baked cleanly into the texture!
                    let groove = 1. - 0.075 * (0.5 + 0.5 * (u * 54. * std::f32::consts::TAU).cos());
                    let base = mix(
                        Color32::from_rgb(21, 23, 27),
                        Color32::from_rgb(142, 147, 151),
                        shade + silver * u,
                    );
                    Color32::from_rgb(
                        (base.r() as f32 * groove) as u8,
                        (base.g() as f32 * groove) as u8,
                        (base.b() as f32 * groove) as u8,
                    )
                };
                pixels[py * SZ + px] = col;
            }
        }
        let tex = ctx.load_texture(
            "Volume Dial",
            ColorImage {
                size: [SZ, SZ],
                pixels,
            },
            TextureOptions::LINEAR,
        );
        self.shell.dial_tex = Some(tex.clone());
        tex
    }
    fn dial(&mut self, c: &Canvas) {
        let y = (c.h * 0.465).min(322.);
        let radius = (c.h * 0.172).min(115.);
        let d = c.pointer - pos2(180., y);
        let hovered = d.length() <= radius + 23.;
        if hovered {
            c.attract(180. - radius - 20., y - radius - 20., (radius + 20.) * 2., (radius + 20.) * 2., GOLD);
        }
        let dial_hot = ease(c.p.ctx().animate_bool_with_time(
            Id::new("dial-hot"),
            (hovered && can_hover(c.p.ctx())) || self.shell.drag,
            0.22,
        ));
        if dial_hot > 0.01 {
            c.ambient_glow(
                c.at(180., y),
                (radius + 46.) * c.s,
                GOLD,
                0.18 * dial_hot,
            );
        }
        let wheel = c.p.ctx().input(|i| i.raw_scroll_delta.y);
        if hovered && wheel != 0. {
            self.set_volume((self.volume() as f32 + wheel.signum()).clamp(0., 120.) as u8)
        }
        if hovered && c.held && c.p.ctx().input(|i| i.pointer.primary_pressed()) {
            self.shell.drag = true
        }
        if self.shell.drag && c.held && d.length() > 12. {
            let degrees = (d.angle().to_degrees() - 120.).rem_euclid(360.);
            if degrees <= 300. {
                let n = (degrees * 0.4).round() as u8;
                if n.abs_diff(self.volume()) <= 66 || self.shell.ceiling < 120 {
                    self.set_volume(n)
                }
            }
        }
        if self.shell.drag && !c.held {
            self.shell.drag = false;
            self.save()
        }
        let n = self.volume();
        let v =
            c.p.ctx()
                .animate_value_with_time(Id::new("volume-value"), n as f32, 0.14);
        c.weight("SST Bold")
            .text(180., y - radius - 67., 42., WHITE, &n.to_string());
        c.text(
            180.,
            y - radius - 34.,
            13.,
            GOLD,
            &if self.opts.exclusive {
                "Exclusive output  ·  Use hardware volume".into()
            } else if n == 0 {
                "Muted".into()
            } else {
                format!("{:.1} dB", (n as f32 - 120.) / 2.)
            },
        );
        self.ticks(c, 180., y, radius + 19., 120, v / 120.);
        // Soft Gaussian drop shadow (1 quad) + pre-baked brushed-metal dial face (1 rotated quad)!
        let mut shadow = epaint::Mesh::with_texture(c.fx);
        sprite_glow(
            &mut shadow,
            c.at(182., y + 8.),
            (radius + 22.) * c.s,
            (radius + 22.) * c.s,
            Color32::from_black_alpha(155),
        );
        c.p.add(shadow);
        let dial_tex = self.dial_texture(c.p.ctx());
        let angle = v * 0.0015;
        let (sa, ca) = angle.sin_cos();
        let half = (radius + 3.0) * c.s;
        let center = c.at(180., y);
        let tint = if hovered {
            Color32::from_rgb(255, 252, 245)
        } else {
            Color32::from_rgb(238, 240, 242)
        };
        let mut quad = epaint::Mesh::with_texture(dial_tex.id());
        for (lx, ly, u, vv) in [
            (-half, -half, 0., 0.),
            (half, -half, 1., 0.),
            (half, half, 1., 1.),
            (-half, half, 0., 1.),
        ] {
            let rx = lx * ca - ly * sa;
            let ry = lx * sa + ly * ca;
            quad.vertices.push(epaint::Vertex {
                pos: center + vec2(rx, ry),
                uv: pos2(u, vv),
                color: tint,
            });
        }
        quad.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        c.p.add(quad);
        let axis = Vec2::angled((120. + v * 2.5).to_radians()) * c.s;
        c.p.line_segment(
            [
                c.at(180., y) + axis * radius * 0.22,
                c.at(180., y) + axis * radius * 0.94,
            ],
            Stroke::new(3. * c.s, WHITE),
        );
        c.text(110., y + radius + 23., 13., DIM, "0");
        c.text(250., y + radius + 23., 13., DIM, "120");
        let row = y + radius + 63.;
        if self.pill(c, 30., row - 19., 52., 39., "−") {
            self.set_volume(n.saturating_sub(1));
            self.save()
        }
        if self.pill(c, 278., row - 19., 52., 39., "+") {
            self.set_volume(n + 1);
            self.save()
        }
        c.weight("SST Bold").text(180., row, 15., WHITE, "VOLUME");
        if self.choice(c, row + 49., "IEM volume limit", self.shell.ceiling < 120) {
            self.inear()
        }
        c.label(
            20.,
            row + 78.,
            320.,
            12.,
            DIM,
            if self.shell.ceiling < 120 {
                "Limited to 84 / 120   ·   −18 dB maximum"
            } else {
                "Shared output   ·   Unity at 120"
            },
            true,
        );
    }
    fn menu(&mut self, c: &Canvas) {
        let origin = self.shell.menu;
        let mut y = 72.;
        if origin == Lyrics {
            c.fill(16., y, 328., 80., 14., rgba(14));
            c.weight("SST Medium")
                .label(28., y + 18., 220., 13.5, GOLD, "LYRIC TIMING OFFSET", false);
            c.weight("SST Bold").label(
                248.,
                y + 18.,
                84.,
                13.5,
                WHITE,
                &format!("{:+.1} s", self.song().offset),
                true,
            );
            if self.pill(c, 26., y + 36., 94., 34., "−0.1 s") {
                if let Some(song) = self.lib.songs.get_mut(self.id) {
                    song.offset -= 0.1;
                    self.save();
                }
            }
            if self.pill(c, 132., y + 36., 96., 34., "Reset") {
                if let Some(song) = self.lib.songs.get_mut(self.id) {
                    song.offset = 0.;
                    self.save();
                }
            }
            if self.pill(c, 240., y + 36., 94., 34., "+0.1 s") {
                if let Some(song) = self.lib.songs.get_mut(self.id) {
                    song.offset += 0.1;
                    self.save();
                }
            }
            y += 96.;
        }
        let folder_hint = if self.shell.folders.is_empty() {
            "Not set".to_owned()
        } else {
            format!("{} folders", self.shell.folders.len())
        };
        let mode_hint = if self.opts.exclusive {
            "Exclusive".to_owned()
        } else if !self.opts.equalize {
            "Direct".to_owned()
        } else if self.opts.fx.dsd_remastering {
            "DSD".to_owned()
        } else if self.opts.fx.clear_audio_plus {
            "ClearAudio+".to_owned()
        } else {
            "DSP".to_owned()
        };
        // (icon, label, optional right hint, target Page, special: 0=nav, 1=pick, 2=rescan, 3=sound)
        let mut entries: Vec<(&str, &str, String, Page, u8)> = match origin {
            Lyrics => vec![
                ("btn_music_library_filter_all_songs_normal", "Load lyrics", String::new(), Menu, 1),
                ("btn_audio_action_item_transition_to_library_normal", "Hide lyrics", String::new(), Now, 0),
                ("btn_music_library_filter_hi_res_normal", "Song information", String::new(), Info, 0),
                ("a_sca_eq_preset_off", "Source analysis", String::new(), Spectrum, 0),
                ("a_mdr_navi_icon_main_inactive", "Sound & device", mode_hint, Sound, 3),
                ("__settings__", "Settings", String::new(), Settings, 0),
            ],
            Home | Library | Albums | Artists | Queue | Favorites | HiRes | Collection | Genres
            | Transfers | Playlists | Directories => {
                let mut v = vec![
                    ("btn_music_library_filter_folders_normal", "Music folders", folder_hint, Folder, 0),
                    ("btn_audio_action_item_transition_to_library_normal", "Rescan library", if self.shell.scan.is_some() { "Scanning…".into() } else { String::new() }, Folder, 2),
                    ("btn_listsort_handle_normal", "Play queue", format!("{} tracks", self.lib.songs.len()), Queue, 0),
                    ("a_sca_eq_preset_off", "Sound & device", mode_hint, Sound, 3),
                    ("__settings__", "Settings", String::new(), Settings, 0),
                ];
                if !cfg!(target_os = "android") {
                    v.insert(
                        1,
                        ("btn_music_library_filter_all_songs_normal", "Add files or lyrics", String::new(), Menu, 1),
                    );
                }
                v
            }
            Sound | Effects | Devices | Volume => vec![
                ("a_mdr_paired_device_icon", "Audio output", self.codec.clone(), Devices, 0),
                ("a_sca_eq_preset_off", "Sound & device", mode_hint, Sound, 3),
                ("a_mdr_navi_icon_main_inactive", "Volume dial", format!("{}/120", self.volume()), Volume, 0),
                ("btn_music_library_filter_hi_res_normal", "Source analysis", String::new(), Spectrum, 0),
                ("__settings__", "Settings", String::new(), Settings, 0),
            ],
            Info | Spectrum => vec![
                ("a_sca_eq_preset_off", "Source analysis", String::new(), Spectrum, 0),
                ("btn_music_library_filter_hi_res_normal", "Song information", String::new(), Info, 0),
                ("a_mdr_navi_icon_main_inactive", "Sound & device", mode_hint, Sound, 3),
                ("__settings__", "Settings", String::new(), Settings, 0),
            ],
            _ => vec![
                ("btn_music_library_filter_all_songs_normal", "Lyrics", String::new(), Lyrics, 0),
                ("btn_listsort_handle_normal", "Play queue", String::new(), Queue, 0),
                ("btn_music_library_filter_hi_res_normal", "Song information", String::new(), Info, 0),
                ("a_sca_eq_preset_off", "Source analysis", String::new(), Spectrum, 0),
                ("a_mdr_navi_icon_main_inactive", "Sound & device", mode_hint, Sound, 3),
                ("__settings__", "Settings", String::new(), Settings, 0),
            ],
        };
        entries.retain(|e| e.4 != 0 || e.3 != origin);
        if matches!(origin, Home | Library | Now) {
            let conn_hint = if let Some((_, ref name, _, _)) = self.shell.connect_active_output {
                format!("On {name}")
            } else {
                let n = self.shell.connect.peers().len();
                if n > 0 {
                    format!("{n} nearby")
                } else {
                    "Offline LAN".into()
                }
            };
            entries.insert(
                0,
                ("__connect__", "Walkman Connect", conn_hint, Connect, 0),
            );
        }
        if PC && matches!(origin, Home | Library | Now) {
            entries.push(("btn_music_library_filter_albums_normal", "Discman (Audio CD)", String::new(), Disc, 0));
        }
        if MOBILE && matches!(origin, Now | Home | Library) {
            entries.push(("btn_music_library_filter_albums_normal", "Cassette deck", String::new(), Tape, 0));
        }
        if origin != Home {
            entries.push(("a_asc_location_type_icon_home", "Home", String::new(), Home, 0));
        }
        let row = ((c.h - y - 20.) / entries.len().max(1) as f32).clamp(44., 54.);
        for (i, (ico, label, hint, page, special)) in entries.into_iter().enumerate() {
            let feel = c.feel(Id::new(("menu-row", i)), 15., y, 330., row, GOLD);
            c.surface_glow(15., y + row * 0.5, 330., row - 2., feel, false, GOLD);
            let highlight = special == 1 || (special == 0 && page == Folder && origin != Folder);
            let ink = if highlight {
                mix(GOLD, WHITE, feel.glow * 0.25)
            } else {
                mix(WHITE, GOLD, feel.glow * 0.85)
            };
            if ico == "__settings__" {
                self.symbol(c, 34., y + row * 0.5, Settings, ink, feel.glow);
            } else if ico == "__connect__" {
                self.draw_connect_icon(
                    c,
                    34.,
                    y + row * 0.5,
                    ink,
                    feel.glow,
                    self.shell.connect_active_output.is_some(),
                );
            } else {
                self.glow_icon(
                    c,
                    ico,
                    34.,
                    y + row * 0.5,
                    19.,
                    19.,
                    ink,
                    GOLD,
                    feel.glow.max(if highlight { 0.22 } else { 0. }),
                );
            }
            c.weight("SST Medium").glow_label(
                53. + feel.hover * 1.8,
                y + row * 0.5,
                if hint.is_empty() { 250. } else { 172. },
                14.8,
                ink,
                GOLD,
                feel.glow.max(if highlight { 0.22 } else { 0. }),
                label,
                false,
            );
            if !hint.is_empty() {
                c.label(
                    226.,
                    y + row * 0.5,
                    86.,
                    11.8,
                    mix(DIM, GOLD, feel.glow * 0.7),
                    &hint,
                    false,
                );
            }
            c.glow_text(
                323. + feel.hover * 1.8,
                y + row * 0.5,
                18.,
                mix(DIM, GOLD, feel.glow * 0.88),
                GOLD,
                feel.glow,
                "›",
            );
            c.hairline_h(24., y + row - 1., 312., 22);
            if feel.clicked {
                match special {
                    1 => {
                        self.back();
                        self.pick();
                    }
                    2 => {
                        self.back();
                        if self.shell.folders.is_empty() {
                            self.goto(Folder);
                        } else {
                            self.scan(true);
                        }
                    }
                    3 => self.open_sound(0),
                    _ => self.goto(page),
                }
            }
            y += row;
        }
    }
    fn folder(&mut self, c: &Canvas) {
        let mut y = 66.;
        c.weight("SST Bold").label(
            20.,
            y + 8.,
            320.,
            20.,
            WHITE,
            &format!("{} tracks", self.lib.songs.len()),
            false,
        );
        let subtitle = if self.shell.folders.is_empty() {
            "Add one or more folders to watch for music.".to_owned()
        } else if self.shell.folders.len() == 1 {
            "Watching 1 folder  ·  Includes nested albums".to_owned()
        } else {
            format!(
                "Watching {} folders  ·  Includes nested albums",
                self.shell.folders.len()
            )
        };
        c.label(20., y + 31., 320., 12.2, DIM, &subtitle, false);
        y += 50.;

        // Primary luminous Walkman Gold "+ Add music folder" button using the native OS folder picker.
        let add_feel = c.feel(Id::new("add-folder-cta"), 20., y, 320., 40., GOLD);
        if add_feel.glow > 0.01 {
            c.ambient_ellipse(c.at(180., y + 20.), 150. * c.s, 26. * c.s, GOLD, 0.14 * add_feel.glow);
        }
        c.fill(
            20.,
            y,
            320.,
            40.,
            20.,
            mix(GOLD, WHITE, 0.16 * add_feel.hover + 0.22 * add_feel.press),
        );
        c.weight("SST Bold").text(
            180.,
            y + 20.,
            14.,
            Color32::from_rgb(20, 16, 10),
            "+ Add music folder",
        );
        if add_feel.clicked {
            self.choose_folder();
        }
        y += 50.;

        if !self.shell.folders.is_empty() {
            if self.pill(
                c,
                20.,
                y,
                320.,
                36.,
                if self.shell.scan.is_some() {
                    "Scanning folders…"
                } else {
                    "Scan all folders now"
                },
            ) {
                self.scan(true);
            }
            y += 44.;
        }

        #[cfg(target_os = "android")]
        if !crate::android_bt::has_all_files_access() {
            if self.pill(c, 20., y, 320., 33., "Allow all files (FLAC / DSD / LRC)") {
                if let Err(e) = crate::android_bt::open_all_files_settings() {
                    self.notice(e);
                }
            }
            y += 41.;
        }

        let top = y + 4.;
        let bottom = c.h - if self.shell.wide { 14. } else { 74. };
        let view_h = (bottom - top).max(80.);
        let folders = self.shell.folders.clone();
        let row_h = 54.;
        let total_h = folders.len() as f32 * row_h;

        self.shell.scroll_main.offset = self.scroll;
        self.scroll = self.shell.scroll_main.step(
            c.p.ctx(),
            c.inside(0., top, 360., view_h),
            c.held,
            c.s,
            (total_h - view_h).max(0.),
            self.time,
        );

        let mut list = c.clone();
        list.p = c.p.with_clip_rect(Rect::from_min_max(
            pos2(c.pane.left(), c.at(0., top).y),
            pos2(c.pane.right(), c.at(0., bottom).y),
        ));
        let in_list = c.inside(0., top, 360., view_h);
        let mut remove_idx: Option<usize> = None;

        if folders.is_empty() {
            list.label(
                20.,
                top + 38.,
                320.,
                13.,
                DIM,
                "No music folders selected yet.",
                true,
            );
            list.label(
                20.,
                top + 59.,
                320.,
                12.,
                rgba(130),
                if cfg!(target_os = "android") {
                    "Tap + Add music folder to pick folders via Android Files."
                } else {
                    "Select one or multiple folders at once."
                },
                true,
            );
        } else {
            for (i, dir) in folders.iter().enumerate() {
                let ry = top + i as f32 * row_h - self.scroll;
                if ry + row_h < top || ry > bottom {
                    continue;
                }
                let vis = ((ry + row_h - top).min(bottom - ry) / 24.).clamp(0., 1.);
                let mut row = list.clone();
                row.fade(ease(vis));
                let feel = row.feel(Id::new(("watched-dir", i)), 16., ry, 282., row_h - 2., GOLD);
                row.surface_glow(16., ry + row_h * 0.5, 282., row_h - 4., feel, false, GOLD);
                self.icon(
                    &row,
                    "btn_music_library_filter_folders_normal",
                    35.,
                    ry + row_h * 0.5,
                    19.,
                    19.,
                    mix(GOLD, WHITE, feel.glow * 0.3),
                );
                let title = dir
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| dir.display().to_string());
                #[cfg(target_os = "android")]
                let subtitle = crate::android_bt::pretty_path(dir);
                #[cfg(not(target_os = "android"))]
                let subtitle = dir.display().to_string();
                row.weight("SST Medium").glow_label(
                    54.,
                    ry + 18.,
                    236.,
                    14.,
                    mix(WHITE, GOLD, feel.glow * 0.78),
                    GOLD,
                    feel.glow,
                    &title,
                    false,
                );
                row.label(54., ry + 36., 236., 11.2, DIM, &subtitle, false);

                let rm_feel = row.glass(324., ry + row_h * 0.5, 15., false);
                row.weight("SST Medium").glow_text(
                    324.,
                    ry + row_h * 0.5 - 0.5,
                    16.,
                    mix(DIM, WHITE, rm_feel.glow),
                    GOLD,
                    rm_feel.glow,
                    "×",
                );
                if in_list && rm_feel.clicked {
                    remove_idx = Some(i);
                }
                row.hairline_h(22., ry + row_h - 1., 316., 22);
            }
        }
        if let Some(idx) = remove_idx {
            self.remove_music_folder(idx);
        }
        self.mini(c);
    }
    fn sa_switch(&self, c: &Canvas, id: Id, x: f32, y: f32, on: bool) -> bool {
        let feel = c.feel(id, x - 6., y - 16., 54., 32., GOLD);
        let t = c
            .p
            .ctx()
            .animate_bool_with_time(id.with("anim"), on, 0.22);
        if feel.glow > 0.02 || on {
            c.ambient_ellipse(
                c.at(x + 21., y),
                32. * c.s,
                19. * c.s,
                GOLD,
                0.10 * feel.glow + if on { 0.11 } else { 0. },
            );
        }
        c.fill(
            x,
            y - 10.5,
            42.,
            21.,
            10.5,
            mix(Color32::from_gray(64), GOLD, t),
        );
        c.circle(
            x + 10.5 + 21. * t,
            y,
            7.8 + feel.hover * 0.4 - feel.press * 0.5 + feel.bounce * 0.6,
            WHITE,
        );
        feel.clicked
    }
    fn sa_card_frame(c: &Canvas, y: f32, h: f32, active: bool) {
        c.fill(14., y, 332., h, 18., rgba(12));
        if active {
            c.ambient_ellipse(
                c.at(180., y + 66.),
                122. * c.s,
                48. * c.s,
                GOLD,
                0.055,
            );
        }
        c.p.rect_stroke(
            c.rect(14., y, 332., h),
            18. * c.s,
            Stroke::new(
                0.85 * c.s,
                if active {
                    GOLD.gamma_multiply(0.55)
                } else {
                    rgba(28)
                },
            ),
            StrokeKind::Inside,
        );
    }
    fn effects_body(&mut self, c: &Canvas, top: f32) {
        let bottom = c.h - if self.shell.wide { 10. } else { 75. };
        let h = (bottom - top).max(160.);
        let max_scroll = (self.shell.fx_end - h).max(0.);
        self.shell.scroll_main.offset = self.scroll;
        self.scroll = self.shell.scroll_main.step(
            c.p.ctx(),
            c.inside(0., top, 360., h),
            c.held,
            c.s,
            max_scroll,
            self.time,
        );
        let mut sc = c.shift(0., top - self.scroll);
        sc.p = c.p.with_clip_rect(Rect::from_min_max(
            pos2(c.pane.left(), c.at(0., top).y),
            pos2(c.pane.right(), c.at(0., bottom).y),
        ));
        sc.clicked &= c.inside(0., top, 360., h);
        let b = &sc;

        let mut fx = self.opts.fx;
        let mut update = false;
        let mut y = 8.;

        self.sound_master_bar(b, y);
        y += 48.;

        // Re-read after sound_master_bar in case Direct Source was just toggled
        let mut on = self.opts.equalize;

        // Direct Source Active Hero Card (Walkman SourceDirectFragment)
        if !on {
            let card_h = 220.;
            Self::sa_card_frame(b, y, card_h, true);
            self.icon(
                b,
                "ic_se_setting_direct_icon",
                180.,
                y + 58.,
                220.,
                88.,
                GOLD,
            );
            b.weight("SST Bold")
                .text(180., y + 118., 17.5, WHITE, "Direct Source: On");
            b.label(
                24.,
                y + 144.,
                312.,
                11.4,
                DIM,
                "All Sound Adjustment stages bypassed  ·  Bit-transparent.",
                true,
            );
            if self.pill(b, 56., y + 168., 248., 36., "Enable Sound Adjustment") {
                on = true;
                update = true;
            }
            y += card_h + 14.;
        }

        let exclusive_override: Option<&str> = if on && fx.dsd_remastering {
            Some("Overridden while DSD Remastering is on")
        } else if on && fx.clear_audio_plus {
            Some("Overridden while ClearAudio+ is on")
        } else {
            None
        };
        let normal_live = on && !fx.clear_audio_plus && !fx.dsd_remastering;

        // 1. DSEE Ultimate™ Card
        {
            let active = normal_live && fx.dsee_ultimate;
            let card_h = 164.;
            Self::sa_card_frame(b, y, card_h, active);
            self.icon(
                b,
                "a_mdr_dsee_ult_dark",
                84.,
                y + 24.,
                110.,
                20.5,
                if active { GOLD } else { WHITE },
            );
            if self.sa_switch(b, Id::new("sa-sw-dsee"), 290., y + 24., active) {
                fx.dsee_ultimate = !active;
                if fx.dsee_ultimate {
                    fx.clear_audio_plus = false;
                    fx.dsd_remastering = false;
                    on = true;
                }
                update = true;
            }
            self.icon(
                b,
                "ic_se_setting_dsee_ai_tutorial",
                180.,
                y + 84.,
                210.,
                84.,
                if active { WHITE } else { rgba(160) },
            );
            b.label(
                28.,
                y + 142.,
                304.,
                11.4,
                if exclusive_override.is_some() && fx.dsee_ultimate {
                    GOLD.gamma_multiply(0.85)
                } else {
                    DIM
                },
                exclusive_override.filter(|_| fx.dsee_ultimate).unwrap_or(
                    "Restores high-frequency harmonics & dynamic range.",
                ),
                false,
            );
            y += card_h + 14.;
        }

        // 2. DC Phase Linearizer Card (6 Walkman Types: Type A & Type B, LOW/STANDARD/HIGH)
        {
            let active = normal_live && fx.dc_phase_on;
            let card_h = 248.;
            Self::sa_card_frame(b, y, card_h, active);
            b.weight("SST Bold").label(
                28.,
                y + 24.,
                220.,
                14.5,
                if active { GOLD } else { WHITE },
                "DC Phase Linearizer",
                false,
            );
            if self.sa_switch(b, Id::new("sa-sw-dcphase"), 290., y + 24., active) {
                fx.dc_phase_on = !active;
                if fx.dc_phase_on {
                    fx.clear_audio_plus = false;
                    fx.dsd_remastering = false;
                    on = true;
                }
                update = true;
            }
            self.icon(
                b,
                "ic_se_setting_dc_phase_linearizer_tutorial",
                180.,
                y + 82.,
                220.,
                88.,
                if active { WHITE } else { rgba(155) },
            );
            b.label(
                28.,
                y + 136.,
                304.,
                11.4,
                DIM,
                &format!(
                    "Analog amp low-frequency phase  ·  {}",
                    fx.dc_phase_type.label()
                ),
                false,
            );
            for (idx, kind) in crate::dsp::DcPhaseType::ALL.into_iter().enumerate() {
                let col = idx % 3;
                let row = idx / 3;
                let bx = 26. + col as f32 * 104.;
                let by = y + 156. + row as f32 * 38.;
                let sel = active && fx.dc_phase_type == kind;
                let feel = b.feel(Id::new(("dc-type", idx)), bx, by, 98., 31., GOLD);
                let a = b
                    .p
                    .ctx()
                    .animate_bool_with_time(Id::new(("dc-type-on", idx)), sel, 0.18);
                b.fill(bx, by, 98., 31., 15.5, mix(rgba(24), GOLD, a));
                b.weight("SST Medium").glow_text(
                    bx + 49.,
                    by + 15.5,
                    11.4,
                    if sel {
                        Color32::from_rgb(20, 16, 10)
                    } else {
                        mix(WHITE, GOLD, feel.glow * 0.72)
                    },
                    GOLD,
                    if sel { 0. } else { feel.glow },
                    kind.short_label(),
                );
                if feel.clicked {
                    fx.dc_phase_type = kind;
                    fx.dc_phase_on = true;
                    fx.clear_audio_plus = false;
                    fx.dsd_remastering = false;
                    on = true;
                    update = true;
                }
            }
            y += card_h + 14.;
        }

        // 3. Dynamic Normalizer Card
        {
            let active = normal_live && fx.normalize;
            let card_h = 158.;
            Self::sa_card_frame(b, y, card_h, active);
            b.weight("SST Bold").label(
                28.,
                y + 24.,
                220.,
                14.5,
                if active { GOLD } else { WHITE },
                "Dynamic Normalizer",
                false,
            );
            if self.sa_switch(b, Id::new("sa-sw-dyn"), 290., y + 24., active) {
                fx.normalize = !active;
                if fx.normalize {
                    fx.clear_audio_plus = false;
                    fx.dsd_remastering = false;
                    on = true;
                }
                update = true;
            }
            self.icon(
                b,
                "ic_se_setting_dynamic_normalizer_tutorial",
                180.,
                y + 82.,
                210.,
                84.,
                if active { WHITE } else { rgba(155) },
            );
            b.label(
                28.,
                y + 136.,
                304.,
                11.4,
                DIM,
                "Minimizes volume differences between songs.",
                false,
            );
            y += card_h + 14.;
        }

        // 4. Vinyl Processor Card (Official Sony Turntable Visual + 4 Walkman Modes)
        {
            let active = normal_live && fx.vinyl_on;
            let card_h = 266.;
            Self::sa_card_frame(b, y, card_h, active);
            b.weight("SST Bold").label(
                28.,
                y + 24.,
                220.,
                14.5,
                if active { GOLD } else { WHITE },
                "Vinyl Processor",
                false,
            );
            if self.sa_switch(b, Id::new("sa-sw-vinyl"), 290., y + 24., active) {
                fx.vinyl_on = !active;
                if fx.vinyl_on {
                    fx.clear_audio_plus = false;
                    fx.dsd_remastering = false;
                    on = true;
                }
                update = true;
            }
            let vinyl_tex = self.icon_tex(b.p.ctx(), "ic_se_setting_vinyl_processor");
            let img_rect = b.rect(26., y + 44., 308., 116.);
            b.p.image(
                vinyl_tex.id(),
                img_rect,
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                if active { WHITE } else { rgba(165) },
            );
            b.p.rect_stroke(
                img_rect,
                10. * b.s,
                Stroke::new(0.8 * b.s, rgba(36)),
                StrokeKind::Inside,
            );
            for (idx, mode) in crate::dsp::VinylMode::ALL.into_iter().enumerate() {
                let col = idx % 2;
                let row = idx / 2;
                let bx = 26. + col as f32 * 158.;
                let by = y + 174. + row as f32 * 38.;
                let sel = active && fx.vinyl_mode == mode;
                let feel = b.feel(Id::new(("vinyl-mode", idx)), bx, by, 150., 31., GOLD);
                let a = b
                    .p
                    .ctx()
                    .animate_bool_with_time(Id::new(("vinyl-mode-on", idx)), sel, 0.18);
                b.fill(bx, by, 150., 31., 15.5, mix(rgba(24), GOLD, a));
                b.weight("SST Medium").glow_text(
                    bx + 75.,
                    by + 15.5,
                    11.8,
                    if sel {
                        Color32::from_rgb(20, 16, 10)
                    } else {
                        mix(WHITE, GOLD, feel.glow * 0.72)
                    },
                    GOLD,
                    if sel { 0. } else { feel.glow },
                    mode.label(),
                );
                if feel.clicked {
                    fx.vinyl_mode = mode;
                    fx.vinyl_on = true;
                    fx.clear_audio_plus = false;
                    fx.dsd_remastering = false;
                    on = true;
                    update = true;
                }
            }
            y += card_h + 14.;
        }

        // 5. ClearAudio+ Card (Exclusive One-Step Sony Soundstage)
        {
            let active = on && fx.clear_audio_plus && !fx.dsd_remastering;
            let card_h = 150.;
            Self::sa_card_frame(b, y, card_h, active);
            b.weight("SST Bold").label(
                28.,
                y + 24.,
                220.,
                14.5,
                if active { GOLD } else { WHITE },
                "ClearAudio+",
                false,
            );
            if self.sa_switch(b, Id::new("sa-sw-clearaudio"), 290., y + 24., active) {
                fx.clear_audio_plus = !active;
                if fx.clear_audio_plus {
                    fx.dsd_remastering = false;
                    on = true;
                }
                update = true;
            }
            self.icon(
                b,
                "ic_se_setting_clear_audio_plus_tutorial",
                180.,
                y + 72.,
                205.,
                82.,
                if active { GOLD } else { WHITE },
            );
            b.label(
                28.,
                y + 126.,
                304.,
                11.2,
                DIM,
                "One-step clarity & Studio stage  ·  Overrides other effects.",
                false,
            );
            y += card_h + 14.;
        }

        // 6. DSD Remastering Engine Card (Exclusive Software ΔΣ Remastering)
        {
            let active = on && fx.dsd_remastering;
            let card_h = 152.;
            Self::sa_card_frame(b, y, card_h, active);
            b.weight("SST Bold").label(
                28.,
                y + 24.,
                220.,
                14.5,
                if active { GOLD } else { WHITE },
                "DSD Remastering",
                false,
            );
            if self.sa_switch(b, Id::new("sa-sw-dsd"), 290., y + 24., active) {
                fx.dsd_remastering = !active;
                if fx.dsd_remastering {
                    fx.clear_audio_plus = false;
                    on = true;
                }
                update = true;
            }
            self.icon(
                b,
                "ic_se_setting_dsd_remastering",
                180.,
                y + 72.,
                185.,
                74.,
                if active { GOLD } else { WHITE },
            );
            b.label(
                28.,
                y + 127.,
                304.,
                11.2,
                DIM,
                "1-bit ΔΣ engine  ·  Native DSD on DACs, clean PCM everywhere.",
                false,
            );
            y += card_h + 16.;
        }

        // Footer: Saved Sound Settings & Reset
        if self.pill(b, 14., y, 162., 36., "Saved presets") {
            self.shell.preset_modal = true;
            self.shell.preset_detail = None;
            self.shell.preset_renaming = None;
            self.scroll = 0.;
            self.shell.scroll_main.reset();
        }
        if self.pill(b, 184., y, 162., 36., "Reset all") {
            self.reset_sound_adjustment();
            return;
        }
        y += 50.;

        self.shell.fx_end = y;
        if self.shell.fx_end > h {
            c.fill(
                355.,
                top + h * self.scroll / self.shell.fx_end,
                2.,
                (h * h / self.shell.fx_end).max(24.),
                1.,
                rgba(56),
            );
        }

        if update {
            self.opts.fx = fx;
            self.use_dsp(on);
        }
    }
    fn saved_presets_sheet(&mut self, c: &Canvas, top: f32) {
        let bottom = c.h - if self.shell.wide { 10. } else { 75. };
        let h = (bottom - top).max(160.);
        let content_h = 560.;
        let max_scroll = (content_h - h).max(0.);
        self.shell.scroll_main.offset = self.scroll;
        self.scroll = self.shell.scroll_main.step(
            c.p.ctx(),
            c.inside(0., top, 360., h),
            c.held,
            c.s,
            max_scroll,
            self.time,
        );
        let mut sc = c.shift(0., top - self.scroll);
        sc.p = c.p.with_clip_rect(Rect::from_min_max(
            pos2(c.pane.left(), c.at(0., top).y),
            pos2(c.pane.right(), c.at(0., bottom).y),
        ));
        sc.clicked &= c.inside(0., top, 360., h);
        let b = &sc;

        let mut y = 10.;
        b.weight("SST Bold")
            .label(20., y + 14., 230., 16., WHITE, "Saved sound settings", false);
        if self.pill(b, 272., y, 74., 30., "Done") {
            self.shell.preset_modal = false;
            self.shell.preset_detail = None;
            self.shell.preset_renaming = None;
            self.scroll = 0.;
            self.shell.scroll_main.reset();
            return;
        }
        y += 38.;
        b.label(
            20.,
            y,
            320.,
            11.8,
            DIM,
            "Save up to 3 complete Sound Adjustment profiles.",
            false,
        );
        y += 22.;

        let mut action: Option<(u8, usize)> = None; // 0=save, 1=load, 2=delete
        let mut commit_rename: Option<(usize, String)> = None;

        for slot in 0..3 {
            let preset = self.shell.saved_presets[slot].clone();
            let expanded = self.shell.preset_detail == Some(slot);
            let renaming = self
                .shell
                .preset_renaming
                .as_ref()
                .is_some_and(|(s, _)| *s == slot);
            let card_h = match (&preset, expanded, renaming) {
                (None, _, _) => 96.,
                (Some(_), true, _) => 238.,
                (Some(_), false, true) => 154.,
                (Some(_), false, false) => 126.,
            };
            Self::sa_card_frame(b, y, card_h, preset.is_some());

            if let Some(p) = &preset {
                b.weight("SST Bold").label(
                    26.,
                    y + 20.,
                    120.,
                    10.5,
                    GOLD,
                    &format!("SLOT {}", slot + 1),
                    false,
                );
                if renaming {
                    if let Some((_, draft)) = &mut self.shell.preset_renaming {
                        let edit_rect = b.rect(26., y + 32., 224., 30.);
                        let mut ui = Ui::new(
                            b.p.ctx().clone(),
                            Id::new(("preset-rename-ui", slot)),
                            UiBuilder::new().max_rect(edit_rect),
                        );
                        let resp = ui.add(
                            TextEdit::singleline(draft)
                                .desired_width(220. * b.s)
                                .char_limit(32),
                        );
                        if resp.lost_focus() && b.p.ctx().input(|i| i.key_pressed(Key::Enter)) {
                            commit_rename = Some((slot, draft.clone()));
                        }
                    }
                    if self.pill(b, 258., y + 32., 76., 30., "OK") {
                        if let Some((_, draft)) = &self.shell.preset_renaming {
                            commit_rename = Some((slot, draft.clone()));
                        }
                    }
                } else {
                    b.weight("SST Bold")
                        .label(26., y + 40., 296., 15., WHITE, &p.name, false);
                }

                // Compact active-modules preview line
                let mut tags = Vec::new();
                if p.eq_on {
                    tags.push(format!(
                        "EQ {}",
                        crate::dsp::EqPreset::from_index(p.eq_preset).label()
                    ));
                }
                if p.dsee_ultimate {
                    tags.push("DSEE".into());
                }
                if p.dc_phase_on {
                    tags.push(
                        crate::dsp::DcPhaseType::from_index(p.dc_phase_type)
                            .short_label()
                            .into(),
                    );
                }
                if p.normalize {
                    tags.push("Norm".into());
                }
                if p.vinyl_on {
                    tags.push("Vinyl".into());
                }
                let summary_line = if tags.is_empty() {
                    "All modules Off".into()
                } else {
                    tags.join("  ·  ")
                };
                let sum_y = if renaming { y + 74. } else { y + 62. };
                b.label(26., sum_y, 304., 11.4, DIM, &summary_line, false);

                let btn_y = if renaming { y + 106. } else { y + 80. };
                // Gold Load button
                let load_feel = b.feel(Id::new(("preset-load", slot)), 24., btn_y, 76., 30., GOLD);
                b.fill(24., btn_y, 76., 30., 15., GOLD);
                b.weight("SST Bold").text(
                    62.,
                    btn_y + 15.,
                    12.,
                    Color32::from_rgb(20, 16, 10),
                    "Load",
                );
                if load_feel.clicked {
                    action = Some((1, slot));
                }
                if self.pill(b, 106., btn_y, 64., 30., "Save") {
                    action = Some((0, slot));
                }
                if self.pill(
                    b,
                    176.,
                    btn_y,
                    66.,
                    30.,
                    if expanded { "Hide" } else { "Details" },
                ) {
                    self.shell.preset_detail = if expanded { None } else { Some(slot) };
                }
                if self.pill(b, 248., btn_y, 54., 30., "Edit") {
                    self.shell.preset_renaming = Some((slot, p.name.clone()));
                }
                if self.pill(b, 306., btn_y, 28., 30., "×") {
                    action = Some((2, slot));
                }

                if expanded {
                    b.hairline_h(26., btn_y + 38., 304., 28);
                    for (ri, (k, v)) in p.summary_rows().into_iter().enumerate() {
                        let ry = btn_y + 52. + ri as f32 * 20.;
                        b.label(28., ry, 140., 11.4, DIM, k, false);
                        b.weight("SST Medium")
                            .label(168., ry, 162., 11.4, WHITE, &v, true);
                    }
                }
            } else {
                b.weight("SST Bold").label(
                    26.,
                    y + 22.,
                    290.,
                    11.,
                    DIM,
                    &format!("SLOT {}  ·  EMPTY", slot + 1),
                    false,
                );
                if self.pill(b, 24., y + 44., 312., 36., "Save current settings") {
                    action = Some((0, slot));
                }
            }
            y += card_h + 12.;
        }

        if self.pill(b, 14., y + 4., 332., 36., "Reset Sound adjustment settings") {
            self.reset_sound_adjustment();
        }

        if let Some((slot, new_name)) = commit_rename {
            let trimmed = new_name.trim().to_owned();
            if !trimmed.is_empty() {
                if let Some(p) = &mut self.shell.saved_presets[slot] {
                    p.name = trimmed.clone();
                    self.save();
                    self.notice(format!("Renamed  ·  {trimmed}"));
                }
            }
            self.shell.preset_renaming = None;
        }
        if let Some((kind, slot)) = action {
            match kind {
                0 => self.save_user_preset(slot),
                1 => self.load_user_preset(slot),
                _ => self.delete_user_preset(slot),
            }
        }
    }
    fn spectrum(&mut self, c: &Canvas) {
        c.weight("SST Bold")
            .label(22., 81., 315., 17., WHITE, self.song().text("title"), false);
        c.label(22., 107., 318., 13., GOLD, &self.song().label(), false);
        if let Some((id, g)) = &self.shell.graph {
            if *id != self.id {
                self.entered();
                return;
            }
            let y = 149.;
            let height = 122.;
            c.label(22., 134., 310., 12., DIM, "Spectrum   ·   peak dBFS", false);
            for db in [0., -36., -72., -108.] {
                let t = y - db / 108. * height;
                c.fill(22., t, 315., 0.6, 0., rgba(36));
                c.text(31., t + 7., 9., DIM, &format!("{db}"));
            }
            for (i, &db) in g.bins.iter().enumerate() {
                let h = ((db + 108.) / 108.).clamp(0., 1.) * height;
                c.fill(
                    45. + i as f32 * 2.26,
                    y + height - h,
                    1.73,
                    h,
                    0.4,
                    mix(GOLD, WHITE, (db + 40.) / 60.),
                )
            }
            for i in 0..=4 {
                c.text(
                    44. + i as f32 * 69.,
                    y + height + 13.,
                    11.,
                    DIM,
                    &format!("{:.1}k", g.rate as f32 * i as f32 / 8000.),
                )
            }
            c.label(
                22.,
                316.,
                315.,
                12.,
                DIM,
                "Sample peaks   ·   six excerpts",
                false,
            );
            let step = 314. / g.peaks.len() as f32;
            for (i, &peak) in g.peaks.iter().enumerate() {
                let h = peak.min(1.) * 25.;
                c.fill(
                    22. + i as f32 * step,
                    354. - h,
                    step * 0.75,
                    h * 2. + 0.8,
                    1.,
                    rgba(162),
                );
            }
            c.label(
                22.,
                401.,
                318.,
                13.,
                WHITE,
                &format!(
                    "Energy above −70 dB relative to peak to {:.1} kHz",
                    g.bandwidth / 1000.
                ),
                false,
            );
            c.label(
                22.,
                425.,
                318.,
                13.,
                GOLD,
                &g.effective.map_or("Analysis of decoded PCM".into(), |b| {
                    format!("Up to {b} active bits in the sampled PCM")
                }),
                false,
            );
            let note = if g.effective.is_some_and(|b| b < self.song().bits() as u32) {
                "Unused low bits may indicate padding."
            } else if self.song().bits() == 0 {
                "This source uses a lossy codec."
            } else {
                "Bandwidth and bit activity are clues only."
            };
            c.label(22., 455., 318., 12.5, DIM, note, false);
            c.label(
                22.,
                475.,
                318.,
                12.5,
                DIM,
                "A spectrum cannot prove a lossless master.",
                false,
            );
        } else {
            c.label(
                20.,
                216.,
                320.,
                14.,
                DIM,
                if self.shell.status.is_empty() {
                    "Analyzing decoded samples…"
                } else {
                    &self.shell.status
                },
                true,
            );
        }
        self.mini(c)
    }

    fn devices(&mut self, c: &Canvas) {
        c.weight("SST Bold")
            .label(21., 73., 312., 11.5, GOLD, "OUTPUT DEVICES", false);
        let rows = 1 + self.shell.ports.len();
        let top = 90.;
        let bottom = 224.;
        let dev_scroll = self.shell.scroll_dev.step(
            c.p.ctx(),
            c.inside(15., top, 330., bottom - top),
            c.held,
            c.s,
            (rows as f32 * 42. - (bottom - top)).max(0.),
            self.time,
        );
        let mut list = c.clone();
        list.p = c.p.with_clip_rect(Rect::from_min_max(
            pos2(c.pane.left(), c.at(0., top).y),
            pos2(c.pane.right(), c.at(0., bottom).y),
        ));
        for i in 0..rows {
            let y = top + i as f32 * 42. - dev_scroll;
            if y + 42. < top || y > bottom {
                continue;
            }
            let key = if i == 0 {
                String::new()
            } else {
                self.shell.ports[i - 1].clone()
            };
            let selected = self.opts.device == key;
            let vis = ((y + 42. - top).min(bottom - y) / 30.).clamp(0., 1.);
            let mut item = list.clone();
            item.fade(ease(vis));
            let feel = item.feel(Id::new(("dev-row", i)), 15., y, 330., 42., GOLD);
            item.surface_glow(15., y + 20., 330., 40., feel, selected, GOLD);
            if selected {
                item.ambient_glow(item.at(324., y + 20.), 18. * item.s, GOLD, 0.25);
                item.circle(324., y + 20., 4., GOLD)
            }
            let name = if i == 0 {
                let ep = if self.shell.endpoint.is_empty() {
                    "System default"
                } else {
                    self.shell.endpoint.as_str()
                };
                format!("System  ·  {ep}")
            } else if cfg!(target_os = "android") {
                let tail = key.rsplit(':').next().unwrap_or(&key);
                match tail {
                    "BuiltinSpeaker" => "Phone speaker".into(),
                    "BuiltinEarpiece" => "Phone earpiece".into(),
                    "WiredHeadset" => "Wired headset".into(),
                    "WiredHeadphones" => "Wired headphones".into(),
                    "BluetoothA2dp" => "Bluetooth audio".into(),
                    "BluetoothSco" => "Bluetooth voice".into(),
                    "UsbHeadset" | "UsbDevice" => "USB audio device".into(),
                    _ => tail.to_owned(),
                }
            } else {
                key.clone()
            };
            item.glow_label(
                23. + feel.hover * 1.5,
                y + 20.,
                286.,
                13.2,
                if selected {
                    mix(GOLD, WHITE, feel.glow * 0.22)
                } else {
                    mix(WHITE, GOLD, feel.glow * 0.8)
                },
                GOLD,
                feel.glow.max(if selected { 0.30 } else { 0. }),
                &name,
                false,
            );
            if !selected && feel.clicked {
                let was_playing = self.is_playing();
                self.stop_player();
                self.opts.exclusive = false;
                self.opts.device = key;
                self.route.clear();
                self.codec.clear();
                self.save();
                self.sync_bg_deck();
                if was_playing {
                    self.start();
                    self.notice("Output switched");
                } else {
                    self.sync_os_media(true);
                    self.notice("Output changed");
                }
            }
        }
        c.hairline_h(20., bottom + 6., 320., 24);
        if self.choice(c, 250., "IEM volume limit", self.shell.ceiling < 120) {
            self.inear()
        }
        c.label(
            22.,
            284.,
            316.,
            12.5,
            DIM,
            &if self.codec.is_empty() {
                "Bluetooth   ·   System routing".to_owned()
            } else {
                format!("Bluetooth   ·   {}", self.codec)
            },
            false,
        );
        #[cfg(target_os = "android")]
        if self.pill(c, 20., 307., 320., 37., "Bluetooth settings") {
            if let Err(e) = crate::peripheral::open("settings") {
                self.notice(e)
            }
        }
        #[cfg(windows)]
        if self.pill(c, 20., 307., 153., 37., "Bluetooth settings") {
            if let Err(e) = crate::peripheral::open("settings") {
                self.notice(e)
            }
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            #[cfg(windows)]
            let actions = [("Battery levels", "status")];
            #[cfg(target_os = "linux")]
            let actions = [
                ("Sony status", "status"),
                ("LDAC profile", "ldac"),
                ("Toggle DSEE", "dsee"),
                ("ANC", "anc"),
                ("Ambient", "ambient"),
                ("NC off", "off"),
                ("Speak on", "speak"),
                ("Speak off", "quiet"),
            ];
            for (i, (label, key)) in actions.into_iter().enumerate() {
                let (x, y, w) = if cfg!(windows) {
                    (183., 307., 157.)
                } else {
                    (
                        18. + 109. * (i % 3) as f32,
                        301. + 37. * (i / 3) as f32,
                        103.,
                    )
                };
                if self.pill(c, x, y, w, if cfg!(windows) { 37. } else { 33. }, label)
                    && self.shell.request.is_none()
                {
                    self.shell.request = Some(job(move || crate::peripheral::command(key)));
                }
            }
        }
        if !cfg!(target_os = "linux") && self.pill(c, 20., 357., 320., 37., "Sound & headphone controls") {
            self.open_sound(2);
        }
        let y = 414.;
        let status = if !self.shell.status.is_empty() {
            &self.shell.status
        } else if cfg!(target_os = "linux") {
            "Headset controls use sony-headphones. LDAC requests the system default device profile."
        } else if cfg!(target_os = "android") {
            "Active route follows Android audio routing. DSD plays natively over Android 14+ Bit-Perfect USB DACs, or converts to Near-DSD DXD."
        } else {
            "DSD plays natively via ASIO or WASAPI Exclusive DoP on capable DACs, and converts to Near-DSD DXD automatically otherwise."
        };
        let mut line = String::new();
        let mut n = 0;
        for word in status.split_whitespace().chain(std::iter::once("")) {
            if word.is_empty() || line.len() + word.len() > 46 {
                c.label(19., y + n as f32 * 18., 322., 12., DIM, &line, false);
                n += 1;
                line.clear();
                if n >= ((c.h - y - 67.) / 18.).max(3.) as usize {
                    break;
                }
            }
            line.push_str(word);
            line.push(' ');
        }
        self.mini(c)
    }
    fn discman(&mut self, c: &Canvas) {
        #[cfg(any(windows, target_os = "linux"))]
        {
            c.circle(55., 104., 34., rgba(163));
            c.circle(55., 104., 31., rgba(50));
            for i in 0..54 {
                let u = Vec2::angled(i as f32 * std::f32::consts::TAU / 54.);
                c.p.line_segment(
                    [
                        c.at(55., 104.) + u * 11. * c.s,
                        c.at(55., 104.) + u * 33. * c.s,
                    ],
                    Stroke::new(3. * c.s, rgba(((u.x * u.y + 0.5) * 120.) as u8)),
                );
            }
            c.circle(55., 104., 10., Color32::from_gray(56));
            c.circle(55., 104., 6., Color32::from_gray(18));
            c.weight("SST Bold")
                .label(105., 86., 223., 15., WHITE, "Audio CD", false);
            if self.pill(c, 105., 103., 182., 34., "Scan optical drives")
                && self.shell.toc.is_none()
                && self.shell.cd_job.is_none()
            {
                self.shell.disc.clear();
                self.shell.cd_status = "Reading table of contents…".into();
                self.shell.toc = Some(job(crate::disc::scan));
            }
            c.label(19., 168., 322., 13., GOLD, &self.shell.cd_status, false);
            c.label(
                19.,
                191.,
                322.,
                12.,
                DIM,
                "Choose a track to import as uncompressed WAV.",
                false,
            );
            let h = c.h - 285.;
            self.shell.scroll_main.offset = self.scroll;
            self.scroll = self.shell.scroll_main.step(
                c.p.ctx(),
                c.inside(10., 210., 340., h),
                c.held,
                c.s,
                (self.shell.disc.len() as f32 * 47. - h).max(0.),
                self.time,
            );
            let mut list = c.clone();
            list.p = c.p.with_clip_rect(Rect::from_min_max(
                pos2(c.pane.left(), c.at(0., 210.).y),
                pos2(c.pane.right(), c.at(0., 210. + h).y),
            ));
            for (i, t) in self.shell.disc.iter().enumerate() {
                let y = 210. + i as f32 * 47. - self.scroll;
                if y + 47. < 210. || y >= 210. + h {
                    continue;
                }
                list.label(
                    21.,
                    y + 23.,
                    165.,
                    14.,
                    WHITE,
                    &format!("{}   Track {:02}", t.drive, t.number),
                    false,
                );
                list.text(211., y + 23., 13., DIM, &clock(t.seconds()));
                if self.pill(&list, 253., y + 6., 84., 35., "Import")
                    && c.inside(10., 210., 340., h)
                    && self.shell.cd_job.is_none()
                {
                    let t = t.clone();
                    let folder = self.lib.folder.clone();
                    self.shell.cd_status = format!("Reading track {:02}…", t.number);
                    self.shell.cd_job = Some(job(move || crate::disc::import(&t, &folder)));
                }
            }
        }
        self.mini(c)
    }

    #[cfg(any(windows, target_os = "android"))]
    fn ensure_headset_session(&mut self, ctx: &Context) {
        let endpoint = self.opts.device.clone();
        if let Some(session) = self.shell.headset_session.as_mut() {
            session.set_endpoint(endpoint);
        } else {
            let repaint_ctx = ctx.clone();
            self.shell.headset_session = Some(crate::xm::HeadsetSession::start(
                endpoint,
                Arc::new(move || repaint_ctx.request_repaint()),
            ));
        }
    }

    #[cfg(any(windows, target_os = "android"))]
    fn send_headset_setting(&mut self, ctx: &Context, setting: crate::xm::Setting) {
        // Immediate <16ms optimistic UI update across all Sony controls
        if let Some(h) = self.shell.headset.as_mut() {
            setting.apply_optimistic(h);
        }
        if std::env::var_os("WM_PREVIEW").is_some() {
            return;
        }
        self.ensure_headset_session(ctx);
        if let Some(session) = &self.shell.headset_session {
            session.send_set(setting);
        }
    }

    #[cfg(any(windows, target_os = "android"))]
    fn start_nc_optimizer(&mut self, ctx: &Context) {
        use crate::xm::OptimizerStatus;
        let first_phase = self
            .shell
            .headset
            .as_ref()
            .and_then(|h| h.optimizer.as_ref())
            .map(|o| {
                if o.capability.supports_personal() {
                    OptimizerStatus::InProgressPersonal
                } else {
                    OptimizerStatus::InProgressBarometric
                }
            })
            .unwrap_or(OptimizerStatus::InProgressPersonal);
        self.shell.nc_opt_err.clear();
        self.shell.nc_opt_done = false;
        self.shell.nc_opt_running = true;
        self.shell.nc_opt_phase = Some(first_phase);
        self.shell.nc_opt_started_at = self.time;
        if std::env::var_os("WM_PREVIEW").is_some() {
            return;
        }
        self.ensure_headset_session(ctx);
        if let Some(session) = &self.shell.headset_session {
            session.start_optimizer();
        }
    }

    #[cfg(any(windows, target_os = "android"))]
    fn cancel_nc_optimizer(&mut self) {
        self.shell.nc_opt_running = false;
        self.shell.nc_opt_phase = Some(crate::xm::OptimizerStatus::Idle);
        if let Some(session) = &self.shell.headset_session {
            session.cancel_optimizer();
        }
    }

    fn create_playlist(&mut self, raw_name: &str, add_song: Option<usize>) -> bool {
        let name = raw_name.trim();
        if name.is_empty() {
            self.notice("Enter a playlist name");
            return false;
        }
        if self
            .shell
            .lists
            .iter()
            .any(|(existing, _)| existing.eq_ignore_ascii_case(name))
        {
            self.notice("Playlist already exists");
            return false;
        }
        let mut paths = Vec::new();
        if let Some(sid) = add_song {
            if let Some(song) = self.lib.songs.get(sid) {
                paths.push(song.path.clone());
            }
        }
        self.shell.lists.push((name.to_owned(), paths));
        self.shell.counts = None;
        self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
        self.save();
        if add_song.is_some() {
            self.notice(format!("Added to {name}"));
        } else {
            self.notice(format!("Created {name}"));
        }
        true
    }

    fn rename_playlist(&mut self, idx: usize, raw_name: &str) -> bool {
        let name = raw_name.trim();
        if name.is_empty() {
            self.notice("Enter a playlist name");
            return false;
        }
        if idx >= self.shell.lists.len() {
            return false;
        }
        if self
            .shell
            .lists
            .iter()
            .enumerate()
            .any(|(i, (existing, _))| i != idx && existing.eq_ignore_ascii_case(name))
        {
            self.notice("Playlist name already in use");
            return false;
        }
        let old = self.shell.lists[idx].0.clone();
        self.shell.lists[idx].0 = name.to_owned();
        if self.shell.group.0 == "list" && self.shell.group.1 == old {
            self.shell.group.1 = name.to_owned();
        }
        self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
        self.save();
        self.notice(format!("Renamed to {name}"));
        true
    }

    fn resolve_playlist_ids(&self, idx: usize) -> Vec<usize> {
        let Some((_, paths)) = self.shell.lists.get(idx) else {
            return Vec::new();
        };
        let lookup: HashMap<_, _> = self
            .lib
            .songs
            .iter()
            .enumerate()
            .map(|(id, s)| (&s.path, id))
            .collect();
        paths.iter().filter_map(|p| lookup.get(p).copied()).collect()
    }

    fn render_modals(&mut self, c: &Canvas, full_screen: Rect) {
        let t = self.shell.modal_t.clamp(0.0, 1.0);
        let closing = self.shell.modal_closing;
        // Quintic ease-out on open (ultra-fluid landing); smooth S-curve ease-out on dismiss.
        let u = if closing {
            ease(t)
        } else {
            1.0 - (1.0 - t).powi(4)
        };
        if u <= 0.002 {
            return;
        }
        let mut m = c.clone();
        // Keep ambient glows inside the foreground modal layer (above dimmed backdrop).
        m.bloom = m.p.clone();
        m.pane = full_screen;
        m.p.rect_filled(full_screen, 0., Color32::from_black_alpha((182.0 * u) as u8));

        // Center-anchored modal scale + vertical glide + opacity
        let sc = 0.935 + 0.065 * u;
        let dy = (1.0 - u) * if closing { 18.0 } else { 26.0 };
        let anchor_y = c.h * 0.5;
        let mut mc = m.clone();
        mc.s = m.s * sc;
        mc.start = m.at(180.0, anchor_y + dy) - vec2(180.0, anchor_y) * mc.s;
        mc.pointer = ((m.at(m.pointer.x, m.pointer.y) - mc.start) / mc.s).to_pos2();
        mc.fade(u);
        mc.clicked &= !closing && u > 0.45;
        mc.held &= !closing && u > 0.45;

        if {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                self.shell.quit_modal
            }
            #[cfg(any(target_os = "android", target_os = "ios"))]
            {
                false
            }
        } {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            self.render_quit_modal(&mc);
        } else if !self.shell.connect_consent_queue.is_empty() {
            self.render_connect_consent_modal(&mc);
        } else if self.shell.update_modal {
            self.render_update_modal(&mc);
        } else if let Some(sort_page) = self.shell.sort_modal {
            self.render_sort_modal(&mc, sort_page);
        } else if {
            #[cfg(any(windows, target_os = "android"))]
            {
                self.shell.nc_opt_modal
            }
            #[cfg(not(any(windows, target_os = "android")))]
            {
                false
            }
        } {
            #[cfg(any(windows, target_os = "android"))]
            self.render_nc_opt_modal(&mc);
        } else if let Some((song_id, row_ctx)) = self.shell.song_menu {
            self.render_song_menu_modal(&mc, song_id, row_ctx, t, closing);
        } else if let Some(song_id) = self.shell.playlist_picker_song {
            self.render_playlist_picker_modal(&mc, song_id);
        } else if self.shell.playlist_dialog.is_some() {
            self.render_playlist_dialog_modal(&mc);
        } else if let Some(list_idx) = self.shell.playlist_menu {
            self.render_playlist_menu_modal(&mc, list_idx);
        } else if let Some(artists) = self.shell.artist_picker.clone() {
            self.render_artist_picker_modal(&mc, &artists);
        }
    }

    fn render_artist_picker_modal(&mut self, c: &Canvas, artists: &[String]) {
        let count = artists.len().min(6);
        let cw = 320.;
        let cx = (360. - cw) * 0.5;
        let row_h = 52.;
        let ch = 66. + count as f32 * row_h + 12.;
        let cy = ((c.h - ch) * 0.5).max(18.);
        let card = Self::draw_modal_card(c, cx, cy, cw, ch);

        c.weight("SST Bold")
            .label(cx + 18., cy + 28., cw - 58., 15.5, WHITE, "Artists", false);
        let close_feel = c.feel(
            Id::new("art-pick-close"),
            cx + cw - 38.,
            cy + 10.,
            30.,
            30.,
            GOLD,
        );
        self.glow_icon(
            c,
            "btn_audio_play_popup_close_normal",
            cx + cw - 23.,
            cy + 25.,
            20.,
            20.,
            mix(rgba(165), GOLD, close_feel.glow),
            GOLD,
            close_feel.glow,
        );
        if close_feel.clicked {
            self.dismiss_modal();
            return;
        }
        c.hairline_h(cx + 16., cy + 54., cw - 32., 34);

        let mut picked: Option<String> = None;
        for (i, name) in artists.iter().take(count).enumerate() {
            let ry = cy + 62. + i as f32 * row_h;
            let feel = c.feel(
                Id::new(("art-pick-row", i)),
                cx + 8.,
                ry,
                cw - 16.,
                row_h,
                GOLD,
            );
            c.surface_glow(cx + 8., ry + row_h * 0.5, cw - 16., row_h, feel, false, GOLD);
            if let Some(pp) = self.shell.artist_art.portrait_for(name) {
                let (tex, _) = self.lib.cover(c.p.ctx(), &pp);
                c.art(&tex, cx + 34., ry + row_h * 0.5, 34., 17.);
            } else {
                self.glow_icon(
                    c,
                    "btn_music_library_filter_artists_normal",
                    cx + 34.,
                    ry + row_h * 0.5,
                    22.,
                    22.,
                    mix(rgba(185), GOLD, feel.glow * 0.85),
                    GOLD,
                    feel.glow,
                );
            }
            c.weight("SST Medium").glow_label(
                cx + 60. + feel.hover * 1.5,
                ry + row_h * 0.5,
                cw - 76.,
                14.2,
                mix(WHITE, GOLD, feel.glow * 0.85),
                GOLD,
                feel.glow,
                name,
                false,
            );
            if feel.clicked {
                picked = Some(name.clone());
            }
        }
        if let Some(name) = picked {
            self.dismiss_modal();
            self.collection("artist", name);
        } else if c.clicked && !card.contains(c.at(c.pointer.x, c.pointer.y)) {
            self.dismiss_modal();
        }
    }

    #[cfg(any(windows, target_os = "android"))]
    fn render_nc_opt_modal(&mut self, c: &Canvas) {
        use crate::xm::OptimizerStatus;

        let opt = self
            .shell
            .headset
            .as_ref()
            .and_then(|h| h.optimizer.clone());
        let model_name = self
            .shell
            .headset
            .as_ref()
            .map(|h| h.model.clone())
            .unwrap_or_else(|| "Sony Headphones".into());
        let running = self.shell.nc_opt_running;
        let done = self.shell.nc_opt_done;
        let phase = self.shell.nc_opt_phase.unwrap_or(OptimizerStatus::Idle);
        let err = self.shell.nc_opt_err.clone();
        let can_start = opt.as_ref().is_some_and(|o| o.enabled);
        let has_personal = opt
            .as_ref()
            .is_none_or(|o| o.capability.supports_personal());
        let has_baro = opt
            .as_ref()
            .is_none_or(|o| o.capability.supports_barometric());

        let cw = 324.;
        let ch = if err.is_empty() { 416. } else { 442. };
        let cx = (360. - cw) * 0.5;
        let cy = ((c.h - ch) * 0.5).max(16.);
        let card = Self::draw_modal_card(c, cx, cy, cw, ch);

        // Header
        self.icon(
            c,
            "a_mdr_setup_func_icon_nc_optimizer",
            cx + 28.,
            cy + 29.,
            20.,
            20.,
            GOLD,
        );
        c.weight("SST Bold").label(
            cx + 46.,
            cy + 29.,
            cw - 90.,
            15.,
            WHITE,
            "Noise Canceling Optimizer",
            false,
        );
        let close_feel = c.feel(
            Id::new("nc-opt-close"),
            cx + cw - 38.,
            cy + 13.,
            30.,
            30.,
            GOLD,
        );
        self.glow_icon(
            c,
            "btn_audio_play_popup_close_normal",
            cx + cw - 23.,
            cy + 28.,
            19.,
            19.,
            mix(rgba(165), GOLD, close_feel.glow),
            GOLD,
            close_feel.glow,
        );
        if close_feel.clicked {
            self.dismiss_modal();
            return;
        }
        c.hairline_h(cx + 16., cy + 54., cw - 32., 34);

        // Animated Acoustic Calibration Stage (60-120 FPS concentric Walkman Gold sonar)
        let stage_cx = cx + cw * 0.5;
        let stage_cy = cy + 128.;
        let elapsed = (self.time - self.shell.nc_opt_started_at).max(0.) as f32;
        if running {
            c.ambient_glow(c.at(stage_cx, stage_cy), 68. * c.s, GOLD, 0.16);
            for ring in 0..3 {
                let p = (elapsed * 0.55 + ring as f32 / 3.0).fract();
                let rad = 26. + p * 44.;
                let fade = (1.0 - p).powf(1.35);
                c.p.circle_stroke(
                    c.at(stage_cx, stage_cy),
                    rad * c.s,
                    Stroke::new(
                        (1.6 - 0.7 * p) * c.s,
                        GOLD.gamma_multiply(0.62 * fade),
                    ),
                );
            }
        } else if done {
            c.ambient_glow(c.at(stage_cx, stage_cy), 62. * c.s, GOLD, 0.22);
            c.p.circle_stroke(
                c.at(stage_cx, stage_cy),
                44. * c.s,
                Stroke::new(1.4 * c.s, GOLD.gamma_multiply(0.42)),
            );
        } else {
            c.ambient_glow(c.at(stage_cx, stage_cy), 46. * c.s, GOLD, 0.09);
            c.p.circle_stroke(
                c.at(stage_cx, stage_cy),
                42. * c.s,
                Stroke::new(1.0 * c.s, rgba(44)),
            );
        }
        let core_r = if running {
            28. + (elapsed * 3.8).sin() * 1.6
        } else {
            28.
        };
        c.circle(
            stage_cx,
            stage_cy,
            core_r,
            if done {
                GOLD
            } else {
                Color32::from_rgb(24, 25, 30)
            },
        );
        c.p.circle_stroke(
            c.at(stage_cx, stage_cy),
            core_r * c.s,
            Stroke::new(
                1.2 * c.s,
                GOLD.gamma_multiply(if running || done { 0.85 } else { 0.45 }),
            ),
        );
        if done {
            // Crisp obsidian checkmark inside luminous gold core
            let pts = vec![
                c.at(stage_cx - 9., stage_cy + 1.),
                c.at(stage_cx - 2.5, stage_cy + 7.5),
                c.at(stage_cx + 10., stage_cy - 6.5),
            ];
            c.p.add(Shape::line(
                pts,
                Stroke::new(2.6 * c.s, Color32::from_rgb(20, 16, 10)),
            ));
        } else {
            self.glow_icon(
                c,
                "a_mdr_setup_func_icon_nc_optimizer",
                stage_cx,
                stage_cy,
                30.,
                30.,
                if running { WHITE } else { GOLD },
                GOLD,
                if running { 0.72 } else { 0.25 },
            );
        }

        // Phase title + subtitle
        let (headline, subline) = if done {
            (
                "Optimization complete",
                match opt.as_ref().and_then(|o| o.barometric_atm) {
                    Some(atm) => format!("Optimized to {atm:.1} atm for {model_name}"),
                    None => format!("Noise canceling calibrated for {model_name}"),
                },
            )
        } else if running {
            match phase {
                OptimizerStatus::InProgressPersonal => (
                    "Personal Optimizing",
                    "Keep headphones worn normally while test tones play…".into(),
                ),
                OptimizerStatus::InProgressBarometric => (
                    "Atmospheric Pressure Optimizing",
                    "Measuring the atmospheric pressure…".into(),
                ),
                OptimizerStatus::Optimizing => (
                    "Optimizing Noise Canceling",
                    "Applying personal acoustic profile…".into(),
                ),
                _ => (
                    "Starting calibration…",
                    "Keep headphones worn steadily…".into(),
                ),
            }
        } else if !can_start {
            (
                "Noise Canceling is Off",
                "Turn on Noise Canceling to run the optimizer.".into(),
            )
        } else {
            (
                "Ready to calibrate",
                "Start with the headphones worn as you always would.".into(),
            )
        };
        c.weight("SST Bold")
            .label(cx + 18., cy + 194., cw - 36., 15.5, WHITE, headline, true);
        c.label(cx + 18., cy + 216., cw - 36., 11.6, rgba(176), &subline, true);

        // Live Phase Stepper Box
        let box_x = cx + 18.;
        let box_y = cy + 240.;
        let box_w = cw - 36.;
        let mut stages: Vec<(&str, String, bool, bool)> = Vec::new();
        if has_personal {
            let active = running && phase == OptimizerStatus::InProgressPersonal;
            let finished = done
                || (running
                    && matches!(
                        phase,
                        OptimizerStatus::InProgressBarometric
                            | OptimizerStatus::Optimizing
                            | OptimizerStatus::OptimizerEnd
                    ))
                || (!running && opt.as_ref().is_some_and(|o| o.personal_measured == Some(true)));
            let val = if active {
                "Measuring…".into()
            } else if finished {
                "Optimized".into()
            } else {
                "Pending".into()
            };
            stages.push(("Personal fit", val, active, finished));
        }
        if has_baro {
            let active = running && phase == OptimizerStatus::InProgressBarometric;
            let atm_opt = opt.as_ref().and_then(|o| o.barometric_atm);
            let finished = done
                || (running
                    && matches!(
                        phase,
                        OptimizerStatus::Optimizing | OptimizerStatus::OptimizerEnd
                    ))
                || (!running && atm_opt.is_some());
            let val = if active {
                "Measuring…".into()
            } else if let Some(atm) = atm_opt {
                format!("{atm:.1} atm")
            } else if finished {
                "Optimized".into()
            } else {
                "Pending".into()
            };
            stages.push(("Atmospheric pressure", val, active, finished));
        }
        let opt_active = running && phase == OptimizerStatus::Optimizing;
        let opt_val = if opt_active {
            "Applying…".into()
        } else if done {
            "Complete".into()
        } else {
            "Standby".into()
        };
        stages.push(("Acoustic calibration", opt_val, opt_active, done));

        let row_h = 30.;
        let box_h = stages.len() as f32 * row_h + 10.;
        c.fill(box_x, box_y, box_w, box_h, 12., rgba(18));
        c.p.rect_stroke(
            c.rect(box_x, box_y, box_w, box_h),
            12. * c.s,
            Stroke::new(0.7 * c.s, rgba(32)),
            StrokeKind::Inside,
        );
        for (i, (label, val, active, finished)) in stages.iter().enumerate() {
            let ry = box_y + 5. + i as f32 * row_h + row_h * 0.5;
            let dot_col = if *active || *finished {
                GOLD
            } else {
                rgba(76)
            };
            if *active {
                c.ambient_glow(c.at(box_x + 16., ry), 9. * c.s, GOLD, 0.35);
            }
            c.circle(box_x + 16., ry, if *active { 3.8 } else { 3.0 }, dot_col);
            let lbl_c = if *active {
                c.weight("SST Medium")
            } else {
                c.clone()
            };
            lbl_c.label(
                box_x + 28.,
                ry,
                148.,
                12.2,
                if *active || *finished { WHITE } else { rgba(154) },
                label,
                false,
            );
            let val_c = if *active || *finished {
                c.weight("SST Medium")
            } else {
                c.clone()
            };
            val_c.label(
                box_x + box_w - 102.,
                ry,
                90.,
                11.8,
                if *active || *finished { GOLD } else { DIM },
                val,
                true,
            );
        }

        if !err.is_empty() {
            c.label(
                cx + 18.,
                box_y + box_h + 18.,
                cw - 36.,
                11.4,
                Color32::from_rgb(245, 168, 124),
                &err,
                true,
            );
        }

        // Action Buttons
        let btn_y = cy + ch - 52.;
        let btn_h = 36.;
        if running {
            let bw = 148.;
            let bx = cx + (cw - bw) * 0.5;
            let feel = c.feel(Id::new("nc-opt-cancel"), bx, btn_y, bw, btn_h, GOLD);
            c.fill(bx, btn_y, bw, btn_h, 18., mix(rgba(28), rgba(44), feel.hover));
            c.p.rect_stroke(
                c.rect(bx, btn_y, bw, btn_h),
                18. * c.s,
                Stroke::new(0.9 * c.s, mix(rgba(64), GOLD, feel.glow * 0.6)),
                StrokeKind::Inside,
            );
            c.weight("SST Medium")
                .label(bx, btn_y + btn_h * 0.5, bw, 13., WHITE, "Cancel", true);
            if feel.clicked {
                self.cancel_nc_optimizer();
            }
        } else {
            let bw = (cw - 48.) * 0.5;
            let lx = cx + 18.;
            let rx = lx + bw + 12.;

            let left_label = if done { "Optimize again" } else { "Close" };
            let lf = c.feel(Id::new("nc-opt-left"), lx, btn_y, bw, btn_h, GOLD);
            c.fill(lx, btn_y, bw, btn_h, 18., mix(rgba(26), rgba(40), lf.hover));
            c.p.rect_stroke(
                c.rect(lx, btn_y, bw, btn_h),
                18. * c.s,
                Stroke::new(0.85 * c.s, mix(rgba(52), GOLD, lf.glow * 0.5)),
                StrokeKind::Inside,
            );
            c.weight("SST Medium")
                .label(lx, btn_y + btn_h * 0.5, bw, 12.6, WHITE, left_label, true);

            let right_label = if done { "Done" } else { "Start" };
            let rf = c.feel(Id::new("nc-opt-right"), rx, btn_y, bw, btn_h, GOLD);
            let right_enabled = done || can_start;
            let rfill = if right_enabled {
                mix(GOLD, WHITE, rf.hover * 0.14)
            } else {
                rgba(28)
            };
            c.fill(rx, btn_y, bw, btn_h, 18., rfill);
            c.weight("SST Bold").label(
                rx,
                btn_y + btn_h * 0.5,
                bw,
                12.8,
                if right_enabled {
                    Color32::from_rgb(24, 19, 10)
                } else {
                    DIM
                },
                right_label,
                true,
            );

            if lf.clicked {
                if done {
                    self.start_nc_optimizer(c.p.ctx());
                } else {
                    self.dismiss_modal();
                }
            } else if rf.clicked && right_enabled {
                if done {
                    self.dismiss_modal();
                } else {
                    self.start_nc_optimizer(c.p.ctx());
                }
            }
        }

        if c.clicked && !card.contains(c.at(c.pointer.x, c.pointer.y)) {
            self.dismiss_modal();
        }
    }

    fn draw_modal_card(c: &Canvas, x: f32, y: f32, w: f32, h: f32) -> Rect {
        let card = c.rect(x, y, w, h);
        // Smooth multi-layered Gaussian-feathered ambient drop shadow behind obsidian glass card
        const LAYERS: usize = 14;
        for i in (0..LAYERS).rev() {
            let t = (i + 1) as f32 / LAYERS as f32; // 0..1 from inner umbra to outer feathered mist
            let spread = (1.5 + t.powf(1.38) * 26.0) * c.s;
            let y_off = (0.5 + t.powf(1.25) * 9.0) * c.s;
            let radius = 18.0 * c.s + spread * 0.72;
            let alpha = ((1.0 - t).powf(2.05) * 21.0).round().clamp(1.0, 22.0) as u8;
            let shadow_rect = card.expand(spread).translate(vec2(0.0, y_off));
            c.p.rect_filled(shadow_rect, radius, Color32::from_black_alpha(alpha));
        }
        c.fill(x, y, w, h, 18., Color32::from_rgb(20, 22, 27));
        c.p.rect_stroke(
            card,
            18. * c.s,
            Stroke::new(1.0 * c.s, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
            StrokeKind::Inside,
        );
        card
    }

    fn render_song_menu_modal(
        &mut self,
        c: &Canvas,
        song_id: usize,
        row_ctx: Option<usize>,
        anim_t: f32,
        closing: bool,
    ) {
        if song_id >= self.lib.songs.len() {
            self.clear_all_modals();
            return;
        }
        let in_playlist = self.page == Collection && self.shell.group.0 == "list";
        let in_queue = row_ctx.is_some() && !in_playlist && song_id != self.id;
        let has_extra = in_queue || in_playlist;

        let cw = 328.;
        let cx = (360. - cw) * 0.5;
        let row_h = 42.;
        let item_count = 8 + usize::from(has_extra);
        let ch = 88. + item_count as f32 * row_h + 14.;
        let cy = ((c.h - ch) * 0.5).max(16.);
        let card = Self::draw_modal_card(c, cx, cy, cw, ch);

        let cover_key = self.lib.songs[song_id].cover.clone();
        let (tex, colors) = self.lib.cover(c.p.ctx(), &cover_key);
        let title = self.lib.songs[song_id].text("title").to_owned();
        let artist = self.lib.songs[song_id].text("artist").to_owned();
        let album = self.lib.songs[song_id].text("album").to_owned();
        let format_str = self.lib.songs[song_id].text("format").to_owned();
        let hires = self.lib.songs[song_id].info["hires"] == true;
        let dur_str = clock(self.lib.songs[song_id].duration());
        let is_fav = self.lib.songs[song_id].favorite;
        let song_path = self.lib.songs[song_id].path.clone();

        // Warm subtle Walkman header aura behind left album art
        let mut header_clip = c.clone();
        header_clip.p = c.p.with_clip_rect(card);
        header_clip.bloom = header_clip.p.clone();
        header_clip.ambient_ellipse(
            c.at(cx + 52., cy + 42.),
            88. * c.s,
            52. * c.s,
            mix(colors[0], GOLD, 0.35),
            0.22,
        );

        // Left-side Album Art (52x52 dp, rounded 8)
        c.art(&tex, cx + 42., cy + 42., 52., 8.);
        c.p.rect_stroke(
            c.rect(cx + 16., cy + 16., 52., 52.),
            8. * c.s,
            Stroke::new(0.8 * c.s, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
            StrokeKind::Inside,
        );

        // Top header text beside album art: Song Title, Artist, and Format · Duration
        let text_x = cx + 78.;
        let text_w = cw - 114.;
        c.weight("SST Bold")
            .label(text_x, cy + 24., text_w, 15.0, WHITE, &title, false);
        let artist_disp = format_artists(&artist);
        c.weight("SST Medium")
            .label(text_x, cy + 43., text_w, 12.5, rgba(196), &artist_disp, false);
        let spec = if format_str.is_empty() {
            dur_str
        } else {
            format!("{format_str}  ·  {dur_str}")
        };
        c.weight("SST Medium").label(
            text_x,
            cy + 60.,
            text_w,
            10.8,
            if hires { GOLD } else { DIM },
            &spec,
            false,
        );

        // Top-right close icon
        let close_feel = c.feel(
            Id::new("song-menu-close"),
            cx + cw - 38.,
            cy + 8.,
            30.,
            30.,
            GOLD,
        );
        self.glow_icon(
            c,
            "btn_audio_play_popup_close_normal",
            cx + cw - 23.,
            cy + 23.,
            20.,
            20.,
            mix(rgba(165), GOLD, close_feel.glow),
            GOLD,
            close_feel.glow,
        );
        if close_feel.clicked {
            self.dismiss_modal();
            return;
        }

        // Feathered hairline divider separating header from Sony Walkman actions
        c.hairline_h(cx + 14., cy + 80., cw - 28., 44);

        let fav_label = if is_fav {
            "Remove from Favorites"
        } else {
            "Add to Favorites"
        };
        let fav_icon = if is_fav {
            "btn_audio_play_favorite_on_normal"
        } else {
            "btn_audio_play_favorite_off_normal"
        };

        let mut actions: Vec<(u8, &str, Option<&str>, bool)> = vec![
            (0, "Play Next", Some("btn_audio_next_track_normal"), false),
            (
                1,
                "Add to Play Queue",
                Some("btn_listsort_handle_normal"),
                false,
            ),
            (
                2,
                "Add to playlist",
                Some("btn_music_library_filter_playlists_normal"),
                false,
            ),
            (3, fav_label, Some(fav_icon), is_fav),
            (
                4,
                "Jump to songs of the same artist",
                Some("btn_music_library_filter_artists_normal"),
                false,
            ),
            (
                5,
                "Jump to songs of the same album",
                Some("btn_music_library_filter_albums_normal"),
                false,
            ),
            (9, "Send to nearby Walkman", Some("__connect__"), false),
            (6, "Detailed information of the song", None, false),
        ];
        if in_queue {
            actions.push((
                7,
                "Remove from Play Queue",
                Some("btn_audio_play_popup_close_normal"),
                false,
            ));
        } else if in_playlist {
            actions.push((
                8,
                "Remove from playlist",
                Some("btn_audio_play_popup_close_normal"),
                false,
            ));
        }

        let mut chosen_action: Option<u8> = None;
        for (i, (code, label, icon_opt, gold_hint)) in actions.into_iter().enumerate() {
            let row_u = if closing || anim_t >= 0.999 {
                1.0
            } else {
                let st = ((anim_t * 0.26 - i as f32 * 0.014) / 0.17).clamp(0.0, 1.0);
                1.0 - (1.0 - st).powi(3)
            };
            let mut rc = c.shift(0., (1.0 - row_u) * 7.5);
            rc.bloom = rc.p.clone();
            rc.fade(row_u);
            let ry = cy + 86. + i as f32 * row_h;
            if matches!(code, 7 | 8) {
                rc.hairline_h(cx + 16., ry, cw - 32., 30);
            }
            let feel = rc.feel(
                Id::new(("song-menu-act", code)),
                cx + 8.,
                ry,
                cw - 16.,
                row_h,
                GOLD,
            );
            rc.surface_glow(cx + 8., ry + row_h * 0.5, cw - 16., row_h, feel, false, GOLD);
            let danger = matches!(code, 7 | 8);
            let base_col = if danger {
                Color32::from_rgb(240, 146, 136)
            } else if gold_hint {
                GOLD
            } else {
                Color32::from_gray(236)
            };
            let ink = if danger {
                mix(base_col, WHITE, feel.glow * 0.3)
            } else {
                mix(base_col, GOLD, feel.glow * 0.85)
            };
            let ix = cx + 30.;
            let iy = ry + row_h * 0.5;
            if let Some(icon_name) = icon_opt {
                if icon_name == "__connect__" {
                    self.draw_connect_icon(&rc, ix, iy, ink, feel.glow, false);
                } else {
                    let sz = if code == 3 { 28. } else { 20. };
                    self.glow_icon(&rc, icon_name, ix, iy, sz, sz, ink, GOLD, feel.glow);
                }
            } else {
                // Crisp Walkman "(i)" info emblem
                if feel.glow > 0.02 {
                    rc.ambient_glow(rc.at(ix, iy), 16. * rc.s, GOLD, 0.16 * feel.glow);
                }
                rc.p.circle_stroke(rc.at(ix, iy), 8.2 * rc.s, Stroke::new(1.35 * rc.s, ink));
                rc.circle(ix, iy - 3.2, 1.15, ink);
                rc.fill(ix - 0.85, iy - 0.5, 1.7, 5.2, 0.85, ink);
            }
            rc.weight("SST Medium").glow_label(
                cx + 54. + feel.hover * 1.5,
                iy,
                cw - 68.,
                13.6,
                ink,
                GOLD,
                feel.glow * 0.85,
                label,
                false,
            );
            if feel.clicked {
                chosen_action = Some(code);
            }
        }

        if let Some(code) = chosen_action {
            match code {
                0 => {
                    self.dismiss_modal();
                    self.q = self
                        .queue
                        .update(&json!({"op":"playNext","id":song_id}));
                    self.sync_bg_deck();
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.notice("Playing next");
                }
                1 => {
                    self.dismiss_modal();
                    self.q = self
                        .queue
                        .update(&json!({"op":"append","id":song_id}));
                    self.sync_bg_deck();
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.notice("Added to play queue");
                }
                2 => {
                    self.open_playlist_picker(song_id);
                }
                3 => {
                    self.dismiss_modal();
                    self.lib.songs[song_id].favorite = !is_fav;
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.save();
                    self.notice(if is_fav {
                        "Removed from Favorites"
                    } else {
                        "Added to Favorites"
                    });
                }
                4 => {
                    let parts: Vec<String> =
                        credits(&artist).into_iter().map(str::to_owned).collect();
                    if parts.len() > 1 {
                        self.open_artist_picker(parts);
                    } else {
                        self.dismiss_modal();
                        let primary = parts.into_iter().next().unwrap_or(artist);
                        self.collection("artist", primary);
                    }
                }
                5 => {
                    self.dismiss_modal();
                    self.collection("album", album);
                }
                6 => {
                    self.dismiss_modal();
                    self.shell.info_song = Some(song_id);
                    self.goto(Info);
                }
                7 => {
                    self.dismiss_modal();
                    self.q = self
                        .queue
                        .update(&json!({"op":"remove","id":song_id}));
                    self.sync_bg_deck();
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.save();
                    self.notice("Removed from queue");
                }
                8 => {
                    self.dismiss_modal();
                    if let Some((_, paths)) = self
                        .shell
                        .lists
                        .iter_mut()
                        .find(|(n, _)| n == &self.shell.group.1)
                    {
                        paths.retain(|p| p != &song_path);
                    }
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.save();
                    self.notice("Removed from playlist");
                }
                9 => {
                    self.dismiss_modal();
                    self.start_connect_send_tracks(vec![song_id], title);
                }
                _ => self.dismiss_modal(),
            }
        } else if c.clicked && !card.contains(c.at(c.pointer.x, c.pointer.y)) {
            self.dismiss_modal();
        }
    }

    fn render_playlist_picker_modal(&mut self, c: &Canvas, song_id: usize) {
        if song_id >= self.lib.songs.len() {
            self.shell.playlist_picker_song = None;
            return;
        }
        let song_title = self.lib.songs[song_id].text("title").to_owned();
        let song_path = self.lib.songs[song_id].path.clone();
        let list_count = self.shell.lists.len();
        let visible_rows = list_count.min(5);

        let cw = 328.;
        let cx = (360. - cw) * 0.5;
        let ch = 128. + if visible_rows == 0 { 44. } else { visible_rows as f32 * 52. } + 14.;
        let cy = ((c.h - ch) * 0.5).max(18.);
        let card = Self::draw_modal_card(c, cx, cy, cw, ch);

        c.weight("SST Bold")
            .label(cx + 18., cy + 25., cw - 60., 16., WHITE, "Add to playlist", false);
        c.label(cx + 18., cy + 44., cw - 60., 12., DIM, &song_title, false);

        let close_feel = c.feel(
            Id::new("pl-pick-close"),
            cx + cw - 38.,
            cy + 8.,
            30.,
            30.,
            GOLD,
        );
        self.glow_icon(
            c,
            "btn_audio_play_popup_close_normal",
            cx + cw - 23.,
            cy + 23.,
            20.,
            20.,
            mix(rgba(165), GOLD, close_feel.glow),
            GOLD,
            close_feel.glow,
        );
        if close_feel.clicked {
            self.dismiss_modal();
            return;
        }

        // Gold "+ Create new playlist" button
        let create_y = cy + 62.;
        let new_feel = c.feel(
            Id::new("pl-pick-new"),
            cx + 16.,
            create_y,
            cw - 32.,
            40.,
            GOLD,
        );
        c.fill(
            cx + 16.,
            create_y,
            cw - 32.,
            40.,
            12.,
            mix(GOLD, WHITE, 0.16 * new_feel.hover),
        );
        c.weight("SST Bold").text(
            cx + cw * 0.5,
            create_y + 20.,
            13.8,
            Color32::from_rgb(28, 22, 11),
            "+ Create new playlist",
        );
        if new_feel.clicked {
            self.open_playlist_dialog(PlaylistDialog::Create {
                name: String::new(),
                add_song: Some(song_id),
            });
            return;
        }

        c.hairline_h(cx + 16., cy + 114., cw - 32., 36);

        let list_top = cy + 122.;
        if list_count == 0 {
            c.text(
                cx + cw * 0.5,
                list_top + 22.,
                12.5,
                DIM,
                "No custom playlists yet.",
            );
        } else {
            let list_h = visible_rows as f32 * 52.;
            let max_s = (list_count as f32 * 52. - list_h).max(0.);
            let scroll = self.shell.scroll_dev.step(
                c.p.ctx(),
                c.inside(cx, list_top, cw, list_h),
                c.held,
                c.s,
                max_s,
                self.time,
            );
            let mut sc = c.clone();
            sc.p = c.p.with_clip_rect(c.rect(cx, list_top, cw, list_h));
            sc.bloom = sc.p.clone();
            let list_snapshot: Vec<(usize, String, usize, bool)> = self
                .shell
                .lists
                .iter()
                .enumerate()
                .rev()
                .map(|(orig_idx, (name, paths))| {
                    (orig_idx, name.clone(), paths.len(), paths.contains(&song_path))
                })
                .collect();
            let mut picked: Option<usize> = None;
            for (display_i, (orig_idx, name, track_len, already)) in
                list_snapshot.into_iter().enumerate()
            {
                let ry = list_top + display_i as f32 * 52. - scroll;
                if ry + 52. < list_top || ry > list_top + list_h {
                    continue;
                }
                let feel = sc.feel(
                    Id::new(("pl-pick-row", orig_idx)),
                    cx + 10.,
                    ry,
                    cw - 20.,
                    50.,
                    GOLD,
                );
                sc.surface_glow(cx + 10., ry + 25., cw - 20., 50., feel, already, GOLD);
                self.glow_icon(
                    &sc,
                    "btn_music_library_filter_playlists_normal",
                    cx + 30.,
                    ry + 25.,
                    22.,
                    22.,
                    mix(GOLD, WHITE, feel.glow * 0.25),
                    GOLD,
                    feel.glow.max(0.2),
                );
                sc.weight("SST Medium").glow_label(
                    cx + 52.,
                    ry + 17.,
                    cw - 122.,
                    14.,
                    mix(WHITE, GOLD, feel.glow * 0.8),
                    GOLD,
                    feel.glow,
                    &name,
                    false,
                );
                sc.label(
                    cx + 52.,
                    ry + 35.,
                    cw - 122.,
                    11.,
                    DIM,
                    &format!(
                        "{} {}",
                        track_len,
                        if track_len == 1 { "track" } else { "tracks" }
                    ),
                    false,
                );
                if already {
                    sc.weight("SST Bold")
                        .text(cx + cw - 38., ry + 25., 11., GOLD, "Added");
                }
                if feel.clicked && c.inside(cx, list_top, cw, list_h) {
                    picked = Some(orig_idx);
                }
            }
            if let Some(orig_idx) = picked {
                let name = self.shell.lists[orig_idx].0.clone();
                if self.shell.lists[orig_idx].1.contains(&song_path) {
                    self.notice(format!("Already in {name}"));
                } else {
                    self.shell.lists[orig_idx].1.push(song_path);
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.save();
                    self.notice(format!("Added to {name}"));
                }
                self.dismiss_modal();
                self.shell.scroll_dev.reset();
                return;
            }
        }

        if c.clicked && !card.contains(c.at(c.pointer.x, c.pointer.y)) {
            self.dismiss_modal();
            self.shell.scroll_dev.reset();
        }
    }

    fn render_playlist_dialog_modal(&mut self, c: &Canvas) {
        let Some(mut dlg) = self.shell.playlist_dialog.clone() else {
            return;
        };
        let (title, submit_label) = match &dlg {
            PlaylistDialog::Create { .. } => ("New playlist", "Create"),
            PlaylistDialog::Rename { .. } => ("Rename playlist", "Save"),
        };
        let cw = 320.;
        let ch = 182.;
        let cx = (360. - cw) * 0.5;
        // Upper-middle placement keeps dialog cleanly above Android soft keyboard
        let cy = ((c.h - ch) * 0.34).clamp(24., (c.h - ch - 24.).max(24.));
        let card = Self::draw_modal_card(c, cx, cy, cw, ch);

        c.weight("SST Bold")
            .label(cx + 20., cy + 28., cw - 40., 16., WHITE, title, false);
        c.label(
            cx + 20.,
            cy + 48.,
            cw - 40.,
            11.8,
            DIM,
            "Give your Walkman playlist a name.",
            false,
        );

        let input_y = cy + 68.;
        c.fill(cx + 18., input_y, cw - 36., 38., 10., Color32::from_rgb(13, 14, 18));
        c.p.rect_stroke(
            c.rect(cx + 18., input_y, cw - 36., 38.),
            10. * c.s,
            Stroke::new(1.0 * c.s, GOLD.gamma_multiply(0.55)),
            StrokeKind::Inside,
        );
        let name_ref = match &mut dlg {
            PlaylistDialog::Create { name, .. } | PlaylistDialog::Rename { name, .. } => name,
        };
        let edit_rect = c.rect(cx + 28., input_y + 2., cw - 56., 34.);
        let mut ui = Ui::new(
            c.p.ctx().clone(),
            Id::new("playlist-name-ui"),
            UiBuilder::new().layer_id(c.p.layer_id()).max_rect(edit_rect),
        );
        ui.set_clip_rect(edit_rect);
        let resp = ui.put(
            edit_rect,
            TextEdit::singleline(name_ref)
                .id(Id::new("playlist-name-input"))
                .hint_text("Playlist name")
                .font(FontId::proportional(14. * c.s))
                .text_color(WHITE)
                .frame(false)
                .char_limit(48)
                .vertical_align(Align::Center)
                .margin(0),
        );
        if !resp.has_focus() && !resp.lost_focus() {
            resp.request_focus();
        }
        let enter_pressed = c.p.ctx().input(|i| i.key_pressed(Key::Enter));

        let btn_y = cy + 124.;
        let half = (cw - 48.) * 0.5;
        let cancel = self.pill(c, cx + 18., btn_y, half, 38., "Cancel");
        let ok_feel = c.feel(
            Id::new("pl-dlg-ok"),
            cx + 30. + half,
            btn_y,
            half,
            38.,
            GOLD,
        );
        c.fill(
            cx + 30. + half,
            btn_y,
            half,
            38.,
            19.,
            mix(GOLD, WHITE, 0.16 * ok_feel.hover),
        );
        c.weight("SST Bold").text(
            cx + 30. + half * 1.5,
            btn_y + 19.,
            13.8,
            Color32::from_rgb(28, 22, 11),
            submit_label,
        );

        let submit = ok_feel.clicked || enter_pressed;
        if cancel || (c.clicked && !card.contains(c.at(c.pointer.x, c.pointer.y))) {
            self.dismiss_modal();
        } else if submit {
            let ok = match &dlg {
                PlaylistDialog::Create { name, add_song } => {
                    self.create_playlist(name, *add_song)
                }
                PlaylistDialog::Rename { idx, name } => self.rename_playlist(*idx, name),
            };
            if ok {
                self.dismiss_modal();
            } else {
                self.shell.playlist_dialog = Some(dlg);
            }
        } else {
            self.shell.playlist_dialog = Some(dlg);
        }
    }

    fn render_playlist_menu_modal(&mut self, c: &Canvas, list_idx: usize) {
        if list_idx >= self.shell.lists.len() {
            self.shell.playlist_menu = None;
            return;
        }
        let name = self.shell.lists[list_idx].0.clone();
        let count = self.shell.lists[list_idx].1.len();

        let cw = 316.;
        let cx = (360. - cw) * 0.5;
        let row_h = 46.;
        let ch = 80. + 5. * row_h + 12.;
        let cy = ((c.h - ch) * 0.5).max(20.);
        let card = Self::draw_modal_card(c, cx, cy, cw, ch);

        self.glow_icon(
            c,
            "btn_music_library_filter_playlists_normal",
            cx + 34.,
            cy + 36.,
            28.,
            28.,
            GOLD,
            GOLD,
            0.35,
        );
        c.weight("SST Bold")
            .label(cx + 58., cy + 26., cw - 98., 15.5, WHITE, &name, false);
        c.label(
            cx + 58.,
            cy + 46.,
            cw - 98.,
            11.8,
            DIM,
            &format!("{} {}", count, if count == 1 { "track" } else { "tracks" }),
            false,
        );
        let close_feel = c.feel(
            Id::new("pl-menu-close"),
            cx + cw - 38.,
            cy + 8.,
            30.,
            30.,
            GOLD,
        );
        self.glow_icon(
            c,
            "btn_audio_play_popup_close_normal",
            cx + cw - 23.,
            cy + 23.,
            20.,
            20.,
            mix(rgba(165), GOLD, close_feel.glow),
            GOLD,
            close_feel.glow,
        );
        if close_feel.clicked {
            self.dismiss_modal();
            return;
        }
        c.hairline_h(cx + 14., cy + 72., cw - 28., 40);

        let items = [
            (0u8, "Play Next", "btn_audio_next_track_normal", false),
            (1, "Add to Play Queue", "btn_listsort_handle_normal", false),
            (4, "Send to nearby Walkman", "__connect__", false),
            (
                2,
                "Rename playlist",
                "btn_music_library_filter_playlists_normal",
                false,
            ),
            (
                3,
                "Delete playlist",
                "btn_audio_play_popup_close_normal",
                true,
            ),
        ];
        let mut chosen = None;
        for (i, (code, label, icon, danger)) in items.into_iter().enumerate() {
            let ry = cy + 78. + i as f32 * row_h;
            if danger {
                c.hairline_h(cx + 16., ry, cw - 32., 30);
            }
            let feel = c.feel(
                Id::new(("pl-menu-act", code)),
                cx + 8.,
                ry,
                cw - 16.,
                row_h,
                GOLD,
            );
            c.surface_glow(cx + 8., ry + row_h * 0.5, cw - 16., row_h, feel, false, GOLD);
            let ink = if danger {
                mix(Color32::from_rgb(240, 146, 136), WHITE, feel.glow * 0.3)
            } else {
                mix(Color32::from_gray(236), GOLD, feel.glow * 0.85)
            };
            if icon == "__connect__" {
                self.draw_connect_icon(c, cx + 30., ry + row_h * 0.5, ink, feel.glow, false);
            } else {
                self.glow_icon(c, icon, cx + 30., ry + row_h * 0.5, 20., 20., ink, GOLD, feel.glow);
            }
            c.weight("SST Medium").glow_label(
                cx + 54. + feel.hover * 1.5,
                ry + row_h * 0.5,
                cw - 70.,
                13.8,
                ink,
                GOLD,
                feel.glow * 0.85,
                label,
                false,
            );
            if feel.clicked {
                chosen = Some(code);
            }
        }

        if let Some(code) = chosen {
            match code {
                0 => {
                    self.dismiss_modal();
                    let ids = self.resolve_playlist_ids(list_idx);
                    if ids.is_empty() {
                        self.notice("Playlist is empty");
                    } else {
                        for id in ids.into_iter().rev() {
                            self.q = self.queue.update(&json!({"op":"playNext","id":id}));
                        }
                        self.sync_bg_deck();
                        self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                        self.notice(format!("Playing {name} next"));
                    }
                }
                1 => {
                    self.dismiss_modal();
                    let ids = self.resolve_playlist_ids(list_idx);
                    if ids.is_empty() {
                        self.notice("Playlist is empty");
                    } else {
                        for id in ids {
                            self.q = self.queue.update(&json!({"op":"append","id":id}));
                        }
                        self.sync_bg_deck();
                        self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                        self.notice(format!("Added {name} to queue"));
                    }
                }
                2 => {
                    self.open_playlist_dialog(PlaylistDialog::Rename {
                        idx: list_idx,
                        name,
                    });
                }
                3 => {
                    self.dismiss_modal();
                    let removed = self.shell.lists.remove(list_idx).0;
                    self.shell.counts = None;
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.save();
                    self.notice(format!("Deleted {removed}"));
                }
                4 => {
                    self.dismiss_modal();
                    let ids = self.resolve_playlist_ids(list_idx);
                    self.start_connect_send_tracks(ids, name);
                }
                _ => self.dismiss_modal(),
            }
        } else if c.clicked && !card.contains(c.at(c.pointer.x, c.pointer.y)) {
            self.dismiss_modal();
        }
    }

    fn render_update_modal(&mut self, c: &Canvas) {
        let state = self.shell.update_status.clone();
        let info_opt = self.shell.update_info.clone();
        let pulsing = matches!(
            state,
            crate::updater::UpdateState::Downloading { .. }
                | crate::updater::UpdateState::Installing
        );

        let cw = 328.;
        let ch = if pulsing { 366. } else { 398. };
        let cx = (360. - cw) * 0.5;
        let cy = ((c.h - ch) * 0.5).max(16.);
        let card = Self::draw_modal_card(c, cx, cy, cw, ch);

        if pulsing {
            // Installer-style Obsidian Golden Sound-Pulse Stage!
            let mut stage = c.clone();
            stage.p = c.p.with_clip_rect(card);
            stage.bloom = stage.p.clone();
            stage.fill(cx, cy, cw, ch, 18., Color32::from_rgb(10, 11, 15));

            let t = self.shell.update_pulse_t;
            let logo_center = stage.at(cx + cw * 0.5, cy + 148.);
            let far = 190. * stage.s;
            let pitch = 11.5 * stage.s;
            let cycle = 1.24f32;
            let dur = 1.16f32;
            let local = t % cycle;
            if local < dur {
                let age = local / dur;
                let wave_r = far * (1. - (1. - age).powi(3));
                let echo_r = (wave_r - far * 0.18).max(0.);
                let decay = (1. - ease((age - 0.20) / 0.80)) * ease(age * 8.5);
                let crest_w = (pitch * 3.1).max(far * 0.11);
                let mut halos = epaint::Mesh::with_texture(stage.fx);
                let mut discs = epaint::Mesh::with_texture(stage.fx);
                let cols = ((cw * stage.s) / pitch) as i32 + 2;
                let rows = ((ch * stage.s) / pitch) as i32 + 2;
                let x0 = card.left();
                let y0 = card.top();
                for gy in 0..rows {
                    for gx in 0..cols {
                        let pt = pos2(x0 + (gx as f32 + 0.5) * pitch, y0 + (gy as f32 + 0.5) * pitch);
                        let dist = (pt - logo_center).length();
                        let m1 = (1. - (dist - wave_r).abs() / crest_w).clamp(0., 1.);
                        let m2 = (1. - (dist - echo_r).abs() / (crest_w * 0.82)).clamp(0., 1.) * 0.45;
                        let energy = (m1 * m1 + m2 * m2).min(1.) * decay;
                        if energy < 0.02 {
                            continue;
                        }
                        let dr = (1.2 + 2.8 * energy) * stage.s;
                        sprite_glow(
                            &mut halos,
                            pt,
                            dr * 3.6,
                            dr * 3.6,
                            add_glow(GOLD, 0.36 * energy),
                        );
                        sprite_disc(
                            &mut discs,
                            pt,
                            dr,
                            mix(GOLD, WHITE, 0.32 * energy).gamma_multiply((0.24 + 0.76 * energy).min(1.)),
                        );
                    }
                }
                stage.p.add(halos);
                stage.p.add(discs);
            }

            // Pure containerless luminous gold Walkman W. emblem (matches Walkman-Setup installer!)
            let [tw, th] = self.shell.header.size();
            let mw = 104.;
            let mh = mw * th as f32 / tw.max(1) as f32;
            stage.ambient_ellipse(logo_center, 112. * stage.s, 72. * stage.s, GOLD, 0.28);
            stage.sprite(&self.shell.header, cx + cw * 0.5, cy + 148., mw, mh, WHITE);

            let (headline, detail, frac) = match &state {
                crate::updater::UpdateState::Downloading { downloaded, total } => {
                    let pct = if *total > 0 {
                        (*downloaded as f32 / *total as f32).clamp(0.0, 1.0)
                    } else {
                        ((t * 0.35).sin() * 0.5 + 0.5) * 0.85
                    };
                    let mb_done = *downloaded as f64 / 1_048_576.0;
                    let sub = if *total > 0 {
                        let mb_tot = *total as f64 / 1_048_576.0;
                        format!("{:.1} / {:.1} MB  ·  {:.0}%", mb_done, mb_tot, pct * 100.0)
                    } else {
                        format!("{:.1} MB downloaded…", mb_done)
                    };
                    let tag = info_opt
                        .as_ref()
                        .map(|i| i.tag.as_str())
                        .unwrap_or("latest");
                    (format!("Updating to Walkman {tag}"), sub, pct)
                }
                crate::updater::UpdateState::Installing => (
                    if cfg!(target_os = "android") {
                        "Ready to install".into()
                    } else {
                        "Launching Walkman updater…".into()
                    },
                    if cfg!(target_os = "android") {
                        "Confirm update in Android installer prompt".into()
                    } else {
                        "Walkman will relaunch automatically".into()
                    },
                    1.0,
                ),
                _ => ("Updating Walkman…".into(), String::new(), 0.0),
            };

            stage.weight("SST Bold").text(
                cx + cw * 0.5,
                cy + 252.,
                15.5,
                WHITE,
                &headline,
            );
            stage.text(cx + cw * 0.5, cy + 275., 12., GOLD, &detail);

            // Razor-thin champagne gold progress bar with luminous tip
            let bar_x = cx + 28.;
            let bar_w = cw - 56.;
            let bar_y = cy + 306.;
            stage.fill(bar_x, bar_y, bar_w, 4.0, 2.0, rgba(38));
            let fill_w = (bar_w * frac).max(8.);
            stage.fill(bar_x, bar_y, fill_w, 4.0, 2.0, GOLD);
            stage.ambient_glow(
                stage.at(bar_x + fill_w, bar_y + 2.),
                16. * stage.s,
                GOLD,
                0.38,
            );

            // Subtle gold border rim
            c.p.rect_stroke(
                card,
                18. * c.s,
                Stroke::new(1.1 * c.s, GOLD.gamma_multiply(0.45)),
                StrokeKind::Inside,
            );
            if matches!(state, crate::updater::UpdateState::Installing)
                && cfg!(target_os = "android")
                && self.pill(c, cx + cw * 0.5 - 58., cy + 322., 116., 32., "Done")
            {
                self.dismiss_modal();
            }
            return;
        }

        // Standard Walkman Update Available / Failed Modal
        let mut head_clip = c.clone();
        head_clip.p = c.p.with_clip_rect(card);
        head_clip.bloom = head_clip.p.clone();
        head_clip.ambient_ellipse(
            c.at(cx + cw * 0.5, cy + 52.),
            118. * c.s,
            52. * c.s,
            GOLD,
            0.16,
        );

        let [tw, th] = self.shell.header.size();
        let mw = 64.;
        let mh = mw * th as f32 / tw.max(1) as f32;
        c.sprite(&self.shell.header, cx + cw * 0.5, cy + 52., mw, mh, WHITE);

        let close_feel = c.feel(
            Id::new("upd-modal-close"),
            cx + cw - 38.,
            cy + 8.,
            30.,
            30.,
            GOLD,
        );
        self.glow_icon(
            c,
            "btn_audio_play_popup_close_normal",
            cx + cw - 23.,
            cy + 23.,
            20.,
            20.,
            mix(rgba(165), GOLD, close_feel.glow),
            GOLD,
            close_feel.glow,
        );
        if close_feel.clicked {
            self.dismiss_modal();
            return;
        }

        let (title_txt, badge_txt, body_txt, cta_txt) = match &state {
            crate::updater::UpdateState::Failed(err) => (
                "Update paused".to_owned(),
                format!("Walkman v{}", crate::updater::APP_VERSION),
                err.clone(),
                "Retry update",
            ),
            _ => {
                let tag = info_opt
                    .as_ref()
                    .map(|i| i.tag.as_str())
                    .unwrap_or("v1.0.0");
                let notes = info_opt
                    .as_ref()
                    .map(|i| i.notes.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("A new OpenWalkman release is ready to install.");
                (
                    "Update available".to_owned(),
                    format!("v{}   →   {}", crate::updater::APP_VERSION, tag),
                    notes.to_owned(),
                    "Update now",
                )
            }
        };

        c.weight("SST Bold")
            .text(cx + cw * 0.5, cy + 94., 18., WHITE, &title_txt);

        // Gold version transition pill
        c.fill(
            cx + cw * 0.5 - 82.,
            cy + 111.,
            164.,
            24.,
            12.,
            Color32::from_rgba_unmultiplied(245, 206, 121, 26),
        );
        c.p.rect_stroke(
            c.rect(cx + cw * 0.5 - 82., cy + 111., 164., 24.),
            12. * c.s,
            Stroke::new(0.85 * c.s, GOLD.gamma_multiply(0.55)),
            StrokeKind::Inside,
        );
        c.weight("SST Bold")
            .text(cx + cw * 0.5, cy + 123., 11.5, GOLD, &badge_txt);

        // Scrollable release highlights inside a recessed obsidian frame
        let note_x = cx + 18.;
        let note_y = cy + 146.;
        let note_w = cw - 36.;
        let note_h = 166.;
        c.fill(note_x, note_y, note_w, note_h, 12., Color32::from_rgb(12, 13, 17));
        c.p.rect_stroke(
            c.rect(note_x, note_y, note_w, note_h),
            12. * c.s,
            Stroke::new(0.75 * c.s, rgba(30)),
            StrokeKind::Inside,
        );
        let galley = c.p.layout(
            body_txt,
            FontId::proportional(12.2 * c.s),
            rgba(212),
            (note_w - 26.) * c.s,
        );
        let text_h = galley.size().y / c.s;
        let max_scroll = (text_h + 18. - note_h).max(0.0);
        let note_scroll = self.shell.scroll_dev.step(
            c.p.ctx(),
            c.inside(note_x, note_y, note_w, note_h),
            c.held,
            c.s,
            max_scroll,
            self.time,
        );
        let note_clip = c.rect(note_x + 4., note_y + 4., note_w - 8., note_h - 8.);
        c.p.with_clip_rect(note_clip)
            .galley(c.at(note_x + 12., note_y + 9. - note_scroll), galley, WHITE);
        // Subtle top/bottom fade cues + slim gold scrollbar when notes exceed the frame height
        if max_scroll > 1.0 {
            let track_x = note_x + note_w - 6.5;
            let track_y = note_y + 10.;
            let track_h = note_h - 20.;
            c.fill(track_x, track_y, 2.5, track_h, 1.25, rgba(28));
            let thumb_h = (track_h * (note_h / (text_h + 18.))).clamp(22., track_h);
            let thumb_y = track_y + (track_h - thumb_h) * (note_scroll / max_scroll);
            c.fill(track_x, thumb_y, 2.5, thumb_h, 1.25, GOLD.gamma_multiply(0.78));
            if note_scroll > 3.0 {
                c.fill(
                    note_x + 2.,
                    note_y + 2.,
                    note_w - 12.,
                    12.,
                    4.,
                    Color32::from_rgba_unmultiplied(12, 13, 17, 170),
                );
            }
            if note_scroll < max_scroll - 3.0 {
                c.fill(
                    note_x + 2.,
                    note_y + note_h - 14.,
                    note_w - 12.,
                    12.,
                    4.,
                    Color32::from_rgba_unmultiplied(12, 13, 17, 190),
                );
            }
        }

        c.hairline_h(cx + 18., cy + 324., cw - 36., 34);

        let btn_y = cy + 340.;
        let half = (cw - 48.) * 0.5;
        let later = self.pill(c, cx + 18., btn_y, half, 40., "Later");

        let upd_feel = c.feel(
            Id::new("upd-modal-go"),
            cx + 30. + half,
            btn_y,
            half,
            40.,
            GOLD,
        );
        if upd_feel.glow > 0.01 {
            c.ambient_ellipse(
                c.at(cx + 30. + half * 1.5, btn_y + 20.),
                (half * 0.58) * c.s,
                26. * c.s,
                GOLD,
                0.22 * upd_feel.glow,
            );
        }
        c.fill(
            cx + 30. + half,
            btn_y,
            half,
            40.,
            20.,
            mix(GOLD, WHITE, 0.16 * upd_feel.hover + 0.14 * upd_feel.impact),
        );
        c.weight("SST Bold").text(
            cx + 30. + half * 1.5,
            btn_y + 20.,
            13.8,
            Color32::from_rgb(24, 19, 10),
            cta_txt,
        );

        if later || (c.clicked && !card.contains(c.at(c.pointer.x, c.pointer.y))) {
            self.dismiss_modal();
        } else if upd_feel.clicked {
            self.start_update_download();
        }
    }

    fn render_sort_modal(&mut self, c: &Canvas, page: Page) {
        let modes = SortMode::for_page(page, self.shell.group.0);
        let filters = AudioFilter::for_page(page);
        let eff_sort = self.shell.sort.effective(page, self.shell.group.0);
        let eff_filter = self.shell.audio_filter.effective(page);

        let cw = 324.;
        let row_h = 38.;
        let filter_rows = filters.len().div_ceil(3);
        let ch = 66. + 22. + modes.len() as f32 * row_h + 18. + 24. + filter_rows as f32 * 36. + 54.;
        let cx = (360. - cw) * 0.5;
        let cy = ((c.h - ch) * 0.5).max(16.);
        let card = Self::draw_modal_card(c, cx, cy, cw, ch);

        c.weight("SST Bold")
            .label(cx + 18., cy + 28., cw - 110., 15.5, WHITE, "Sort & Filter", false);
        // Quick direction toggle pill in top header
        let dir_lbl = if self.shell.sort_desc { "Desc ↓" } else { "Asc ↑" };
        let dir_feel = c.feel(
            Id::new("sort-dir-toggle"),
            cx + cw - 114.,
            cy + 14.,
            68.,
            26.,
            GOLD,
        );
        c.fill(
            cx + cw - 114.,
            cy + 14.,
            68.,
            26.,
            13.,
            mix(rgba(24), Color32::from_rgb(40, 33, 20), dir_feel.hover * 0.7),
        );
        c.p.rect_stroke(
            c.rect(cx + cw - 114., cy + 14., 68., 26.),
            13. * c.s,
            Stroke::new(0.8 * c.s, mix(rgba(48), GOLD, dir_feel.glow * 0.8 + 0.2)),
            StrokeKind::Inside,
        );
        c.weight("SST Medium")
            .text(cx + cw - 80., cy + 27., 11.4, GOLD, dir_lbl);
        if dir_feel.clicked {
            self.shell.sort_desc = !self.shell.sort_desc;
            self.scroll = 0.;
            self.shell.scroll_main.reset();
        }

        let close_feel = c.feel(
            Id::new("sort-modal-close"),
            cx + cw - 38.,
            cy + 12.,
            30.,
            30.,
            GOLD,
        );
        self.glow_icon(
            c,
            "btn_audio_play_popup_close_normal",
            cx + cw - 23.,
            cy + 27.,
            19.,
            19.,
            mix(rgba(165), GOLD, close_feel.glow),
            GOLD,
            close_feel.glow,
        );
        if close_feel.clicked {
            self.dismiss_modal();
            return;
        }
        c.hairline_h(cx + 16., cy + 52., cw - 32., 34);

        let mut y = cy + 66.;
        c.weight("SST Bold")
            .label(cx + 18., y, cw - 36., 10.5, GOLD, "SORT BY", false);
        y += 14.;

        for (i, &mode) in modes.iter().enumerate() {
            let selected = mode == eff_sort;
            let ry = y + i as f32 * row_h;
            let feel = c.feel(
                Id::new(("sort-opt", i)),
                cx + 10.,
                ry,
                cw - 20.,
                row_h,
                GOLD,
            );
            c.surface_glow(cx + 10., ry + row_h * 0.5, cw - 20., row_h, feel, selected, GOLD);
            c.weight(if selected { "SST Bold" } else { "SST Medium" })
                .glow_label(
                    cx + 22. + feel.hover * 1.5,
                    ry + row_h * 0.5,
                    cw - 92.,
                    13.4,
                    if selected {
                        mix(GOLD, WHITE, feel.glow * 0.25)
                    } else {
                        mix(WHITE, GOLD, feel.glow * 0.78)
                    },
                    GOLD,
                    feel.glow.max(if selected { 0.25 } else { 0. }),
                    mode.label(page),
                    false,
                );
            if selected {
                let badge = if self.shell.sort_desc { "↓" } else { "↑" };
                c.weight("SST Bold")
                    .text(cx + cw - 28., ry + row_h * 0.5, 13.5, GOLD, badge);
            }
            if feel.clicked {
                if selected {
                    self.shell.sort_desc = !self.shell.sort_desc;
                } else {
                    self.shell.sort = mode;
                    self.shell.sort_desc = mode.default_desc();
                }
                self.scroll = 0.;
                self.shell.scroll_main.reset();
            }
        }
        y += modes.len() as f32 * row_h + 12.;
        c.hairline_h(cx + 16., y, cw - 32., 28);
        y += 16.;

        c.weight("SST Bold")
            .label(cx + 18., y, cw - 36., 10.5, GOLD, "AUDIO FILTER", false);
        y += 14.;

        let chip_w = (cw - 36. - 12.) / 3.;
        for (i, &flt) in filters.iter().enumerate() {
            let col = i % 3;
            let row = i / 3;
            let fx = cx + 18. + col as f32 * (chip_w + 6.);
            let fy = y + row as f32 * 36.;
            let sel = flt == eff_filter;
            let feel = c.feel(Id::new(("filter-chip", i)), fx, fy, chip_w, 29., GOLD);
            let a = c
                .p
                .ctx()
                .animate_bool_with_time(Id::new(("filter-chip-on", i)), sel, 0.16);
            c.fill(fx, fy, chip_w, 29., 14.5, mix(rgba(22), GOLD, a));
            if !sel {
                c.p.rect_stroke(
                    c.rect(fx, fy, chip_w, 29.),
                    14.5 * c.s,
                    Stroke::new(0.75 * c.s, mix(rgba(38), GOLD, feel.glow * 0.6)),
                    StrokeKind::Inside,
                );
            }
            c.weight("SST Medium").glow_text(
                fx + chip_w * 0.5,
                fy + 14.5,
                11.6,
                if sel {
                    Color32::from_rgb(20, 16, 10)
                } else {
                    mix(WHITE, GOLD, feel.glow * 0.72)
                },
                GOLD,
                if sel { 0. } else { feel.glow },
                flt.label(),
            );
            if feel.clicked {
                self.shell.audio_filter = flt;
                self.scroll = 0.;
                self.shell.scroll_main.reset();
            }
        }

        let btn_y = cy + ch - 48.;
        let bw = (cw - 48.) * 0.5;
        if self.pill(c, cx + 18., btn_y, bw, 34., "Reset") {
            let def = SortMode::for_page(page, self.shell.group.0)[0];
            self.shell.sort = def;
            self.shell.sort_desc = def.default_desc();
            self.shell.audio_filter = AudioFilter::All;
            self.scroll = 0.;
            self.shell.scroll_main.reset();
        }
        let done_x = cx + 30. + bw;
        let df = c.feel(Id::new("sort-modal-done"), done_x, btn_y, bw, 34., GOLD);
        c.fill(done_x, btn_y, bw, 34., 17., mix(GOLD, WHITE, df.hover * 0.15));
        c.weight("SST Bold").text(
            done_x + bw * 0.5,
            btn_y + 17.,
            13.,
            Color32::from_rgb(22, 17, 10),
            "Done",
        );
        if df.clicked || (c.clicked && !card.contains(c.at(c.pointer.x, c.pointer.y))) {
            self.dismiss_modal();
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn render_quit_modal(&mut self, c: &Canvas) {
        let cw = 296.;
        let ch = 126.;
        let cx = (360. - cw) * 0.5;
        let cy = ((c.h - ch) * 0.5).max(20.);
        let card = Self::draw_modal_card(c, cx, cy, cw, ch);

        c.weight("SST Bold")
            .text(cx + cw * 0.5, cy + 36., 16.5, WHITE, "Quit Walkman?");

        let btn_y = cy + 68.;
        let half = (cw - 48.) * 0.5;
        let cancel = self.pill(c, cx + 18., btn_y, half, 40., "Cancel");

        let qx = cx + 30. + half;
        let qf = c.feel(Id::new("quit-modal-ok"), qx, btn_y, half, 40., GOLD);
        if qf.glow > 0.01 {
            c.ambient_ellipse(
                c.at(qx + half * 0.5, btn_y + 20.),
                (half * 0.58) * c.s,
                24. * c.s,
                GOLD,
                0.22 * qf.glow,
            );
        }
        c.fill(
            qx,
            btn_y,
            half,
            40.,
            20.,
            mix(GOLD, WHITE, 0.16 * qf.hover + 0.14 * qf.impact),
        );
        c.weight("SST Bold").text(
            qx + half * 0.5,
            btn_y + 20.,
            13.8,
            Color32::from_rgb(24, 19, 10),
            "Quit",
        );

        let enter_confirm = !self.shell.modal_closing && c.p.ctx().input(|i| i.key_pressed(Key::Enter));
        if qf.clicked || enter_confirm {
            self.begin_quit_outro();
        } else if cancel || (c.clicked && !card.contains(c.at(c.pointer.x, c.pointer.y))) {
            self.dismiss_modal();
        }
    }
}
