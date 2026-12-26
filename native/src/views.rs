use super::*;
impl App {
    pub(super) fn choose_output(&mut self, c: &Canvas) {
        let t = self.song();
        let dsd = t.bits() == 1;
        let allow_exclusive = cfg!(windows)
            && matches!(t.bits(), 16 | 24)
            && !self.opts.exclusive
            && self.can_exclusive();
        let tex = self.lib.cover(c.p.ctx(), &self.song().cover.clone()).0;
        let y = (c.h - 550.) * 0.45 + 64.;
        c.art(&tex, 180., y + 51., 102., 9.);
        c.label(
            12.,
            y + 127.,
            336.,
            19.,
            WHITE,
            self.song().text("title"),
            true,
        );
        c.text(180., y + 152., 13., GOLD, &self.song().label());
        let why = if dsd {
            "This DSD track plays natively on DSD-capable DACs (ASIO / DoP / USB Bit-Perfect), or via Near-DSD DXD PCM otherwise."
        } else if self.opts.exclusive {
            "The device could not open this format in exclusive mode. Playback is paused."
        } else {
            "The shared output can't match this source. Playback is paused to preserve quality."
        };
        let note = |text: &str, top: f32| {
            let galley = c.p.layout(
                text.into(),
                FontId::proportional(14. * c.s),
                rgba(212),
                295. * c.s,
            );
            c.p.galley(c.at(32., top), galley, WHITE);
        };
        note(why, y + 181.);
        if allow_exclusive {
            note(
                "Exclusive mode may bypass system volume. Lower your amplifier first.",
                y + 244.,
            );
            if self.pill(c, 23., y + 303., 314., 44., "Play with WASAPI exclusive") {
                self.opts.exclusive = true;
                self.opts.equalize = false;
                self.opts.strict = true;
                self.goto(Now);
                self.start();
            }
        }
        let top = if allow_exclusive { y + 359. } else { y + 256. };
        if self.pill(
            c,
            23.,
            top,
            314.,
            44.,
            if dsd {
                "Convert to PCM for this session"
            } else {
                "Allow shared conversion this session"
            },
        ) {
            self.opts.exclusive = false;
            self.opts.strict = false;
            self.allow_session = true;
            self.goto(Now);
            self.start();
        }
        if self.pill(c, 90., top + 59., 180., 39., "Keep paused") {
            self.goto(Now);
        }
    }
    pub(super) fn sound(&mut self, c: &Canvas) {
        // Unified Sound Hub: fluid animated segmented sub-tabs (Equalizer | Adjustment | Device).
        let tab_y = 60.;
        let tab_w = 332. / 3.;
        for (i, label) in ["Equalizer", "Adjustment", "Device"].into_iter().enumerate() {
            let x = 14. + tab_w * i as f32;
            let on = self.shell.sound_tab == i;
            let feel = c.feel(Id::new(("sound-tab", i)), x, tab_y, tab_w, 32., GOLD);
            if on {
                let focus = c.p.ctx().animate_value_with_time(
                    Id::new("sound-tab-x"),
                    x + tab_w * 0.5,
                    0.24,
                );
                c.glow_fill_pill(focus - 14., tab_y + 30., 28., 1.8, 0.9, GOLD, 0.65);
                c.fill(focus - 14., tab_y + 30., 28., 1.8, 0.9, GOLD);
            } else if feel.glow > 0.01 {
                c.surface_glow(x, tab_y + 16., tab_w, 32., feel, false, GOLD);
            }
            let glow = feel.glow.max(if on { 0.36 } else { 0. });
            c.weight("SST Medium").glow_text(
                x + tab_w * 0.5,
                tab_y + 16.,
                13.2,
                if on {
                    mix(GOLD, WHITE, feel.glow * 0.25)
                } else {
                    mix(DIM, GOLD, feel.glow * 0.85)
                },
                GOLD,
                glow,
                label,
            );
            if feel.clicked && !on {
                self.shell.preset_modal = false;
                self.shell.preset_detail = None;
                self.shell.preset_renaming = None;
                self.open_sound(i);
            }
        }
        c.hairline_h(16., tab_y + 34., 328., 22);

        let t = ((self.time - self.shell.sound_tab_at) / 0.26).clamp(0., 1.) as f32;
        let u = ease(t);
        let mut body = c.shift(self.shell.sound_tab_dir * (1. - u) * 14., 0.);
        body.fade(u);
        if self.shell.preset_modal && self.shell.sound_tab != 2 {
            self.saved_presets_sheet(&body, 98.);
        } else {
            match self.shell.sound_tab {
                1 => self.effects_body(&body, 98.),
                2 => self.headphones_body(&body, 98.),
                _ => self.sound_equalizer(&body, 98.),
            }
        }
        self.mini(c);
    }
    pub(super) fn sound_master_bar(&mut self, c: &Canvas, y: f32) {
        let direct = !self.opts.equalize;
        let dir_feel = c.feel(Id::new("sa-direct-pill"), 14., y, 226., 36., GOLD);
        let dir_t =
            c.p.ctx()
                .animate_bool_with_time(Id::new("sa-direct-anim"), direct, 0.22);
        c.fill(
            14.,
            y,
            226.,
            36.,
            18.,
            mix(rgba(16), Color32::from_rgb(36, 30, 18), dir_t),
        );
        c.p.rect_stroke(
            c.rect(14., y, 226., 36.),
            18. * c.s,
            Stroke::new(
                0.85 * c.s,
                mix(rgba(34), GOLD, (dir_t * 0.72).max(dir_feel.glow * 0.45)),
            ),
            StrokeKind::Inside,
        );
        c.weight("SST Medium").glow_label(
            28.,
            y + 18.,
            144.,
            13.2,
            mix(WHITE, GOLD, dir_t * 0.85),
            GOLD,
            dir_feel.glow.max(dir_t * 0.28),
            "Direct Source",
            false,
        );
        // Compact integrated switch inside the Direct Source bar
        c.fill(
            186.,
            y + 8.,
            40.,
            20.,
            10.,
            mix(Color32::from_gray(64), GOLD, dir_t),
        );
        c.circle(196. + 20. * dir_t, y + 18., 7.4, WHITE);
        if dir_feel.clicked {
            self.use_dsp(!self.opts.equalize);
        }

        // Saved sound settings button (Walkman preset icon + Presets label)
        let saved_count = self
            .shell
            .saved_presets
            .iter()
            .filter(|s| s.is_some())
            .count();
        let pre_feel = c.feel(Id::new("sa-presets-btn"), 248., y, 98., 36., GOLD);
        c.fill(
            248.,
            y,
            98.,
            36.,
            18.,
            mix(rgba(16), rgba(28), pre_feel.hover * 0.6),
        );
        c.p.rect_stroke(
            c.rect(248., y, 98., 36.),
            18. * c.s,
            Stroke::new(0.8 * c.s, mix(rgba(34), GOLD, pre_feel.glow * 0.5)),
            StrokeKind::Inside,
        );
        self.icon(
            c,
            "ic_se_setting_saved_sound_settings",
            266.,
            y + 18.,
            17.,
            17.,
            mix(WHITE, GOLD, pre_feel.glow * 0.65),
        );
        let pre_lbl = if saved_count > 0 {
            format!("Saved ({saved_count})")
        } else {
            "Presets".into()
        };
        c.weight("SST Medium").glow_label(
            280.,
            y + 18.,
            62.,
            12.2,
            mix(WHITE, GOLD, pre_feel.glow * 0.7),
            GOLD,
            pre_feel.glow,
            &pre_lbl,
            false,
        );
        if pre_feel.clicked {
            self.shell.preset_modal = true;
            self.shell.preset_detail = None;
            self.shell.preset_renaming = None;
            self.scroll = 0.;
            self.shell.scroll_main.reset();
        }
    }
    fn sound_equalizer(&mut self, c: &Canvas, top_y: f32) {
        let bottom = c.h - if self.shell.wide { 10. } else { 75. };
        let h = (bottom - top_y).max(160.);
        let content_h = if cfg!(windows) { 526. } else { 490. };
        let max_scroll = (content_h - h).max(0.);
        self.shell.scroll_main.offset = self.scroll;
        self.scroll = self.shell.scroll_main.step(
            c.p.ctx(),
            c.inside(0., top_y, 360., h) && !self.drag_scroll,
            c.held && !self.drag_scroll,
            c.s,
            max_scroll,
            self.time,
        );
        let mut sc = c.shift(0., top_y - self.scroll);
        sc.p = c.p.with_clip_rect(Rect::from_min_max(
            pos2(c.pane.left(), c.at(0., top_y).y),
            pos2(c.pane.right(), c.at(0., bottom).y),
        ));
        sc.clicked &= c.inside(0., top_y, 360., h);
        let b = &sc;

        let mut y = 8.;
        self.sound_master_bar(b, y);
        y += 46.;

        let locked_msg = if !self.opts.equalize {
            Some("Direct Source is on  ·  Tap here to unlock Equalizer")
        } else if self.opts.fx.dsd_remastering {
            Some("DSD Remastering is on  ·  Tap to switch to Equalizer")
        } else if self.opts.fx.clear_audio_plus {
            Some("ClearAudio+ is on  ·  Tap to switch to Equalizer")
        } else {
            None
        };
        if let Some(msg) = locked_msg {
            let lf = b.feel(Id::new("eq-unlock"), 14., y, 332., 30., GOLD);
            b.fill(14., y, 332., 30., 12., Color32::from_rgb(28, 24, 15));
            b.p.rect_stroke(
                b.rect(14., y, 332., 30.),
                12. * b.s,
                Stroke::new(0.75 * b.s, GOLD.gamma_multiply(0.55)),
                StrokeKind::Inside,
            );
            b.glow_text(180., y + 15., 11.4, GOLD, GOLD, lf.glow, msg);
            if lf.clicked {
                self.opts.fx.clear_audio_plus = false;
                self.opts.fx.dsd_remastering = false;
                self.opts.fx.eq_on = true;
                self.use_dsp(true);
            }
            y += 38.;
        }

        // Authentic Sony Walkman 8-preset selector grid (Off/Flat, Bright, Excited, Mellow, Relaxed, Vocal, Custom 1, Custom 2)
        let active_eq = self.opts.equalize
            && !self.opts.fx.clear_audio_plus
            && !self.opts.fx.dsd_remastering;
        for (i, preset) in crate::dsp::EqPreset::ALL.into_iter().enumerate() {
            let col = i % 4;
            let row = i / 4;
            let px = 14. + col as f32 * 84.5;
            let py = y + row as f32 * 36.;
            let selected = active_eq && self.shell.eq_preset == preset;
            let feel = b.feel(Id::new(("eq-preset-grid", i)), px, py, 78.5, 30., GOLD);
            let a = b
                .p
                .ctx()
                .animate_bool_with_time(Id::new(("eq-preset-on", i)), selected, 0.18);
            if selected || feel.glow > 0.02 {
                b.glow_fill_pill(
                    px,
                    py,
                    78.5,
                    30.,
                    15.,
                    GOLD,
                    0.52 * feel.glow.max(a * 0.62),
                );
            }
            b.fill(
                px,
                py,
                78.5,
                30.,
                15.,
                mix(rgba(22), GOLD, a),
            );
            b.weight("SST Medium").glow_text(
                px + 39.2,
                py + 15.,
                11.6,
                if selected {
                    Color32::from_rgb(20, 16, 10)
                } else {
                    mix(WHITE, GOLD, feel.glow * 0.75)
                },
                GOLD,
                if selected { 0. } else { feel.glow },
                preset.label(),
            );
            if feel.clicked {
                self.select_eq_preset(preset);
            }
        }
        y += 78.;

        // Framed 10-band Walkman Graphic Equalizer Stage
        let card_h = 204.;
        b.fill(12., y, 336., card_h, 18., rgba(12));
        b.p.rect_stroke(
            b.rect(12., y, 336., card_h),
            18. * b.s,
            Stroke::new(0.8 * b.s, rgba(28)),
            StrokeKind::Inside,
        );
        let stage_top = y + 26.;
        let stage_h = 120.;
        let sel_band = self.shell.eq_selected_band.min(9);

        // Selected band subtle golden column highlight (matching Walkman Equalizer.onDraw)
        let sel_x = 30. + 33.3 * sel_band as f32;
        b.fill(
            sel_x - 14.,
            stage_top - 16.,
            28.,
            stage_h + 38.,
            8.,
            GOLD.gamma_multiply(if active_eq { 0.10 } else { 0.04 }),
        );

        // Subtle horizontal dB reference lines (+10, +5, 0, -5, -10)
        for step in 0..=4 {
            let gy = stage_top + step as f32 * stage_h * 0.25;
            b.fill(
                20.,
                gy,
                320.,
                if step == 2 { 0.9 } else { 0.5 },
                0.,
                rgba(if step == 2 { 64 } else { 26 }),
            );
        }

        // Smooth golden response curve connecting the 10 band faders
        let mut pts = Vec::with_capacity(10);
        for i in 0..10 {
            let x = 30. + 33.3 * i as f32;
            let val = self.opts.bands[i];
            let ky = stage_top + (10. - val) * stage_h / 20.;
            pts.push(b.at(x, ky));
        }
        let curve_col = if active_eq && self.opts.fx.eq_on {
            GOLD.gamma_multiply(0.55)
        } else {
            rgba(72)
        };
        for pair in pts.windows(2) {
            b.p.line_segment([pair[0], pair[1]], Stroke::new(1.8 * b.s, curve_col));
        }

        for (i, &hz) in HZ.iter().enumerate() {
            let x = 30. + 33.3 * i as f32;
            let val = self.opts.bands[i];
            let is_sel = i == sel_band;
            let color = if active_eq && self.opts.fx.eq_on {
                GOLD
            } else {
                DIM
            };
            b.text(
                x,
                stage_top - 11.,
                9.0,
                if is_sel { WHITE } else { color },
                &if val > 0. {
                    format!("+{val:.0}")
                } else {
                    format!("{val:.0}")
                },
            );
            // Vertical track spine
            b.fill(x - 1.0, stage_top, 2.0, stage_h, 1.0, rgba(34));
            let y_knob = stage_top + (10. - val) * stage_h / 20.;
            let y_zero = stage_top + stage_h * 0.5;
            if active_eq && self.opts.fx.eq_on && val.abs() > 0.05 {
                let top_bar = y_knob.min(y_zero);
                let h_bar = (y_knob - y_zero).abs();
                b.fill(x - 1.4, top_bar, 2.8, h_bar, 1.4, GOLD.gamma_multiply(0.75));
            }
            let band_feel = b.feel(
                Id::new(("eq-band", i)),
                x - 15.,
                stage_top - 10.,
                30.,
                stage_h + 26.,
                GOLD,
            );
            if band_feel.glow > 0.02 || is_sel {
                b.glow_fill_pill(
                    x - 9.5,
                    y_knob - 2.8,
                    19.,
                    5.6,
                    2.8,
                    GOLD,
                    0.62 * band_feel.glow.max(if is_sel && active_eq { 0.55 } else { 0. }),
                );
            }
            b.fill(
                x - 9.5,
                y_knob - 2.8,
                19.,
                5.6,
                2.8,
                mix(color, WHITE, if is_sel { 0.35 } else { band_feel.glow * 0.3 }),
            );
            b.glow_text(
                x,
                stage_top + stage_h + 15.,
                9.5,
                if is_sel {
                    GOLD
                } else {
                    mix(DIM, GOLD, band_feel.glow * 0.75)
                },
                GOLD,
                band_feel.glow * 0.6,
                &if hz >= 1000 {
                    format!("{}k", hz / 1000)
                } else {
                    hz.to_string()
                },
            );
            if band_feel.clicked {
                self.shell.eq_selected_band = i;
            }
            if b.held && b.inside(x - 15., stage_top - 8., 30., stage_h + 16.) {
                self.shell.eq_selected_band = i;
                let new_db = ((10. - (b.pointer.y - stage_top) * 20. / stage_h) * 2.)
                    .round()
                    .clamp(-20., 20.)
                    / 2.;
                if (val - new_db).abs() > 0.01 {
                    self.set_eq_band(i, new_db);
                }
                self.drag_scroll = true;
            }
        }
        if self.drag_scroll && !b.held {
            self.drag_scroll = false;
        }

        // Walkman Precision Fine Tuner Bar (-0.5 dB / Band Readout / +0.5 dB / Flat)
        let tuner_y = stage_top + stage_h + 29.;
        let cur_hz = HZ[sel_band];
        let cur_db = self.opts.bands[sel_band];
        let hz_txt = if cur_hz >= 1000 {
            format!("{} kHz", cur_hz / 1000)
        } else {
            format!("{cur_hz} Hz")
        };
        let db_txt = if cur_db > 0. {
            format!("+{cur_db:.1} dB")
        } else {
            format!("{cur_db:.1} dB")
        };
        if self.pill(b, 22., tuner_y, 44., 26., "−") {
            self.set_eq_band(sel_band, cur_db - 0.5);
        }
        b.weight("SST Bold").text(
            138.,
            tuner_y + 13.,
            12.4,
            if active_eq && self.opts.fx.eq_on {
                GOLD
            } else {
                WHITE
            },
            &format!("{hz_txt}   ·   {db_txt}"),
        );
        if self.pill(b, 212., tuner_y, 44., 26., "+") {
            self.set_eq_band(sel_band, cur_db + 0.5);
        }
        if self.pill(b, 266., tuner_y, 72., 26., "Flat") {
            self.flatten_eq();
        }
        y += card_h + 14.;

        // Precision Output Toggles & Route Link
        if self.choice(b, y + 18., "Strict rate matching", self.opts.strict) {
            self.allow_session = false;
            self.opts.strict = !self.opts.strict;
            if !self.opts.strict {
                self.opts.exclusive = false;
            } else {
                self.opts.equalize = false;
            }
            self.save();
            self.route.clear();
            if self.is_playing() {
                self.start();
            }
        }
        y += 40.;
        if cfg!(windows) {
            if self.choice(b, y + 18., "WASAPI exclusive", self.opts.exclusive) {
                if !self.opts.exclusive && !self.can_exclusive() {
                    self.notice(
                        "Exclusive mode requires volume 120 and no IEM limit.",
                    );
                } else {
                    self.allow_session = false;
                    self.opts.exclusive = !self.opts.exclusive;
                    if self.opts.exclusive {
                        self.opts.equalize = false;
                        self.opts.strict = true;
                        self.stop_player();
                        self.sync_bg_deck();
                        self.sync_os_media(true);
                        self.notice(
                            "Exclusive output may bypass volume. Lower your amplifier before pressing play.",
                        );
                    }
                    self.save();
                    self.route.clear();
                }
            }
            y += 40.;
        }
        let route_feel = b.feel(Id::new("sound-route"), 15., y + 2., 330., 30., GOLD);
        b.glow_label(
            15.,
            y + 17.,
            330.,
            11.8,
            mix(DIM, GOLD, route_feel.glow * 0.8),
            GOLD,
            route_feel.glow,
            if self.route.is_empty() {
                "Tap here for source and output details"
            } else {
                &self.route
            },
            true,
        );
        if route_feel.clicked {
            self.goto(Info);
        }
    }
    pub(super) fn details(&mut self, c: &Canvas) {
        let target_id = self.shell.info_song.unwrap_or(self.id);
        let song_path = self
            .lib
            .songs
            .get(target_id)
            .map(|s| s.path.clone())
            .unwrap_or_default();
        if self.shell.info_deep.as_ref().map(|(id, _)| *id) != Some(target_id) {
            let deep = if !song_path.as_os_str().is_empty() && song_path.is_file() {
                wm_player::tags::inspect_path(&song_path).unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            self.shell.info_deep = Some((target_id, deep));
        }
        let deep = self
            .shell
            .info_deep
            .as_ref()
            .map(|(_, v)| v.clone())
            .unwrap_or(Value::Null);
        let (t_info, t_path, t_label, t_bits, dur, t_title, t_artist, t_album, cover_path) = {
            let t = self
                .lib
                .songs
                .get(target_id)
                .unwrap_or_else(|| self.song());
            (
                t.info.clone(),
                t.path.clone(),
                t.label().to_owned(),
                t.bits(),
                t.duration(),
                t.text("title").to_owned(),
                t.text("artist").to_owned(),
                t.text("album").to_owned(),
                t.cover.clone(),
            )
        };
        let is_current = target_id == self.id && self.has_session;
        let (cover_tex, cover_cols) = self.lib.cover(c.p.ctx(), &cover_path);
        let cover_dim = cover_tex.size();

        let pick_str = |key: &str| -> Option<String> {
            deep.get(key)
                .and_then(|v| v.as_str())
                .or_else(|| t_info.get(key).and_then(|v| v.as_str()))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let pick_u64 = |key: &str| -> Option<u64> {
            deep.get(key)
                .and_then(|v| v.as_u64())
                .or_else(|| t_info.get(key).and_then(|v| v.as_u64()))
        };

        let title = pick_str("title").unwrap_or(t_title);
        let artist_raw = pick_str("artist").unwrap_or(t_artist);
        let artist = format_artists(&artist_raw);
        let album = pick_str("album").unwrap_or(t_album);
        let hires = t_info["hires"] == true || t_bits == 1;
        let file_size = pick_u64("file_size")
            .or_else(|| std::fs::metadata(&t_path).ok().map(|m| m.len()));
        let bitrate_kbps = pick_u64("bitrate").filter(|&b| b > 0).or_else(|| {
            let sz = file_size?;
            (dur > 0.5).then(|| ((sz as f64 * 8.0) / (dur * 1000.0)).round() as u64)
        });
        let format_size = |bytes: u64| -> String {
            if bytes >= 1_048_576 {
                format!("{:.2} MB ({} bytes)", bytes as f64 / 1_048_576.0, bytes)
            } else if bytes >= 1024 {
                format!("{:.1} KB ({} bytes)", bytes as f64 / 1024.0, bytes)
            } else {
                format!("{bytes} bytes")
            }
        };
        let channels = match pick_u64("channels").unwrap_or(2) {
            1 => "Mono (1 ch)".into(),
            2 => "Stereo (2 ch)".into(),
            n => format!("{n} channels"),
        };
        let render_path = if !is_current {
            "Play track to inspect live output path".into()
        } else if self.route.is_empty() {
            "Paused  ·  Start playback to inspect path".into()
        } else {
            self.route.clone()
        };
        let bt_codec = if self.codec.is_empty() {
            "Not reported".into()
        } else {
            self.codec.clone()
        };

        let mut sections: Vec<(&'static str, Vec<(&'static str, String, bool)>)> = Vec::new();

        // 1. Playback & Signal Path
        let mut sig: Vec<(&'static str, String, bool)> = vec![
            ("Source", t_label.clone(), hires),
            ("Channels", channels, false),
            ("Duration", clock(dur), false),
        ];
        if let Some(kbps) = bitrate_kbps {
            sig.push(("Bitrate", format!("{kbps} kbps"), false));
        }
        let path_gold = is_current
            && (render_path.contains("DSD")
                || render_path.contains("Exclusive")
                || render_path.contains("Direct"));
        sig.push(("Render path", render_path, path_gold));
        sig.push(("Bluetooth codec", bt_codec, !self.codec.is_empty()));
        sections.push(("PLAYBACK & SIGNAL PATH", sig));

        // 2. Track Metadata
        let mut meta: Vec<(&'static str, String, bool)> = vec![
            ("Track", title.clone(), false),
            ("Artist", artist.clone(), false),
        ];
        if let Some(aa) = pick_str("album_artist") {
            let fmt_aa = format_artists(&aa);
            if fmt_aa != artist {
                meta.push(("Album artist", fmt_aa, false));
            }
        }
        meta.push(("Album", album, false));
        let track_disc = match (
            pick_u64("track_number"),
            pick_u64("track_total"),
            pick_u64("disc_number"),
            pick_u64("disc_total"),
        ) {
            (Some(tn), tt, dn, dt) => {
                let mut s = match tt {
                    Some(tot) if tot > 0 => format!("Track {tn:02} / {tot:02}"),
                    _ => format!("Track {tn:02}"),
                };
                if let Some(d) = dn {
                    match dt {
                        Some(dtot) if dtot > 0 => s.push_str(&format!("  ·  Disc {d} / {dtot}")),
                        _ => s.push_str(&format!("  ·  Disc {d}")),
                    }
                }
                Some(s)
            }
            (None, _, Some(d), dt) => Some(match dt {
                Some(dtot) if dtot > 0 => format!("Disc {d} / {dtot}"),
                _ => format!("Disc {d}"),
            }),
            _ => None,
        };
        if let Some(td) = track_disc {
            meta.push(("Track / Disc", td, false));
        }
        if let Some(date) = pick_str("date").or_else(|| pick_u64("year").map(|y| y.to_string())) {
            meta.push(("Release date", date, false));
        }
        if let Some(genre) = pick_str("genre") {
            meta.push(("Genre", genre, false));
        }
        if let Some(comp) = pick_str("composer") {
            meta.push(("Composer", comp, false));
        }
        if let Some(lyr) = pick_str("lyricist") {
            meta.push(("Lyricist", lyr, false));
        }
        if let Some(cond) = pick_str("conductor") {
            meta.push(("Conductor", cond, false));
        }
        if let Some(bpm) = pick_str("bpm") {
            meta.push(("Tempo", format!("{bpm} BPM"), false));
        }
        if let Some(mood) = pick_str("mood") {
            meta.push(("Mood", mood, false));
        }
        if let Some(lang) = pick_str("language") {
            meta.push(("Language", lang, false));
        }
        sections.push(("TRACK METADATA", meta));

        // 3. Production & Technical
        let mut tech: Vec<(&'static str, String, bool)> = Vec::new();
        if let Some(prod) = pick_str("producer") {
            tech.push(("Producer", prod, false));
        }
        if let Some(eng) = pick_str("engineer") {
            tech.push(("Engineer", eng, false));
        }
        if let Some(lbl) = pick_str("label") {
            tech.push(("Label / Publisher", lbl, false));
        }
        if let Some(cat) = pick_str("catalog_number") {
            tech.push(("Catalog #", cat, false));
        }
        if let Some(isrc) = pick_str("isrc") {
            tech.push(("ISRC", isrc, false));
        }
        if let Some(bc) = pick_str("barcode") {
            tech.push(("Barcode", bc, false));
        }
        if let Some(cr) = pick_str("copyright") {
            tech.push(("Copyright", cr, false));
        }
        let rg_parts: Vec<String> = [
            pick_str("rg_track_gain").map(|v| format!("Track {v}")),
            pick_str("rg_track_peak").map(|v| format!("Peak {v}")),
            pick_str("rg_album_gain").map(|v| format!("Album {v}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !rg_parts.is_empty() {
            tech.push(("ReplayGain", rg_parts.join("  ·  "), false));
        }
        if let Some(dr) = pick_str("dynamic_range") {
            tech.push(("Dynamic range", format!("DR{dr}"), true));
        }
        let tag_enc: Vec<String> = [pick_str("tag_type"), pick_str("encoder")]
            .into_iter()
            .flatten()
            .collect();
        if !tag_enc.is_empty() {
            tech.push(("Tag / Encoder", tag_enc.join("  ·  "), false));
        }
        if let Some(ab) = pick_u64("art_bytes") {
            let mime = pick_str("art_mime")
                .map(|m| m.rsplit('/').next().unwrap_or(&m).to_ascii_uppercase())
                .unwrap_or_else(|| "IMG".into());
            let dim = if cover_dim[0] > 0 && cover_dim[1] > 0 {
                format!("{} × {}  ·  ", cover_dim[0], cover_dim[1])
            } else {
                String::new()
            };
            tech.push((
                "Embedded cover",
                format!("{dim}{mime}  ·  {:.0} KB", ab as f64 / 1024.0),
                false,
            ));
        }
        if let Some(cmt) = pick_str("comment") {
            tech.push(("Comment", cmt, false));
        }
        if !tech.is_empty() {
            sections.push(("PRODUCTION & TECHNICAL", tech));
        }

        // 4. File Location
        let mut file_sec: Vec<(&'static str, String, bool)> = Vec::new();
        if let Some(sz) = file_size {
            file_sec.push(("File size", format_size(sz), false));
        }
        file_sec.push((
            "File name",
            t_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            false,
        ));
        if let Some(parent) = t_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            file_sec.push(("Folder", parent.to_string_lossy().into_owned(), false));
        }
        sections.push(("FILE LOCATION", file_sec));

        // Smooth scrollable body with sticky Spectrum CTA above Mini player
        let top = 62.;
        let bottom = c.h - if self.shell.wide { 68. } else { 126. };
        let h = (bottom - top).max(160.);
        let max_scroll = (self.shell.info_end - h).max(0.);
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

        // Compact Hero Header Card (artwork + title + artist + quick spec)
        let mut y = 8.;
        b.fill(16., y, 328., 82., 14., rgba(12));
        b.p.rect_stroke(
            b.rect(16., y, 328., 82.),
            14. * b.s,
            Stroke::new(0.8 * b.s, rgba(28)),
            StrokeKind::Inside,
        );
        let _ = cover_cols;
        b.art(&cover_tex, 57., y + 41., 58., 8.);
        b.weight("SST Bold")
            .label(98., y + 23., 234., 14.5, WHITE, &title, false);
        b.weight("SST Medium")
            .label(98., y + 42., 234., 12.2, rgba(196), &artist, false);
        let quick_spec = match bitrate_kbps {
            Some(kbps) => format!("{t_label}  ·  {kbps} kbps"),
            None => t_label,
        };
        b.weight("SST Medium").label(
            98.,
            y + 60.,
            234.,
            10.8,
            if hires { GOLD } else { DIM },
            &quick_spec,
            false,
        );
        y += 96.;

        let val_font = FontId::new(13.2 * b.s, FontFamily::Proportional);
        let wrap_w = 304. * b.s;
        for (heading, rows) in sections {
            b.weight("SST Bold")
                .label(22., y + 10., 316., 10.6, GOLD, heading, false);
            y += 22.;
            let card_start = y;
            let mut row_layouts = Vec::with_capacity(rows.len());
            let mut total_rows_h = 8.0f32;
            for (k, v, is_gold) in rows {
                let col = if is_gold { GOLD } else { WHITE };
                let g = b.p.layout(v, val_font.clone(), col, wrap_w);
                let gh = (g.size().y / b.s).max(16.);
                let rh = 24. + gh + 10.;
                total_rows_h += rh;
                row_layouts.push((k, g, col, rh));
            }
            b.fill(16., card_start, 328., total_rows_h, 14., rgba(12));
            b.p.rect_stroke(
                b.rect(16., card_start, 328., total_rows_h),
                14. * b.s,
                Stroke::new(0.75 * b.s, rgba(26)),
                StrokeKind::Inside,
            );
            let mut ry = card_start + 4.;
            let rlen = row_layouts.len();
            for (ri, (k, g, col, rh)) in row_layouts.into_iter().enumerate() {
                b.label(28., ry + 11., 304., 10.8, DIM, k, false);
                b.p.galley(b.at(28., ry + 20.), g, col);
                if ri + 1 < rlen {
                    b.hairline_h(28., ry + rh - 1., 304., 24);
                }
                ry += rh;
            }
            y = card_start + total_rows_h + 14.;
        }
        self.shell.info_end = y + 8.;

        if self.shell.info_end > h {
            c.fill(
                355.,
                top + h * self.scroll / self.shell.info_end,
                2.,
                (h * h / self.shell.info_end).max(24.),
                1.,
                rgba(56),
            );
        }

        let cta_y = c.h - if self.shell.wide { 54. } else { 114. };
        if self.pill(c, 21., cta_y, 318., 37., "Analyze spectrum and bit depth") {
            self.goto(Spectrum)
        }
        self.mini(c);
    }
    pub(super) fn lyrics_page(&mut self, c: &Canvas) {
        let remote = self.active_remote_state();
        let (disp_title, disp_artist, cover_path) = if let Some((_, _, ref rst, _)) = remote {
            (
                if rst.title.is_empty() {
                    self.song().text("title").to_owned()
                } else {
                    rst.title.clone()
                },
                if rst.artist.is_empty() {
                    self.song().text("artist").to_owned()
                } else {
                    rst.artist.clone()
                },
                self.song().cover.clone(),
            )
        } else if let Some(ref ls) = self.shell.connect_incoming_stream {
            (ls.title.clone(), ls.artist.clone(), PathBuf::new())
        } else {
            (
                self.song().text("title").to_owned(),
                self.song().text("artist").to_owned(),
                self.song().cover.clone(),
            )
        };
        if !self.shell.wide {
            let art = if let Some((ref pid, _, _, _)) = remote {
                self.shell
                    .connect_peer_covers
                    .get(pid)
                    .map(|(_, t)| t.clone())
                    .unwrap_or_else(|| self.lib.cover(c.p.ctx(), &cover_path).0)
            } else if let Some(ref ls) = self.shell.connect_incoming_stream {
                ls.cover_tex
                    .as_ref()
                    .map(|(t, _)| t.clone())
                    .unwrap_or_else(|| self.lib.cover(c.p.ctx(), &cover_path).0)
            } else {
                self.lib.cover(c.p.ctx(), &cover_path).0
            };
            let y = 93.;
            if !self.moving_cover() {
                c.art(&art, 48., y, 54., 7.);
            }
            if c.hit(15., 63., 65., 60.) {
                self.goto(Now);
            }
            c.weight("SST Bold")
                .label(89., y - 11., 245., 17., WHITE, &disp_title, false);
            c.weight("SST Medium")
                .label(89., y + 11., 245., 14., DIM, &disp_artist, false);
        }
        let top = if self.shell.wide { 72. } else { 136. };
        let bottom = c.h
            - if self.shell.wide {
                18.
            } else {
                150. - 122. * ease(self.shell.idle)
            };
        let mid = top + (bottom - top) * 0.42;
        if self.lines.is_empty() {
            c.text(180., mid - 35., 23., WHITE, "No lyrics yet");
            c.text(180., mid - 1., 14., DIM, "Open LRC, Enhanced LRC or TTML");
            if self.pill(c, 113., mid + 30., 134., 37., "Load lyrics") {
                self.pick();
            }
        } else {
            // Smooth frame-interpolated lyric clock: eliminates audio-buffer & network jitter
            // so .elrc word-by-word gold sweep glides at locked 60/120 FPS on mobile!
            let raw_pos = remote.as_ref().map(|(_, _, _, p)| *p).unwrap_or(self.position);
            let playing_now = self.effective_playing();
            let dt = c.p.ctx().input(|i| i.stable_dt.clamp(0.001, 0.05)) as f64;
            let smooth_pos = if playing_now && std::env::var_os("WM_PREVIEW").is_none() {
                let elapsed_ui = (self.time - self.shell.lyric_smooth_at).clamp(0.0, 0.1);
                let pred = self.shell.lyric_smooth_pos + if elapsed_ui > 0.0 { elapsed_ui } else { dt };
                let err = raw_pos - pred;
                let next = if err.abs() > 0.30 || self.shell.lyric_smooth_at <= 0.0 {
                    raw_pos
                } else {
                    (pred + err * 0.22).max(0.0)
                };
                self.shell.lyric_smooth_pos = next;
                self.shell.lyric_smooth_at = self.time;
                c.p.ctx().request_repaint();
                next
            } else {
                self.shell.lyric_smooth_pos = raw_pos;
                self.shell.lyric_smooth_at = self.time;
                raw_pos
            };
            let song_offset = if self.lib.songs.is_empty() {
                0.0
            } else {
                self.song().offset
            };
            let at = smooth_pos + song_offset;
            let index = self
                .lines
                .partition_point(|l| l.start <= at)
                .saturating_sub(1);
            let scale_bits = c.s.to_bits();
            if self.shell.lyric_cache.song_id != self.id
                || self.shell.lyric_cache.line_count != self.lines.len()
                || self.shell.lyric_cache.scale_bits != scale_bits
            {
                let mut layouts = Vec::with_capacity(self.lines.len());
                let mut total = 0.;
                for l in &self.lines {
                    let word_char_counts: Vec<usize> =
                        l.words.iter().map(|w| w.2.chars().count()).collect();
                    let total_chars: usize = word_char_counts.iter().sum();
                    let text: String = l.words.iter().map(|w| w.2.as_str()).collect();
                    let g = c.p.layout(
                        text,
                        FontId::new(22.5 * c.s, FontFamily::Name("SST Bold".into())),
                        WHITE,
                        313. * c.s,
                    );
                    let mut rows = Vec::with_capacity(g.rows.len());
                    let mut char_cursor = 0usize;
                    for row in &g.rows {
                        let n_chars = row.glyphs.len();
                        let x_min = row
                            .glyphs
                            .first()
                            .map(|gl| gl.pos.x)
                            .unwrap_or(row.rect.min.x);
                        let x_max = row
                            .glyphs
                            .last()
                            .map(|gl| gl.pos.x + gl.advance_width)
                            .unwrap_or(row.rect.max.x);
                        rows.push(LyricRowSpan {
                            char_start: char_cursor,
                            char_end: char_cursor + n_chars,
                            y_min: row.rect.min.y,
                            y_max: row.rect.max.y,
                            x_min,
                            x_max,
                        });
                        char_cursor += n_chars + usize::from(row.ends_with_newline);
                    }
                    let height = g.size().y / c.s;
                    layouts.push(LyricLineCache {
                        offset: total,
                        galley: g,
                        height,
                        total_chars,
                        word_char_counts,
                        rows,
                    });
                    total += height + 20.;
                }
                self.shell.lyric_cache = LyricCache {
                    song_id: self.id,
                    line_count: self.lines.len(),
                    scale_bits,
                    layouts,
                    total,
                };
            }
            let total = self.shell.lyric_cache.total;
            let target = self
                .shell
                .lyric_cache
                .layouts
                .get(index)
                .map(|lc| lc.offset + lc.height * 0.5);
            let in_lyrics = c.inside(0., top, 360., bottom - top);
            let user_scroll = in_lyrics
                && c.p.ctx().input(|i| {
                    i.smooth_scroll_delta.y.abs() > 0.01
                        || (c.held && i.pointer.delta().y.abs() > 0.01)
                });
            if user_scroll {
                self.manual_until = self.time + 3.2;
            }
            if self.time <= self.manual_until || self.shell.scroll_lyric.is_moving() {
                self.shell.scroll_lyric.offset = self.lyric_scroll;
                self.lyric_scroll = self.shell.scroll_lyric.step(
                    c.p.ctx(),
                    in_lyrics,
                    c.held,
                    c.s,
                    total,
                    self.time,
                );
            } else {
                self.shell.scroll_lyric.vel = 0.;
                self.shell.scroll_lyric.target = None;
                let delta = target.unwrap_or_default().max(mid - top - 22.) - self.lyric_scroll;
                self.lyric_scroll += delta * (1. - (-9. * dt as f32).exp());
                if delta.abs() > 0.4 {
                    c.p.ctx().request_repaint();
                }
            }
            let area = c.p.with_clip_rect(Rect::from_min_max(
                pos2(c.at(-24., top).x, c.at(0., top).y),
                pos2(c.at(384., bottom).x, c.at(0., bottom).y),
            ));
            let font_tex_size = c.p.ctx().fonts(|f| f.font_image_size());
            let uv_norm = vec2(
                1.0 / (font_tex_size[0].max(1) as f32),
                1.0 / (font_tex_size[1].max(1) as f32),
            );
            let ppp = c.p.ctx().pixels_per_point().max(1.0);
            let mut seek = None;
            for i in 0..self.shell.lyric_cache.layouts.len() {
                let lc = &self.shell.lyric_cache.layouts[i];
                let offset = lc.offset;
                let height = lc.height;
                let y = mid + offset - self.lyric_scroll;
                if y > bottom || y + height < top {
                    continue;
                }
                let g = lc.galley.clone();
                let line = &self.lines[i];
                let current = lyric_line_is_current(&self.lines, i, index, at);
                let fade = ease(
                    ((bottom - y - height * 0.32).min(y + height * 0.68 - top) / 51.).clamp(0., 1.),
                );
                let eff_fade = fade * c.opacity;
                let pos = c.at(22., y);
                if current && matches!(g.text().trim(), "..." | "…" | "•••") {
                    let t =
                        ((at - line.start) / (line.end - line.start).max(0.1)).clamp(0., 1.) as f32;
                    for k in 0..3 {
                        let x = 29. + k as f32 * 17.;
                        let f = ease(t * 3. - k as f32);
                        let center = c.at(x, y + height / 2.);
                        let r_dot = 3. + f;
                        if f > 0.02 {
                            c.glow_fill_circle(x, y + height / 2., r_dot, GOLD, f * 0.65);
                        }
                        area.circle_filled(
                            center,
                            r_dot * c.s,
                            mix(Color32::from_gray(95), GOLD, f),
                        );
                    }
                    if c.hit(15., y, 330., height) {
                        seek = Some(line.start)
                    }
                    continue;
                }
                let line_feel = c.feel(
                    Id::new(("lyric-line", i)),
                    15.,
                    y,
                    330.,
                    height + 10.,
                    GOLD,
                );
                let snapped_pos = pos2(
                    (pos.x * ppp).round() / ppp,
                    (pos.y * ppp).round() / ppp,
                );
                if !current {
                    let base_a = (79. + 92. * line_feel.glow) * fade;
                    // Mobile fast-path: skip hover blur on touch devices; desktop uses cached Smart-Object blur.
                    if !MOBILE && line_feel.glow > 0.02 {
                        let sigma = (3.0 * c.s).clamp(1.8, 5.2);
                        if let Some(entry) = c
                            .text_blurs
                            .lock()
                            .ok()
                            .and_then(|mut cache| cache.get_or_build(c.p.ctx(), &g, sigma))
                        {
                            let gcol = add_glow(GOLD, (0.28 * line_feel.glow * eff_fade).min(0.36));
                            if gcol != Color32::TRANSPARENT {
                                area.image(
                                    entry.tex.id(),
                                    Rect::from_min_size(
                                        snapped_pos + entry.offset_min,
                                        entry.size_pts,
                                    ),
                                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                    gcol,
                                );
                            }
                        }
                    }
                    area.galley_with_override_text_color(
                        pos,
                        g,
                        if line_feel.glow > 0.02 {
                            mix(rgba(base_a as u8), GOLD, line_feel.glow * 0.72)
                                .gamma_multiply(fade)
                        } else {
                            rgba(base_a as u8)
                        },
                    );
                } else {
                    let is_word_synced = line.words.len() > 1;
                    let sigma = (3.2 * c.s).clamp(2.0, 5.4);
                    let blur_entry = c
                        .text_blurs
                        .lock()
                        .ok()
                        .and_then(|mut cache| cache.get_or_build(c.p.ctx(), &g, sigma));

                    if !is_word_synced {
                        // Normal line-synced .lrc: NO highlight sweep animation — straight-up highlight
                        // the entire line immediately with crisp Photoshop Smart-Object Gaussian blur below!
                        if let Some(ref entry) = blur_entry {
                            let glow_col = add_glow(
                                Color32::from_rgb(255, 218, 138),
                                (0.38 * eff_fade).min(0.42),
                            );
                            if glow_col != Color32::TRANSPARENT {
                                area.image(
                                    entry.tex.id(),
                                    Rect::from_min_size(
                                        snapped_pos + entry.offset_min,
                                        entry.size_pts,
                                    ),
                                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                    glow_col,
                                );
                            }
                        }
                        area.galley_with_override_text_color(
                            pos,
                            g,
                            Color32::from_rgba_unmultiplied(
                                255,
                                215,
                                134,
                                (255.0 * eff_fade).round().clamp(0.0, 255.0) as u8,
                            ),
                        );
                    } else {
                        // Word-synced .elrc (2 GPU draw calls total — locked 60 FPS on mobile):
                        // Pass 1: Cached full-HiDPI Photoshop Smart-Object Gaussian blur duplicate
                        //         masked smoothly along the word sweep front (ZERO oval smoke blobs!).
                        // Pass 2: Single-pass per-vertex smoothstep blurred gold gradient text Mesh.
                        let mut count = 0.0f64;
                        for ((a, b, _), &wchars) in
                            line.words.iter().zip(lc.word_char_counts.iter())
                        {
                            if at < *a {
                                break;
                            }
                            let t = ((at - a) / ((b - a) * 0.92).max(0.01)).clamp(0.0, 1.0);
                            count += wchars as f64 * t;
                        }

                        // Resolve exact active row & sub-character X sweep coordinate directly from
                        // pre-cached row spans + glyph advances (zero `from_ccursor` allocations!).
                        let blur_span = (46.0 * c.s).max(16.0);
                        let fully_sung = count >= lc.total_chars as f64 - 0.001;
                        let (active_row, sweep_x) = if lc.rows.is_empty() {
                            (0usize, 0.0f32)
                        } else if fully_sung {
                            let last_r = lc.rows.len() - 1;
                            (last_r, lc.rows[last_r].x_max + blur_span * 0.85)
                        } else {
                            let c_int = count.floor() as usize;
                            let c_frac = count.fract() as f32;
                            let mut found = (0usize, lc.rows[0].x_min);
                            for (ri, rspan) in lc.rows.iter().enumerate() {
                                if c_int < rspan.char_end || ri + 1 == lc.rows.len() {
                                    let local_i = c_int.saturating_sub(rspan.char_start);
                                    let row = &g.rows[ri];
                                    let x = if let Some(gl) = row.glyphs.get(local_i) {
                                        gl.pos.x + gl.advance_width * c_frac
                                    } else {
                                        rspan.x_max
                                    };
                                    found = (ri, x);
                                    break;
                                }
                            }
                            found
                        };

                        // Pass 1: Smart-Object Photoshop Gaussian blur duplicate behind sung glyphs
                        if let Some(ref entry) = blur_entry {
                            let full_rect = Rect::from_min_size(
                                snapped_pos + entry.offset_min,
                                entry.size_pts,
                            );
                            if fully_sung {
                                let glow_col = add_glow(
                                    Color32::from_rgb(255, 218, 138),
                                    (0.38 * eff_fade).min(0.42),
                                );
                                if glow_col != Color32::TRANSPARENT {
                                    area.image(
                                        entry.tex.id(),
                                        full_rect,
                                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                        glow_col,
                                    );
                                }
                            } else if full_rect.width() > 1.0 && full_rect.height() > 1.0 {
                                let mut blur_mesh = Mesh::with_texture(entry.tex.id());
                                let n_rows = lc.rows.len();
                                for (ri, rspan) in lc.rows.iter().enumerate() {
                                    if ri > active_row {
                                        break;
                                    }
                                    let band_y0 = if ri == 0 {
                                        full_rect.top()
                                    } else {
                                        snapped_pos.y
                                            + (lc.rows[ri - 1].y_max + rspan.y_min) * 0.5
                                    };
                                    let band_y1 = if ri + 1 == n_rows {
                                        full_rect.bottom()
                                    } else {
                                        snapped_pos.y
                                            + (rspan.y_max + lc.rows[ri + 1].y_min) * 0.5
                                    };
                                    let v0 = ((band_y0 - full_rect.top()) / full_rect.height())
                                        .clamp(0.0, 1.0);
                                    let v1 = ((band_y1 - full_rect.top()) / full_rect.height())
                                        .clamp(0.0, 1.0);
                                    if v1 <= v0 {
                                        continue;
                                    }
                                    if ri < active_row {
                                        let col = add_glow(
                                            Color32::from_rgb(255, 218, 138),
                                            (0.38 * eff_fade).min(0.42),
                                        );
                                        if col != Color32::TRANSPARENT {
                                            let base = blur_mesh.vertices.len() as u32;
                                            blur_mesh.vertices.push(epaint::Vertex {
                                                pos: pos2(full_rect.left(), band_y0),
                                                uv: pos2(0.0, v0),
                                                color: col,
                                            });
                                            blur_mesh.vertices.push(epaint::Vertex {
                                                pos: pos2(full_rect.right(), band_y0),
                                                uv: pos2(1.0, v0),
                                                color: col,
                                            });
                                            blur_mesh.vertices.push(epaint::Vertex {
                                                pos: pos2(full_rect.right(), band_y1),
                                                uv: pos2(1.0, v1),
                                                color: col,
                                            });
                                            blur_mesh.vertices.push(epaint::Vertex {
                                                pos: pos2(full_rect.left(), band_y1),
                                                uv: pos2(0.0, v1),
                                                color: col,
                                            });
                                            blur_mesh.indices.extend_from_slice(&[
                                                base,
                                                base + 1,
                                                base + 2,
                                                base,
                                                base + 2,
                                                base + 3,
                                            ]);
                                        }
                                    } else {
                                        // 20-slice smoothstep horizontal sweep across the Smart-Object blur layer
                                        const SLICES: usize = 20;
                                        let base = blur_mesh.vertices.len() as u32;
                                        for s_i in 0..=SLICES {
                                            let u = s_i as f32 / SLICES as f32;
                                            let px = full_rect.left() + full_rect.width() * u;
                                            let lx = px - snapped_pos.x;
                                            let col = elrc_blur_underlay_color(
                                                lx,
                                                sweep_x,
                                                blur_span,
                                                eff_fade,
                                            );
                                            blur_mesh.vertices.push(epaint::Vertex {
                                                pos: pos2(px, band_y0),
                                                uv: pos2(u, v0),
                                                color: col,
                                            });
                                            blur_mesh.vertices.push(epaint::Vertex {
                                                pos: pos2(px, band_y1),
                                                uv: pos2(u, v1),
                                                color: col,
                                            });
                                            if s_i > 0 {
                                                let k = base + ((s_i - 1) * 2) as u32;
                                                blur_mesh.indices.extend_from_slice(&[
                                                    k,
                                                    k + 2,
                                                    k + 3,
                                                    k,
                                                    k + 3,
                                                    k + 1,
                                                ]);
                                            }
                                        }
                                    }
                                }
                                if !blur_mesh.is_empty() {
                                    area.add(Shape::mesh(blur_mesh));
                                }
                            }
                        }

                        // Pass 2: Single-pass per-vertex smoothstep blurred gold gradient text Mesh
                        let mut text_mesh = Mesh::with_texture(TextureId::default());
                        text_mesh.vertices.reserve(g.num_vertices);
                        text_mesh.indices.reserve(g.num_indices);
                        for (ri, row) in g.rows.iter().enumerate() {
                            if row.visuals.mesh.is_empty() {
                                continue;
                            }
                            let base_v = text_mesh.vertices.len() as u32;
                            text_mesh
                                .indices
                                .extend(row.visuals.mesh.indices.iter().map(|idx| idx + base_v));
                            for (vi, v) in row.visuals.mesh.vertices.iter().enumerate() {
                                let col = if !row.visuals.glyph_vertex_range.contains(&vi) {
                                    v.color.gamma_multiply(eff_fade)
                                } else if ri < active_row || fully_sung {
                                    Color32::from_rgba_unmultiplied(
                                        255,
                                        215,
                                        134,
                                        (255.0 * eff_fade) as u8,
                                    )
                                } else if ri > active_row {
                                    Color32::from_rgba_unmultiplied(
                                        255,
                                        255,
                                        255,
                                        (118.0 * eff_fade) as u8,
                                    )
                                } else {
                                    elrc_sweep_vertex_color(v.pos.x, sweep_x, blur_span, eff_fade)
                                };
                                text_mesh.vertices.push(epaint::Vertex {
                                    pos: snapped_pos + v.pos.to_vec2(),
                                    uv: pos2(v.uv.x * uv_norm.x, v.uv.y * uv_norm.y),
                                    color: col,
                                });
                            }
                        }
                        if !text_mesh.is_empty() {
                            area.add(Shape::mesh(text_mesh));
                        }
                    }
                }
                if c.inside(0., top, 360., bottom - top) && line_feel.clicked {
                    seek = Some(line.start);
                }
            }
            if let Some(at) = seek {
                self.jump(at - song_offset);
            }
        }
    }
    pub(super) fn tape(&mut self, c: &Canvas) {
        self.tape_portrait(c);
    }
}

/// Holds an active lyric line's highlight cleanly until the next lyric line begins;
/// only drops the highlight at the very end of the final lyric line (`i + 1 == lines.len()`).
pub(super) fn lyric_line_is_current(lines: &[Line], i: usize, index: usize, at: f64) -> bool {
    if i != index || i >= lines.len() {
        return false;
    }
    let line = &lines[i];
    if at < line.start {
        return false;
    }
    if let Some(next) = lines.get(i + 1) {
        at < next.start
    } else {
        at < line.end
    }
}

/// Computes the additive Photoshop Smart-Object blur underlay tint along an `.elrc` row sweep,
/// smoothly fading from soft gold (`0.38`) behind sung glyphs to `0` past the sweeping word.
pub(super) fn elrc_blur_underlay_color(vx: f32, sweep_x: f32, blur_span: f32, fade: f32) -> Color32 {
    let span = blur_span.max(1.0);
    let fade = fade.clamp(0.0, 1.0);
    let u = ((vx - (sweep_x - span * 0.62)) / span).clamp(0.0, 1.0);
    let keep = (1.0 - ease(u)) * fade;
    if keep <= 0.004 {
        return Color32::TRANSPARENT;
    }
    let crest = (std::f32::consts::PI * u).sin().powi(2) * 0.25;
    let col = mix(Color32::from_rgb(255, 216, 136), Color32::from_rgb(255, 240, 198), crest);
    add_glow(col, (0.38 * keep).min(0.42))
}

/// Computes the creamy blurred gold gradient vertex color for a glyph vertex at local `vx`
/// relative to the moving `.elrc` sweep front `sweep_x` across a soft optical feather `blur_span`.
pub(super) fn elrc_sweep_vertex_color(vx: f32, sweep_x: f32, blur_span: f32, fade: f32) -> Color32 {
    let span = blur_span.max(1.0);
    let fade = fade.clamp(0.0, 1.0);
    let u = ((vx - (sweep_x - span * 0.62)) / span).clamp(0.0, 1.0);
    let s = ease(u);
    let crest = (std::f32::consts::PI * u).sin().powi(2) * 0.34;
    let sung_r = 255.0;
    let sung_g = 215.0 + (248.0 - 215.0) * crest;
    let sung_b = 134.0 + (220.0 - 134.0) * crest;
    let r = (sung_r + (255.0 - sung_r) * s).round().clamp(0.0, 255.0) as u8;
    let g = (sung_g + (255.0 - sung_g) * s).round().clamp(0.0, 255.0) as u8;
    let b = (sung_b + (255.0 - sung_b) * s).round().clamp(0.0, 255.0) as u8;
    let a = ((255.0 + (118.0 - 255.0) * s) * fade).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let bench_t0 = std::env::var_os("WM_BENCH").map(|_| std::time::Instant::now());
        self.time = ctx.input(|i| i.time);
        // Do this before either the intro or minimized fast path can return.
        // Desktop stays persistent across Alt-Tab and minimize; mobile stops immediately when withdrawn.
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let visible = std::env::var_os("WM_PREVIEW").is_none()
            && !self.shell.quit_ready
            && self.shell.quit_outro.is_none();
        #[cfg(target_os = "android")]
        let visible = crate::android_bt::is_activity_foreground()
            && ctx.input(|i| i.focused && i.viewport().minimized != Some(true))
            && std::env::var_os("WM_PREVIEW").is_none();
        #[cfg(target_os = "ios")]
        let visible = ctx.input(|i| i.focused && i.viewport().minimized != Some(true))
            && std::env::var_os("WM_PREVIEW").is_none();
        crate::sfx::foreground(visible && !self.motion_preview);
        let busy = self.effective_playing()
            || self.is_playing()
            || self.shell.tail.is_some()
            || self.shell.tape_scrub_dir != 0;
        let intro = self.shell.intro.is_some_and(|i| i.reveal_elapsed.is_none());
        self.shell.ambience.update(ctx, self.time, visible, busy, intro, &self.opts);
        // PC-only close interception: prompt "Quit Walkman?" on OS X / Alt+F4 instead of abrupt exit.
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if std::env::var_os("WM_PREVIEW").is_none()
            && !self.shell.quit_ready
            && ctx.input(|i| i.viewport().close_requested())
        {
            if self.shell.quit_outro.is_some() || self.shell.intro.is_some() {
                self.stop_player();
                self.save();
                self.shell.quit_outro = None;
                self.shell.quit_ready = true;
            } else {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.open_quit_modal();
            }
        }
        // Desktop minimized fast-path: keep playback tick (auto-advance, SMTC, taskbar thumbnails,
        // autosave) active while skipping all egui/OpenGL rendering so minimized UI stays ~0% CPU
        // and expands the audio ring cushion to 1.5 s.
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let minimized = std::env::var_os("WM_PREVIEW").is_none()
                && ctx.input(|i| i.viewport().minimized == Some(true));
            crate::playback::set_app_backgrounded(minimized);
            #[cfg(windows)]
            if minimized {
                self.shell.gamepad.set_window_focused(false);
            }
            if minimized && !self.shell.quit_ready && self.shell.quit_outro.is_none() {
                self.tick();
                self.pump_connect(ctx);
                ctx.request_repaint_after(Duration::from_millis(250));
                return;
            }
        }
        self.lib.pump_covers(ctx);
        self.pump_fonts(ctx);
        self.ensure_initial_fullscreen(ctx);
        if !self.shell.update_auto_checked && std::env::var_os("WM_PREVIEW").is_none() {
            self.check_for_updates(false);
        }
        if self.launch_intro(ctx, ctx.screen_rect()) {
            self.consume_tap_wave(ctx);
            self.click_wave(ctx);
            if let Some(t0) = bench_t0 {
                self.shell.bench.push(t0.elapsed().as_secs_f32() * 1000.);
            }
            return;
        }
        // Fixed-clock, silent UI capture for reproducible animation reviews.
        if self.motion_preview {
            let frame = self.test_frame.saturating_sub(4);
            self.time = frame as f64 / 30.;
            ctx.input_mut(|i| {
                i.time = self.time;
                i.stable_dt = 1. / 30.;
            });
            self.position = (self.time - 0.5).clamp(0., 4.1);
            if std::env::var("WM_PREVIEW").as_deref() == Ok("wide-startup") {
                if frame == 72 {
                    self.finish_setup()
                }
            } else {
                match frame {
                    15 | 138 => {
                        self.pulse = self.time;
                        self.add_wave(ctx.screen_rect().lerp_inside(vec2(0.5, 0.913)));
                    }
                    47 => self.goto(Lyrics),
                    111 => self.back(),
                    162 => self.step("next"),
                    198 => self.goto(Volume),
                    238 => self.back(),
                    264 => self.back(),
                    304 => self.back(),
                    _ => {}
                }
            }
        }
        self.tick();
        let paths: Vec<_> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !paths.is_empty() {
            let (dirs, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_dir());
            for root in dirs {
                self.add_music_folder(root);
            }
            if !files.is_empty() {
                self.import(files)
            }
        }
        let r = ctx.screen_rect();
        self.navigation(ctx);
        let c = self.desktop(ctx, r);
        #[cfg(windows)]
        {
            if self.shell.gamepad_confirm_pending {
                self.shell.gamepad_confirm_pending = false;
                if !gamepad_was_confirm_consumed(ctx)
                    && !self.has_modal()
                    && matches!(self.page, Now | Lyrics)
                {
                    self.toggle();
                }
            }
            render_gamepad_focus_ring(ctx, self.shell.fx.id());
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        self.render_quit_outro(ctx, r);
        if std::env::var("WM_PREVIEW").as_deref() == Ok("intro") {
            let time = self.time;
            self.time = 2.75;
            self.shell.intro = Some(Intro {
                black_wait: 1.20,
                elapsed: 2.75,
                reveal_elapsed: None,
                ready: true,
                settled: 4,
            });
            self.launch_intro(ctx, r);
            self.shell.intro = None;
            self.time = time;
        }
        let (h, scale, p) = (c.h, c.s, c.p.clone());
        if self.time < self.until && !self.message.is_empty() {
            let enter = ease(((self.time - self.notice_at) / 0.24).clamp(0., 1.) as f32);
            let exit = ease(((self.until - self.time) / 0.26).clamp(0., 1.) as f32);
            let alpha = enter.min(exit);
            if alpha > 0.01 {
                let mut tc = c.clone();
                let dy = (1. - enter) * 14. + (1. - exit) * 8.;
                let sc = 0.95 + 0.05 * enter;
                let max_text_w = 266.;
                let font = FontId::new(13.2 * scale, FontFamily::Name("SST Medium".into()));
                let g = p.layout(self.message.clone(), font, WHITE, max_text_w * scale);
                let text_w = (g.size().x / scale).min(max_text_w);
                let text_h = g.size().y / scale;
                let pill_w = (text_w + 34.).clamp(110., 324.);
                let pill_h = (text_h + 18.).max(36.);
                let base_y = if self.shell.wide {
                    h - 32. - pill_h
                } else if matches!(self.page, Now | Lyrics | Tape | Volume | Welcome) {
                    h - 116. - pill_h
                } else {
                    h - 94. - pill_h
                };
                let cx = 180.;
                let cy = base_y + pill_h * 0.5 + dy;
                tc.s = scale * sc;
                tc.start = c.at(cx, cy) - vec2(cx, cy) * tc.s;
                tc.fade(alpha);
                let px = cx - pill_w * 0.5;
                let py = cy - pill_h * 0.5;
                let rad = (pill_h * 0.5).min(18.);
                let pill_rect = tc.rect(px, py, pill_w, pill_h);
                // Soft elevated ambient shadow + dark frosted Walkman obsidian capsule + luminous gold rim
                tc.p.rect_filled(
                    pill_rect.expand(2.5 * tc.s).translate(vec2(0., 3. * tc.s)),
                    (rad + 2.5) * tc.s,
                    Color32::from_black_alpha((118. * alpha) as u8),
                );
                tc.fill(
                    px,
                    py,
                    pill_w,
                    pill_h,
                    rad,
                    Color32::from_rgba_unmultiplied(15, 16, 21, 242),
                );
                tc.p.rect_stroke(
                    pill_rect,
                    rad * tc.s,
                    Stroke::new(
                        1.0 * tc.s,
                        Color32::from_rgba_unmultiplied(245, 206, 121, (148. * alpha) as u8),
                    ),
                    StrokeKind::Inside,
                );
                let tx = cx - text_w * 0.5;
                let ty = cy - text_h * 0.5;
                tc.p.galley(tc.at(tx, ty), g, WHITE);
                // Tap or click anywhere on the toast capsule to dismiss early
                if ctx.input(|i| i.pointer.primary_clicked()) {
                    if let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) {
                        if pill_rect.contains(pos) {
                            self.until = self.time + 0.24;
                        }
                    }
                }
            }
            if enter < 0.999 || exit < 0.999 {
                ctx.request_repaint();
            } else {
                let wait = ((self.until - self.time) - 0.26).max(0.016);
                ctx.request_repaint_after(Duration::from_secs_f64(wait));
            }
        }
        if let Some(t0) = bench_t0 {
            self.shell.bench.push(t0.elapsed().as_secs_f32() * 1000.);
        }
        if std::env::var_os("WM_PREVIEW").is_some() {
            if ctx.input(|i| i.viewport().minimized == Some(true)) || !r.is_positive() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            self.test_frame += 1;
            if self.test_frame == 5 || (self.motion_preview && self.test_frame > 5) {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            }
            ctx.request_repaint_after(Duration::from_millis(120));
            let captured = ctx.input(|i| {
                for event in &i.events {
                    if let Event::Screenshot { image, .. } = event {
                        let pixels: Vec<_> = image
                            .pixels
                            .iter()
                            .flat_map(|color| color.to_array())
                            .collect();
                        if self.motion_preview {
                            // Keep PNG compression off the UI thread during sequences.
                            use std::io::Write;
                            let capture = || -> std::io::Result<()> {
                                let dir = std::path::Path::new(
                                    if std::env::var("WM_PREVIEW").as_deref() == Ok("wide-startup")
                                    {
                                        "test-results/startup"
                                    } else {
                                        "test-results/motion"
                                    },
                                );
                                let path = dir.join("frames.rgba");
                                if self.capturing {
                                    std::fs::OpenOptions::new()
                                        .append(true)
                                        .open(path)?
                                        .write_all(&pixels)
                                } else {
                                    std::fs::create_dir_all(dir)?;
                                    std::fs::write(
                                        dir.join("size.txt"),
                                        format!("{}x{}", image.width(), image.height()),
                                    )?;
                                    std::fs::write(path, &pixels)
                                }
                            };
                            if let Err(e) = capture() {
                                eprintln!("Preview capture failed: {e}");
                                self.test_frame = 350;
                            }
                            self.capturing = true;
                            return true;
                        }
                        let path = format!(
                            "test-results/native-{}.png",
                            std::env::var("WM_PREVIEW").unwrap()
                        );
                        let _ = image::save_buffer(
                            path,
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
            if captured
                && (!self.motion_preview
                    || self.test_frame
                        >= if std::env::var("WM_PREVIEW").as_deref() == Ok("wide-startup") {
                            302
                        } else {
                            350
                        })
            {
                if !self.shell.bench.is_empty() {
                    let mut samples = self.shell.bench.clone();
                    samples.sort_by(f32::total_cmp);
                    let n = samples.len();
                    let p50 = samples[n / 2];
                    let p95 = samples[(n * 95 / 100).min(n - 1)];
                    let max = samples[n - 1];
                    let avg = samples.iter().sum::<f32>() / n as f32;
                    let _ = std::fs::write(
                        format!(
                            "test-results/bench-{}.txt",
                            std::env::var("WM_PREVIEW").unwrap_or_default()
                        ),
                        format!("frames={n} avg={avg:.2}ms p50={p50:.2}ms p95={p95:.2}ms max={max:.2}ms\n"),
                    );
                }
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
    #[cfg(not(target_os = "ios"))]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shell.ambience.sleep();
        #[cfg(any(windows, target_os = "android"))]
        {
            self.shell.headset_session = None;
        }
        self.notify_connect_closing();
        self.shell.connect.clean_cast_cache();
        self.save();
        #[cfg(target_os = "android")]
        super::clear_android_ui_ctx();
    }
    #[cfg(target_os = "ios")]
    fn on_exit(&mut self) {
        self.shell.ambience.sleep();
        self.save();
    }
}
