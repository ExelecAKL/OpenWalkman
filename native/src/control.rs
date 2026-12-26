impl App {
    fn refresh_control(&mut self) {
        self.shell.next_read = self.time + 4.;
        self.shell.endpoint = self.active_output_label();
        #[cfg(any(windows, target_os = "android"))]
        {
            if matches!(
                std::env::var("WM_PREVIEW").as_deref(),
                Ok("xm-demo" | "nc-opt")
            ) {
                self.shell.headset = Some(crate::xm::demo());
                self.codec = "LDAC".into();
                return;
            }
            if std::env::var_os("WM_PREVIEW").is_some() {
                return;
            }
            if let Some(session) = &self.shell.headset_session {
                session.refresh();
            }
        }
    }
    fn badge(&mut self, c: &Canvas, x: f32, y: f32, key: &str, h: f32) {
        let (file, width) = match key {
            "LDAC" => ("codec_ldac", 80.),
            "LC3" => ("codec_lc3", 54.),
            "SBC" => ("codec_sbc", 62.),
            "AAC" => ("codec_aac", 62.),
            "aptX" | "APTX" => ("codec_aptx", 66.),
            "aptX HD" | "APTX_HD" => ("codec_aptxhd", 106.),
            "DSEE" => ("dsee", 80.),
            "DSEE HX" => ("dseehx", 130.),
            "DSEE Extreme" => ("dseehx_ai", 192.),
            "DSEE Ultimate" => ("dsee_ult", 192.),
            _ => return,
        };
        self.icon(
            c,
            &format!("a_mdr_{file}_dark"),
            x,
            y,
            width * h / 36.,
            h,
            WHITE,
        )
    }
    fn mode_row(
        &mut self,
        c: &Canvas,
        y: f32,
        group: &str,
        heading: &str,
        items: &[(&str, &str)],
        selected: usize,
    ) -> Option<usize> {
        c.fill(12., y, 336., 114., 17., rgba(14));
        c.weight("SST Medium")
            .label(28., y + 19., 300., 14., WHITE, heading, false);
        let n = items.len();
        let step = 312. / n as f32;
        c.fill(24. + step / 2., y + 60., 312. - step, 0.8, 0., rgba(43));
        let mut hit = None;
        for (i, (code, title)) in items.iter().enumerate() {
            let x = 24. + step * (i as f32 + 0.5);
            let active = i == selected;
            let feel = c.feel(
                Id::new(("mode-btn", group, i)),
                x - step / 2.,
                y + 33.,
                step,
                77.,
                GOLD,
            );
            let d =
                c.p.ctx()
                    .animate_bool_with_time(Id::new(("mode", group, i)), active, 0.28);
            let glow = feel.glow.max(if active { 0.42 } else { 0. });
            let r = 19. + feel.hover * 1.1 - feel.press * 1.4 + feel.bounce * 1.5;
            if glow > 0.02 {
                c.glow_fill_circle(x, y + 60., r, GOLD, glow * 0.62);
            }
            c.circle(x, y + 60., r, Color32::from_rgb(32, 33, 36));
            c.circle(
                x,
                y + 60.,
                r,
                mix(GOLD, WHITE, feel.glow * 0.22).gamma_multiply(d.max(feel.glow * 0.22)),
            );
            let color = if active {
                Color32::from_rgb(31, 25, 14)
            } else {
                mix(rgba(184), GOLD, feel.glow * 0.82)
            };
            self.glow_icon(
                c,
                &format!(
                    "a_sca_shortcut_{group}_{code}_{}_normal",
                    if active { "active" } else { "inactive" }
                ),
                x,
                y + 60.,
                34. + feel.hover * 1.5 - feel.press * 1.8,
                34. + feel.hover * 1.5 - feel.press * 1.8,
                color,
                GOLD,
                if active { feel.glow * 0.4 } else { feel.glow },
            );
            c.glow_label(
                x - step / 2.,
                y + 94.,
                step,
                11.6,
                if active {
                    mix(GOLD, WHITE, feel.glow * 0.22)
                } else {
                    mix(rgba(197), GOLD, feel.glow * 0.82)
                },
                GOLD,
                glow * 0.85,
                title,
                true,
            );
            if feel.clicked {
                hit = Some(i)
            }
        }
        hit
    }
    fn apply_dsp(&mut self) {
        self.save();
        if let Ok(guard) = self.player.lock() {
            if let Some(player) = guard.as_ref() {
                player.update_dsp(crate::dsp::LiveConfig {
                    direct: !self.opts.equalize || self.opts.exclusive,
                    bands: self.opts.bands,
                    fx: self.opts.fx,
                });
            }
        }
    }
    fn use_dsp(&mut self, on: bool) {
        let was_exclusive = self.opts.exclusive;
        self.opts.equalize = on;
        if on {
            self.opts.exclusive = false;
            self.opts.strict = false;
            self.allow_session = false;
        }
        // Only restart stream on Bluetooth/speakers if required (exclusive/native DSD transition);
        // on DSD-capable DACs at unity volume, hand off seamlessly when toggling DSD Remastering ON.
        let need_dsd_dac_handoff = on
            && self.opts.fx.dsd_remastering
            && self.song().bits() != 1
            && !self.route.starts_with("PCM → Native DSD")
            && self.volume() == 120
            && self.shell.ceiling == 120
            && crate::playback::has_native_dsd_dac(&self.opts);
        if (was_exclusive || self.song().bits() == 1 || need_dsd_dac_handoff) && self.is_playing() {
            self.save();
            self.route.clear();
            self.start();
        } else {
            self.apply_dsp();
        }
    }
    fn select_eq_preset(&mut self, preset: crate::dsp::EqPreset) {
        self.shell.eq_preset = preset;
        self.opts.bands = match preset {
            crate::dsp::EqPreset::Custom1 => self.shell.eq_custom1,
            crate::dsp::EqPreset::Custom2 => self.shell.eq_custom2,
            other => other.factory_bands().unwrap_or([0.0; 10]),
        };
        self.opts.fx.eq_on = preset != crate::dsp::EqPreset::Off;
        if self.opts.fx.eq_on {
            self.opts.fx.clear_audio_plus = false;
            self.opts.fx.dsd_remastering = false;
            self.use_dsp(true);
        } else {
            self.apply_dsp();
        }
    }
    fn set_eq_band(&mut self, band: usize, db: f32) {
        if band >= 10 {
            return;
        }
        let snapped = (db * 2.0).round().clamp(-20.0, 20.0) / 2.0;
        if !self.shell.eq_preset.is_custom() {
            self.shell.eq_custom1 = self.opts.bands;
            self.shell.eq_preset = crate::dsp::EqPreset::Custom1;
        }
        self.opts.bands[band] = snapped;
        match self.shell.eq_preset {
            crate::dsp::EqPreset::Custom1 => self.shell.eq_custom1[band] = snapped,
            crate::dsp::EqPreset::Custom2 => self.shell.eq_custom2[band] = snapped,
            _ => {}
        }
        self.opts.fx.eq_on = true;
        self.opts.fx.clear_audio_plus = false;
        self.opts.fx.dsd_remastering = false;
        self.use_dsp(true);
    }
    fn flatten_eq(&mut self) {
        self.opts.bands = [0.0; 10];
        match self.shell.eq_preset {
            crate::dsp::EqPreset::Custom1 => self.shell.eq_custom1 = [0.0; 10],
            crate::dsp::EqPreset::Custom2 => self.shell.eq_custom2 = [0.0; 10],
            _ => self.shell.eq_preset = crate::dsp::EqPreset::Off,
        }
        self.apply_dsp();
    }
    fn reset_sound_adjustment(&mut self) {
        self.opts.bands = [0.0; 10];
        self.shell.eq_preset = crate::dsp::EqPreset::Off;
        self.opts.fx = crate::dsp::Effects::default();
        self.use_dsp(false);
        self.notice("Sound adjustment has been reset.");
    }
    fn save_user_preset(&mut self, slot: usize) {
        if slot >= 3 {
            return;
        }
        let name = self.shell.saved_presets[slot]
            .as_ref()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("Saved sound settings {}", slot + 1));
        self.shell.saved_presets[slot] = Some(SavedSoundSetting {
            name: name.clone(),
            eq_on: self.opts.fx.eq_on,
            eq_preset: self.shell.eq_preset.index(),
            bands: self.opts.bands,
            dsee_ultimate: self.opts.fx.dsee_ultimate,
            dc_phase_on: self.opts.fx.dc_phase_on,
            dc_phase_type: self.opts.fx.dc_phase_type.index(),
            normalize: self.opts.fx.normalize,
            vinyl_on: self.opts.fx.vinyl_on,
            vinyl_mode: self.opts.fx.vinyl_mode.index(),
        });
        self.save();
        self.notice(format!("Saved  ·  {name}"));
    }
    fn load_user_preset(&mut self, slot: usize) {
        let Some(p) = self.shell.saved_presets.get(slot).and_then(|x| x.clone()) else {
            return;
        };
        let preset = crate::dsp::EqPreset::from_index(p.eq_preset);
        self.shell.eq_preset = preset;
        self.opts.bands = p.bands;
        if preset == crate::dsp::EqPreset::Custom1 {
            self.shell.eq_custom1 = p.bands;
        } else if preset == crate::dsp::EqPreset::Custom2 {
            self.shell.eq_custom2 = p.bands;
        }
        self.opts.fx.eq_on = p.eq_on;
        self.opts.fx.dsee_ultimate = p.dsee_ultimate;
        self.opts.fx.dc_phase_on = p.dc_phase_on;
        self.opts.fx.dc_phase_type = crate::dsp::DcPhaseType::from_index(p.dc_phase_type);
        self.opts.fx.normalize = p.normalize;
        self.opts.fx.vinyl_on = p.vinyl_on;
        self.opts.fx.vinyl_mode = crate::dsp::VinylMode::from_index(p.vinyl_mode);
        self.opts.fx.clear_audio_plus = false;
        self.opts.fx.dsd_remastering = false;
        let any_on = self.opts.fx.any_dsp_enabled(self.opts.bands);
        self.use_dsp(any_on);
        self.notice(format!("Loaded  ·  {}", p.name));
    }
    fn delete_user_preset(&mut self, slot: usize) {
        if let Some(old) = self.shell.saved_presets.get_mut(slot).and_then(|x| x.take()) {
            if self.shell.preset_detail == Some(slot) {
                self.shell.preset_detail = None;
            }
            self.save();
            self.notice(format!("Deleted  ·  {}", old.name));
        }
    }
    fn headphones_body(&mut self, c: &Canvas, top: f32) {
        let bottom = c.h - if self.shell.wide { 7. } else { 75. };
        let h = bottom - top;
        let max_scroll = (self.shell.control_end - h).max(0.);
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
        // Clip strictly vertically for scroll bounds; widen horizontal clip so glows never shear at x=0/360.
        sc.p = c.p.with_clip_rect(Rect::from_min_max(
            pos2(c.pane.left(), c.at(0., top).y),
            pos2(c.pane.right(), c.at(0., bottom).y),
        ));
        sc.clicked &= c.inside(0., top, 360., h);
        let b = &sc;
        let mut name = if self.shell.endpoint.is_empty()
            || self.shell.endpoint.eq_ignore_ascii_case("default")
        {
            self.active_output_label()
        } else {
            self.shell.endpoint.clone()
        };
        let mut battery = String::new();
        let mut effect: Option<(&'static str, u8)> = None;
        #[cfg(any(windows, target_os = "android"))]
        let report = self.shell.headset.clone();
        #[cfg(any(windows, target_os = "android"))]
        if let Some(h) = &report {
            name = h.model.clone();
            battery = h.battery.clone();
            if let Some(n) = h.cradle {
                if battery.is_empty() {
                    battery = format!("Case {n}%");
                } else {
                    battery.push_str(&format!("    Case {n}%"));
                }
            }
            effect = h.effect;
        }
        let upper = name.to_uppercase();
        let tws = upper.contains("WF-") || upper.contains("LINKBUDS");
        #[cfg(any(windows, target_os = "android"))]
        let color = report.as_ref().map_or(0, |h| h.color);
        #[cfg(not(any(windows, target_os = "android")))]
        let color = 0;
        // Sound Connect–inspired dedicated flagship hero showcase container
        let codec = self.codec.clone();
        let has_codec = !codec.is_empty() && codec != "Not reported";
        let active = effect.filter(|(_, state)| *state == 1);
        let card_top = 8.;
        let stage_h = 166.;
        let mut card_h = stage_h + 52.;
        if !battery.is_empty() {
            card_h += 22.;
        }
        if has_codec || active.is_some() {
            card_h += 26.;
        }

        let head_feel = b.feel(
            Id::new("headset-header"),
            12.,
            card_top,
            336.,
            card_h,
            GOLD,
        );
        // Elevated obsidian showcase stage with soft radial studio spotlight behind the product
        b.fill(12., card_top, 336., card_h, 20., rgba(12));
        b.p.rect_stroke(
            b.rect(12., card_top, 336., card_h),
            20. * b.s,
            Stroke::new(
                0.8 * b.s,
                mix(rgba(28), GOLD, head_feel.glow * 0.35),
            ),
            StrokeKind::Inside,
        );
        let hero_cy = card_top + 14. + stage_h * 0.5;
        let hero_lift = head_feel.hover * 2.5 - head_feel.press * 2.0;
        if let Some(tex) = self.shell.portrait.frame(
            b.p.ctx(),
            &self.lib.root,
            &self.lib.folder,
            self.shell.catalog.as_deref(),
            &name,
            color,
            self.time,
        ) {
            let [w, h] = tex.size();
            let ratio = (244. / w as f32).min(156. / h as f32);
            b.sprite(
                &tex,
                180.,
                hero_cy - hero_lift,
                w as f32 * ratio,
                h as f32 * ratio,
                WHITE,
            );
        } else if tws {
            for (k, x) in [("left", 132.), ("right", 228.)] {
                self.icon(
                    b,
                    &format!("a_mdr_model_image_default_tws_{k}_dark"),
                    x,
                    hero_cy - hero_lift,
                    112.,
                    112.,
                    WHITE,
                );
            }
        } else {
            self.icon(
                b,
                "a_mdr_model_image_default_dark",
                180.,
                hero_cy - hero_lift,
                148.,
                148.,
                WHITE,
            )
        }
        let mut y = card_top + stage_h + 26.;
        b.weight("SST Bold").glow_label(
            20.,
            y,
            320.,
            21.,
            mix(WHITE, GOLD, head_feel.glow * 0.65),
            GOLD,
            head_feel.glow,
            &name,
            true,
        );
        if head_feel.clicked {
            self.goto(Devices)
        }
        y += 24.;
        if !battery.is_empty() {
            let w =
                b.p.layout_no_wrap(battery.clone(), FontId::proportional(b.s * 13.5), WHITE)
                    .size()
                    .x
                    / b.s;
            let x = 180. - w / 2. - 5.;
            self.icon(b, "a_mdr_battery_cover_dark", x, y, 23., 14.8, WHITE);
            if let Ok(p) = battery.trim_end_matches('%').parse::<u8>() {
                b.fill(x - 8., y - 3.8, 15. * p as f32 / 100., 7.6, 1., GOLD)
            }
            b.label(x + 18., y, w + 3., 13.5, WHITE, &battery, false);
            y += 22.;
        }
        if has_codec || active.is_some() {
            self.badge(
                b,
                if active.is_some() { 123. } else { 180. },
                y,
                &codec,
                18.,
            );
            if let Some((tag, _)) = active {
                self.badge(b, if has_codec { 205. } else { 180. }, y, tag, 18.)
            }
        }
        y = card_top + card_h + 14.;
        #[cfg(any(windows, target_os = "android"))]
        let mut action = None;
        #[cfg(any(windows, target_os = "android"))]
        if let Some(mode) = report.as_ref().and_then(|h| h.noise) {
            use crate::xm::{Noise, Setting};
            let modes = [Noise::Cancel, Noise::Ambient, Noise::Off];
            let on = modes.iter().position(|&n| n == mode).unwrap();
            if let Some(i) = self.mode_row(
                b,
                y,
                "asm",
                "Ambient Sound Control",
                &[
                    ("nc", "Noise cancelling"),
                    ("amb", "Ambient sound"),
                    ("off", "Off"),
                ],
                on,
            ) {
                if i != on {
                    action = Some(Setting::Noise(modes[i]))
                }
            }
            y += 124.;
        }
        #[cfg(any(windows, target_os = "android"))]
        if let Some(opt) = report.as_ref().and_then(|h| h.optimizer.clone()) {
            let card_h = 94.;
            let card_feel = b.feel(Id::new("nc-opt-card"), 12., y, 336., card_h, GOLD);
            b.fill(12., y, 336., card_h, 17., rgba(14));
            b.p.rect_stroke(
                b.rect(12., y, 336., card_h),
                17. * b.s,
                Stroke::new(0.8 * b.s, mix(rgba(28), GOLD, card_feel.glow * 0.45)),
                StrokeKind::Inside,
            );
            let icon_cx = 40.;
            let icon_cy = y + card_h * 0.5;
            b.circle(icon_cx, icon_cy, 19., Color32::from_rgb(28, 29, 34));
            b.glow_stroke_circle(
                b.at(icon_cx, icon_cy),
                19. * b.s,
                0.9 * b.s,
                GOLD,
                0.32 + 0.45 * card_feel.glow,
            );
            b.p.circle_stroke(
                b.at(icon_cx, icon_cy),
                19. * b.s,
                Stroke::new(0.9 * b.s, GOLD.gamma_multiply(0.45)),
            );
            self.glow_icon(
                b,
                "a_mdr_setup_func_icon_nc_optimizer",
                icon_cx,
                icon_cy,
                22.,
                22.,
                mix(GOLD, WHITE, card_feel.glow * 0.25),
                GOLD,
                0.35 + card_feel.glow * 0.4,
            );
            b.weight("SST Medium").label(
                68.,
                y + 27.,
                176.,
                13.8,
                WHITE,
                "Noise Canceling Optimizer",
                false,
            );
            let status_line = if !opt.enabled {
                "Enable Noise Canceling to optimize".to_owned()
            } else {
                let mut parts: Vec<String> = Vec::new();
                if opt.capability.supports_personal() {
                    parts.push(if opt.personal_measured == Some(true) {
                        "Personal · Optimized".into()
                    } else {
                        "Personal · Unmeasured".into()
                    });
                }
                if opt.capability.supports_barometric() {
                    if let Some(atm) = opt.barometric_atm {
                        parts.push(format!("{atm:.1} atm"));
                    } else {
                        parts.push("Pressure · Unmeasured".into());
                    }
                }
                if parts.is_empty() {
                    "Ready to calibrate".into()
                } else {
                    parts.join("   ·   ")
                }
            };
            b.label(
                68.,
                y + 49.,
                178.,
                11.4,
                if opt.enabled {
                    GOLD.gamma_multiply(0.9)
                } else {
                    DIM
                },
                &status_line,
                false,
            );
            b.label(
                68.,
                y + 68.,
                178.,
                10.6,
                rgba(146),
                "Wear normally to calibrate",
                false,
            );
            let btn_x = 252.;
            let btn_y = y + (card_h - 32.) * 0.5;
            let btn_w = 82.;
            let btn_h = 32.;
            let btn_feel = b.feel(Id::new("nc-opt-start-btn"), btn_x, btn_y, btn_w, btn_h, GOLD);
            let btn_fill = if opt.enabled {
                mix(GOLD, WHITE, btn_feel.hover * 0.14)
            } else {
                rgba(28)
            };
            if opt.enabled && btn_feel.glow > 0.02 {
                b.glow_fill_pill(btn_x, btn_y, btn_w, btn_h, 16., GOLD, 0.65 * btn_feel.glow);
            }
            b.fill(btn_x, btn_y, btn_w, btn_h, 16., btn_fill);
            let cta = if opt.personal_measured == Some(true) || opt.barometric_atm.is_some() {
                "Optimize"
            } else {
                "Start"
            };
            b.weight("SST Bold").label(
                btn_x,
                btn_y + btn_h * 0.5,
                btn_w,
                12.2,
                if opt.enabled {
                    Color32::from_rgb(24, 19, 10)
                } else {
                    DIM
                },
                cta,
                true,
            );
            if btn_feel.clicked && opt.enabled {
                self.open_nc_opt_modal();
                self.start_nc_optimizer(b.p.ctx());
            } else if card_feel.clicked && !btn_feel.clicked {
                self.open_nc_opt_modal();
            }
            y += card_h + 10.;
        } else if report.as_ref().is_some_and(|h| h.has_auto_nc_optimizer()) {
            let pill_h = 46.;
            b.fill(12., y, 336., pill_h, 15., rgba(14));
            b.p.rect_stroke(
                b.rect(12., y, 336., pill_h),
                15. * b.s,
                Stroke::new(0.7 * b.s, rgba(28)),
                StrokeKind::Inside,
            );
            self.icon(
                b,
                "a_mdr_setup_func_icon_nc_optimizer",
                33.,
                y + pill_h * 0.5,
                19.,
                19.,
                GOLD,
            );
            b.weight("SST Medium").label(
                52.,
                y + pill_h * 0.5,
                148.,
                12.6,
                WHITE,
                "Auto NC Optimizer",
                false,
            );
            b.label(
                196.,
                y + pill_h * 0.5,
                138.,
                11.3,
                GOLD.gamma_multiply(0.85),
                "Adapting automatically",
                false,
            );
            y += pill_h + 10.;
        }
        let mode = if self.opts.equalize {
            self.opts.fx.listening
        } else {
            0
        };
        if let Some(i) = self.mode_row(
            b,
            y,
            "lm",
            "Listening mode   ·   Player",
            &[
                ("music", "Standard"),
                ("bgm", "Background"),
                ("cinema", "Cinema"),
            ],
            mode,
        ) {
            if i != mode {
                self.opts.fx.listening = i;
                let any = i != 0 || self.opts.fx.any_dsp_enabled(self.opts.bands);
                self.use_dsp(any);
            }
        }
        y += 126.;
        #[cfg(any(windows, target_os = "android"))]
        if let Some(h) = &report {
            use crate::xm::Setting;
            if let Some(quality) = h.quality {
                if let Some(i) = self.mode_row(
                    b,
                    y,
                    "connectmode",
                    "Bluetooth connection quality",
                    &[("sound", "Sound quality"), ("connect", "Stable connection")],
                    (!quality) as usize,
                ) {
                    if quality != (i == 0) {
                        action = Some(Setting::Quality(i == 0))
                    }
                }
                y += 124.;
                b.label(
                    16.,
                    y + 8.,
                    328.,
                    12.,
                    DIM,
                    "LDAC also needs a compatible transmitter.",
                    true,
                );
                y += 32.;
            }
            let dsee = h.effect.map_or("DSEE Extreme", |v| v.0);
            let title = format!(
                "{dsee}  ·  Auto{}",
                if h.effect.is_some_and(|v| v.1 == 2) {
                    " (inactive)"
                } else {
                    ""
                }
            );
            for (label, state, command) in [
                (title.as_str(), h.dsee, Setting::Dsee as fn(bool) -> Setting),
                ("Speak-to-Chat", h.speak, Setting::Speak),
                ("Pause when removed", h.wear, Setting::Wear),
                ("Touch controls", h.touch, Setting::Touch),
                ("Multipoint", h.multipoint, Setting::Multipoint),
                ("Power off when removed", h.auto_off, Setting::AutoOff),
            ] {
                if let Some(enabled) = state {
                    if self.choice(b, y + 18., label, enabled) {
                        action = Some(command(!enabled))
                    }
                    y += 46.;
                }
            }
            if let Some(setting) = action {
                self.send_headset_setting(b.p.ctx(), setting);
            }
        }

        if self.pill(b, 16., y, 157., 36., "Audio output") {
            self.goto(Devices)
        }
        if self.pill(b, 186., y, 157., 36., "Playback settings") {
            self.goto(Settings)
        }
        y += 48.;
        let clock = self
            .shell
            .timer
            .map_or("Sleep timer   ·   Off".to_owned(), |until| {
                format!(
                    "Sleep timer   ·   {} min",
                    ((until - self.time) / 60.).ceil() as usize
                )
            });
        if self.pill(b, 16., y, 327., 36., &clock) {
            let old = self.shell.timer.map_or(0., |v| (v - self.time) / 60.);
            self.shell.timer = if old > 30. {
                None
            } else {
                Some(
                    self.time
                        + 60.
                            * if old > 15. {
                                60.
                            } else if old > 0. {
                                30.
                            } else {
                                15.
                            },
                )
            }
        }
        y += 49.;
        #[cfg(target_os = "android")]
        if !crate::android_bt::has_bluetooth_permission() {
            if self.pill(b, 16., y, 327., 36., "Allow paired headphones") {
                if let Err(e) = crate::android_bt::allow() {
                    self.notice(e)
                }
            }
            y += 48.;
        }
        #[cfg(target_os = "linux")]
        {
            for (i, (label, key)) in [
                ("Request LDAC", "ldac"),
                ("Sony status", "status"),
                ("DSEE", "dsee"),
                ("Speak on", "speak"),
                ("ANC", "anc"),
                ("Ambient", "ambient"),
                ("NC off", "off"),
                ("Speak off", "quiet"),
            ]
            .into_iter()
            .enumerate()
            {
                if self.pill(
                    b,
                    16. + 170. * (i % 2) as f32,
                    y + 46. * (i / 2) as f32,
                    157.,
                    36.,
                    label,
                ) && self.shell.request.is_none()
                {
                    self.shell.request = Some(job(move || crate::peripheral::command(key)))
                }
            }
            y += 184.;
        }
        #[cfg(any(windows, target_os = "linux"))]
        {
            let active = self.shell.catalog.is_some();
            if self.pill(
                b,
                16.,
                y,
                if active { 237. } else { 327. },
                36.,
                if active {
                    "Change artwork catalog"
                } else {
                    "Import Sound Connect catalog"
                },
            ) {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Sound Connect model catalog", &["json"])
                    .pick_file()
                {
                    if crate::artwork::valid(&path) {
                        self.shell.catalog = Some(path);
                        self.shell.portrait = Default::default();
                        self.save();
                        self.notice("Artwork catalog loaded");
                    } else {
                        self.notice("Choose a Sound Connect model catalog")
                    }
                }
            }
            if active && self.pill(b, 260., y, 83., 36., "Reset") {
                self.shell.catalog = None;
                self.shell.portrait = Default::default();
                self.save();
            }
            y += 46.;
        }
        self.shell.control_end = y + 18.;
        if self.shell.control_end > h {
            c.fill(
                355.,
                top + h * self.scroll / self.shell.control_end,
                2.,
                h * h / self.shell.control_end,
                1.,
                rgba(56),
            )
        }
    }
}
impl App {
    fn settings(&mut self, c: &Canvas) {
        let top = 62.;
        let bottom = c.h - if self.shell.wide { 12. } else { 74. };
        let h = (bottom - top).max(120.);
        let max_scroll = (self.shell.settings_end - h).max(0.);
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

        let mut y = 8.;
        // Section 1: Playback
        b.weight("SST Bold")
            .label(22., y + 8., 316., 11.5, GOLD, "PLAYBACK", false);
        y += 24.;
        b.weight("SST Medium")
            .label(22., y + 8., 316., 14.5, WHITE, "Crossfade", false);
        y += 22.;
        for (i, secs) in [0u8, 2, 4, 6].into_iter().enumerate() {
            let x = 20. + i as f32 * 81.;
            let on = self.shell.fade_secs == secs;
            let feel = b.feel(Id::new(("fade-btn", i)), x, y, 76., 36., GOLD);
            let f =
                b.p.ctx()
                    .animate_bool_with_time(Id::new(("fade-secs", i)), on, 0.18);
            let glow = feel.glow.max(if on { 0.42 } else { 0. });
            let shift = feel.hover * 0.6 - feel.press * 1.2 + feel.bounce * 1.3;
            if glow > 0.02 {
                b.glow_fill_pill(x - shift, y - shift * 0.5, 76. + shift * 2., 36. + shift, 18., GOLD, glow * 0.48);
            }
            let col = mix(Color32::from_rgb(39, 40, 44), GOLD, f);
            b.fill(
                x - shift,
                y + 1. - shift * 0.4,
                76. + shift * 2.,
                34. + shift * 0.8,
                17.,
                mix(col, WHITE, feel.glow * 0.14),
            );
            b.weight("SST Medium").glow_text(
                x + 38.,
                y + 18.,
                13.5,
                if on {
                    Color32::from_rgb(20, 16, 10)
                } else {
                    mix(WHITE, GOLD, feel.glow * 0.72)
                },
                GOLD,
                if on { 0. } else { feel.glow },
                ["Off", "2 s", "4 s", "6 s"][i],
            );
            if feel.clicked {
                self.shell.fade_secs = secs;
                self.save();
            }
        }
        y += 48.;
        b.label(
            22.,
            y,
            316.,
            12.,
            DIM,
            if self.opts.exclusive {
                "Bypassed while WASAPI exclusive is on."
            } else if self.shell.fade_secs > 0 {
                "Blends adjacent tracks on shared output."
            } else {
                "Each track plays cleanly to its end."
            },
            false,
        );
        y += 22.;

        // Sleep timer segmented control
        let rem_min = self
            .shell
            .timer
            .map(|until| ((until - self.time).max(0.) / 60.).ceil() as usize);
        let timer_title = match rem_min {
            Some(m) if m > 0 => format!("Sleep timer  ·  {m} min remaining"),
            _ => "Sleep timer".into(),
        };
        b.weight("SST Medium")
            .label(22., y + 8., 316., 14.5, WHITE, &timer_title, false);
        y += 22.;
        let active_tier = match rem_min {
            None | Some(0) => 0usize,
            Some(m) if m <= 15 => 1,
            Some(m) if m <= 30 => 2,
            _ => 3,
        };
        for (i, (mins, lbl)) in [(0usize, "Off"), (15, "15 m"), (30, "30 m"), (60, "60 m")]
            .into_iter()
            .enumerate()
        {
            let x = 20. + i as f32 * 81.;
            let on = active_tier == i;
            let feel = b.feel(Id::new(("sleep-btn", i)), x, y, 76., 36., GOLD);
            let f =
                b.p.ctx()
                    .animate_bool_with_time(Id::new(("sleep-tier", i)), on, 0.18);
            let glow = feel.glow.max(if on { 0.42 } else { 0. });
            let shift = feel.hover * 0.6 - feel.press * 1.2 + feel.bounce * 1.3;
            if glow > 0.02 {
                b.glow_fill_pill(x - shift, y - shift * 0.5, 76. + shift * 2., 36. + shift, 18., GOLD, glow * 0.48);
            }
            let col = mix(Color32::from_rgb(39, 40, 44), GOLD, f);
            b.fill(
                x - shift,
                y + 1. - shift * 0.4,
                76. + shift * 2.,
                34. + shift * 0.8,
                17.,
                mix(col, WHITE, feel.glow * 0.14),
            );
            b.weight("SST Medium").glow_text(
                x + 38.,
                y + 18.,
                13.5,
                if on {
                    Color32::from_rgb(20, 16, 10)
                } else {
                    mix(WHITE, GOLD, feel.glow * 0.72)
                },
                GOLD,
                if on { 0. } else { feel.glow },
                lbl,
            );
            if feel.clicked {
                self.shell.timer = if mins == 0 {
                    None
                } else {
                    Some(self.time + mins as f64 * 60.)
                };
            }
        }
        y += 56.;

        if self.choice(b, y, "Direct source", !self.opts.equalize) {
            self.use_dsp(self.opts.equalize);
        }
        y += 44.;
        if self.choice(b, y, "IEM volume limit", self.shell.ceiling < 120) {
            self.inear();
        }
        y += 44.;
        if self.choice(b, y, "Ambient background music", self.shell.ambience.enabled) {
            self.shell.ambience.toggle();
            self.save();
        }
        y += 44.;
        if self.choice(b, y, "Sound Pulse click sounds", self.shell.sfx.pulse) {
            self.shell.sfx.pulse = !self.shell.sfx.pulse;
            self.shell.sfx.apply();
            self.save();
        }
        y += 44.;
        if self.choice(b, y, "Cassette deck sounds", self.shell.sfx.deck) {
            self.shell.sfx.deck = !self.shell.sfx.deck;
            self.shell.sfx.apply();
            self.save();
        }
        y += 44.;

        // Section 2: Library & Storage
        b.hairline_h(20., y, 320., 26);
        y += 18.;
        b.weight("SST Bold")
            .label(22., y, 316., 11.5, GOLD, "LIBRARY & STORAGE", false);
        y += 18.;

        let folder_badge = if self.shell.folders.is_empty() {
            "Not set".to_owned()
        } else if self.shell.folders.len() == 1 {
            format!("1 folder · {} tracks", self.lib.songs.len())
        } else {
            format!(
                "{} folders · {} tracks",
                self.shell.folders.len(),
                self.lib.songs.len()
            )
        };
        let scan_badge = if self.shell.scan.is_some() {
            "Scanning…"
        } else if self.shell.folders.is_empty() {
            "Add folder first"
        } else {
            "Scan now"
        };
        let mut lib_rows: Vec<(&str, &str, String, u8)> = vec![
            (
                "btn_music_library_filter_folders_normal",
                "Music folders",
                folder_badge,
                0,
            ),
            (
                "btn_audio_action_item_transition_to_library_normal",
                "Rescan library",
                scan_badge.to_owned(),
                1,
            ),
        ];
        if !cfg!(target_os = "android") {
            lib_rows.push((
                "btn_music_library_filter_all_songs_normal",
                "Add files or lyrics",
                "Import".to_owned(),
                2,
            ));
        }
        for (i, (ico, title, hint, action)) in lib_rows.into_iter().enumerate() {
            let feel = b.feel(Id::new(("set-lib", i)), 16., y, 328., 46., GOLD);
            b.surface_glow(16., y + 23., 328., 44., feel, false, GOLD);
            self.glow_icon(
                b,
                ico,
                34.,
                y + 23.,
                19.,
                19.,
                mix(WHITE, GOLD, feel.glow * 0.8),
                GOLD,
                feel.glow,
            );
            b.weight("SST Medium").glow_label(
                52. + feel.hover * 1.5,
                y + 23.,
                155.,
                14.5,
                mix(WHITE, GOLD, feel.glow * 0.82),
                GOLD,
                feel.glow,
                title,
                false,
            );
            b.label(208., y + 23., 106., 11.8, mix(DIM, GOLD, feel.glow * 0.7), &hint, false);
            b.glow_text(
                326. + feel.hover * 1.5,
                y + 23.,
                18.,
                mix(DIM, GOLD, feel.glow * 0.88),
                GOLD,
                feel.glow,
                "›",
            );
            if feel.clicked {
                match action {
                    0 => self.goto(Folder),
                    1 => {
                        if self.shell.folders.is_empty() {
                            self.goto(Folder);
                        } else {
                            self.scan(true);
                        }
                    }
                    _ => self.pick(),
                }
            }
            y += 46.;
        }

        // Section 3: Sound & Device
        y += 8.;
        b.hairline_h(20., y, 320., 26);
        y += 18.;
        b.weight("SST Bold")
            .label(22., y, 316., 11.5, GOLD, "SOUND & OUTPUT", false);
        y += 18.;

        let sound_badge = if self.opts.exclusive {
            "Exclusive".to_owned()
        } else if !self.opts.equalize {
            "Direct Source".to_owned()
        } else if self.opts.fx.dsd_remastering {
            "DSD Remastering".to_owned()
        } else if self.opts.fx.clear_audio_plus {
            "ClearAudio+".to_owned()
        } else {
            "DSP active".to_owned()
        };
        let dev_badge = {
            #[cfg(any(windows, target_os = "android"))]
            let model = self
                .shell
                .headset
                .as_ref()
                .map(|h| h.model.clone())
                .unwrap_or_else(|| {
                    if self.shell.endpoint.is_empty() {
                        self.active_output_label()
                    } else {
                        self.shell.endpoint.clone()
                    }
                });
            #[cfg(not(any(windows, target_os = "android")))]
            let model = if self.shell.endpoint.is_empty() {
                self.active_output_label()
            } else {
                self.shell.endpoint.clone()
            };
            model
        };
        for (i, (ico, title, hint, action)) in [
            ("a_sca_eq_preset_off", "Sound & Equalizer", sound_badge, 0u8),
            ("a_mdr_navi_icon_main_inactive", "Connected device", dev_badge, 1u8),
            ("a_mdr_paired_device_icon", "Audio output", self.codec.clone(), 2u8),
        ]
        .into_iter()
        .enumerate()
        {
            let feel = b.feel(Id::new(("set-snd", i)), 16., y, 328., 46., GOLD);
            b.surface_glow(16., y + 23., 328., 44., feel, false, GOLD);
            self.glow_icon(
                b,
                ico,
                34.,
                y + 23.,
                19.,
                19.,
                mix(WHITE, GOLD, feel.glow * 0.8),
                GOLD,
                feel.glow,
            );
            b.weight("SST Medium").glow_label(
                52. + feel.hover * 1.5,
                y + 23.,
                155.,
                14.5,
                mix(WHITE, GOLD, feel.glow * 0.82),
                GOLD,
                feel.glow,
                title,
                false,
            );
            if !hint.is_empty() {
                b.label(
                    208.,
                    y + 23.,
                    106.,
                    11.8,
                    mix(DIM, GOLD, feel.glow * 0.7),
                    &hint,
                    false,
                );
            }
            b.glow_text(
                326. + feel.hover * 1.5,
                y + 23.,
                18.,
                mix(DIM, GOLD, feel.glow * 0.88),
                GOLD,
                feel.glow,
                "›",
            );
            if feel.clicked {
                match action {
                    0 => self.open_sound(0),
                    1 => self.open_sound(2),
                    _ => self.goto(Devices),
                }
            }
            y += 46.;
        }

        #[cfg(target_os = "android")]
        {
            y += 8.;
            b.hairline_h(20., y, 320., 26);
            y += 18.;
            b.weight("SST Bold")
                .label(22., y, 316., 11.5, GOLD, "BACKGROUND PERSISTENCE", false);
            y += 18.;
            let unrestricted = crate::android_bt::is_ignoring_battery_optimizations();
            let feel = b.feel(Id::new("set-bg-persist"), 16., y, 328., 48., GOLD);
            b.surface_glow(16., y + 24., 328., 46., feel, unrestricted, GOLD);
            b.weight("SST Medium").glow_label(
                24. + feel.hover * 1.5,
                y + 17.,
                214.,
                14.2,
                mix(WHITE, GOLD, feel.glow * 0.82),
                GOLD,
                feel.glow,
                "Keep alive in background",
                false,
            );
            b.label(
                24.,
                y + 35.,
                214.,
                11.,
                DIM,
                "Prevents Android from closing Walkman",
                false,
            );
            b.weight("SST Bold").label(
                238.,
                y + 24.,
                88.,
                11.8,
                if unrestricted { GOLD } else { mix(DIM, GOLD, feel.glow) },
                if unrestricted { "Unrestricted" } else { "Allow ›" },
                true,
            );
            if feel.clicked && !unrestricted {
                crate::android_bt::request_ignore_battery_optimizations();
            }
            y += 52.;
        }

        // Section 3b: Walkman Connect (containerless Walkman style)
        {
            y += 8.;
            b.hairline_h(20., y, 320., 26);
            y += 18.;
            b.weight("SST Bold")
                .label(22., y, 316., 11.5, GOLD, "WALKMAN CONNECT", false);
            y += 18.;
            if self.choice(b, y + 18., "Walkman Connect", self.shell.connect_enabled) {
                self.shell.connect_enabled = !self.shell.connect_enabled;
                self.shell.connect.set_enabled(self.shell.connect_enabled);
                if !self.shell.connect_enabled {
                    self.shell.connect_active_output = None;
                }
                self.save();
            }
            y += 42.;
            let peer_n = self.shell.connect.peers().len();
            let conn_hint = if !self.shell.connect_enabled {
                "Off".to_owned()
            } else if let Some((_, ref name, _, _)) = self.shell.connect_active_output {
                name.clone()
            } else if peer_n > 0 {
                format!("{peer_n} nearby")
            } else {
                String::new()
            };
            let cf = b.feel(Id::new("set-open-connect"), 16., y, 328., 46., GOLD);
            b.surface_glow(16., y + 23., 328., 44., cf, false, GOLD);
            self.draw_connect_icon(
                b,
                34.,
                y + 23.,
                mix(WHITE, GOLD, cf.glow * 0.8),
                cf.glow,
                self.shell.connect_active_output.is_some(),
            );
            b.weight("SST Medium").glow_label(
                52. + cf.hover * 1.5,
                y + 23.,
                160.,
                14.5,
                mix(WHITE, GOLD, cf.glow * 0.82),
                GOLD,
                cf.glow,
                "Connect",
                false,
            );
            if !conn_hint.is_empty() {
                b.label(
                    212.,
                    y + 23.,
                    102.,
                    11.8,
                    mix(DIM, GOLD, cf.glow * 0.7),
                    &conn_hint,
                    false,
                );
            }
            b.glow_text(
                326. + cf.hover * 1.5,
                y + 23.,
                18.,
                mix(DIM, GOLD, cf.glow * 0.88),
                GOLD,
                cf.glow,
                "›",
            );
            if cf.clicked {
                self.goto(Connect);
            }
            y += 46.;

            let trusted_list = self.shell.connect_trusted.clone();
            if !trusted_list.is_empty() {
                let mut remove_id: Option<String> = None;
                for (ti, tp) in trusted_list.iter().enumerate() {
                    b.hairline_h(22., y, 316., 18);
                    b.weight("SST Medium")
                        .label(24., y + 20., 224., 13.5, rgba(218), &tp.name, false);
                    let rf = b.feel(Id::new(("set-trust-rm", ti)), 260., y + 4., 76., 32., GOLD);
                    b.weight("SST Medium").glow_label(
                        260.,
                        y + 20.,
                        74.,
                        12.,
                        mix(DIM, GOLD, rf.glow),
                        GOLD,
                        rf.glow,
                        "Remove",
                        true,
                    );
                    if rf.clicked {
                        remove_id = Some(tp.device_id.clone());
                    }
                    y += 40.;
                }
                if let Some(did) = remove_id {
                    self.shell.connect_trusted.retain(|p| p.device_id != did);
                    self.shell.connect.remove_trusted_peer(&did);
                    self.save();
                    self.notice("Removed device");
                }
            }
        }

        #[cfg(windows)]
        {
            y += 8.;
            b.hairline_h(20., y, 320., 26);
            y += 18.;
            b.weight("SST Bold").label(
                22.,
                y,
                316.,
                11.5,
                GOLD,
                "CONTROLLER (DUALSHOCK / DUALSENSE)",
                false,
            );
            y += 18.;
            let snap = self.shell.gamepad_snap;
            let status_txt = snap.status_line();
            let card_h = 54.;
            b.fill(16., y, 328., card_h, 14., rgba(12));
            b.p.rect_stroke(
                b.rect(16., y, 328., card_h),
                14. * b.s,
                Stroke::new(
                    0.8 * b.s,
                    if snap.connected {
                        GOLD.gamma_multiply(0.45)
                    } else {
                        rgba(26)
                    },
                ),
                StrokeKind::Inside,
            );
            b.circle(
                32.,
                y + 27.,
                4.2,
                if snap.connected { GOLD } else { rgba(74) },
            );
            b.weight("SST Medium").label(
                46.,
                y + 18.,
                286.,
                13.5,
                if snap.connected { WHITE } else { rgba(188) },
                if snap.connected {
                    "PlayStation Controller Active"
                } else {
                    "DualShock 4 / DualSense Ready"
                },
                false,
            );
            b.label(
                46.,
                y + 37.,
                286.,
                11.2,
                if snap.connected { GOLD } else { DIM },
                &status_txt,
                false,
            );
            y += card_h + 12.;

            if self.choice(
                b,
                y + 18.,
                "Lightbar album color sync",
                self.shell.gamepad_lightbar_sync,
            ) {
                self.shell.gamepad_lightbar_sync = !self.shell.gamepad_lightbar_sync;
                self.shell.gamepad.set_preferences(
                    self.shell.gamepad_lightbar_sync,
                    self.shell.gamepad_haptics,
                );
                self.save();
            }
            y += 42.;
            if self.choice(b, y + 18., "Controller micro-haptics", self.shell.gamepad_haptics) {
                self.shell.gamepad_haptics = !self.shell.gamepad_haptics;
                self.shell.gamepad.set_preferences(
                    self.shell.gamepad_lightbar_sync,
                    self.shell.gamepad_haptics,
                );
                if self.shell.gamepad_haptics {
                    self.shell.gamepad.trigger_haptic_tick(44);
                }
                self.save();
            }
            y += 44.;
        }

        // Section 4: Software Updates (GitHub Releases — OpenWalkman)
        y += 8.;
        b.hairline_h(20., y, 320., 26);
        y += 18.;
        b.weight("SST Bold")
            .label(22., y, 316., 11.5, GOLD, "SOFTWARE UPDATES", false);
        y += 18.;

        let upd_state = self.shell.update_status.clone();
        let (upd_sub, upd_cta, upd_gold) = match &upd_state {
            crate::updater::UpdateState::Idle => (
                "Auto-check via GitHub Releases".to_owned(),
                "Check ›".to_owned(),
                false,
            ),
            crate::updater::UpdateState::Checking => (
                "Checking ExelecAKL/OpenWalkman…".to_owned(),
                "Checking".to_owned(),
                false,
            ),
            crate::updater::UpdateState::UpToDate => (
                "You're on the latest release".to_owned(),
                "Up to date".to_owned(),
                false,
            ),
            crate::updater::UpdateState::Available(info) => (
                format!("New release ready  ·  {}", info.tag),
                "Update ›".to_owned(),
                true,
            ),
            crate::updater::UpdateState::Downloading { .. } => (
                "Downloading update package…".to_owned(),
                "View ›".to_owned(),
                true,
            ),
            crate::updater::UpdateState::Installing => (
                "Installer ready".to_owned(),
                "View ›".to_owned(),
                true,
            ),
            crate::updater::UpdateState::Failed(_) => (
                "Could not reach GitHub Releases".to_owned(),
                "Retry ›".to_owned(),
                false,
            ),
        };
        let upd_feel = b.feel(Id::new("set-updates"), 16., y, 328., 50., GOLD);
        b.surface_glow(16., y + 25., 328., 48., upd_feel, upd_gold, GOLD);
        b.weight("SST Medium").glow_label(
            24. + upd_feel.hover * 1.5,
            y + 17.,
            210.,
            14.2,
            mix(WHITE, GOLD, upd_feel.glow * 0.82),
            GOLD,
            upd_feel.glow,
            &format!("Walkman  v{}", crate::updater::APP_VERSION),
            false,
        );
        b.label(
            24.,
            y + 36.,
            214.,
            11.2,
            if upd_gold { GOLD } else { DIM },
            &upd_sub,
            false,
        );
        b.weight("SST Bold").label(
            238.,
            y + 25.,
            88.,
            11.8,
            if upd_gold {
                GOLD
            } else {
                mix(rgba(182), GOLD, upd_feel.glow)
            },
            &upd_cta,
            true,
        );
        if upd_feel.clicked {
            if matches!(
                upd_state,
                crate::updater::UpdateState::Available(_)
                    | crate::updater::UpdateState::Downloading { .. }
                    | crate::updater::UpdateState::Installing
            ) {
                self.open_update_modal();
            } else {
                self.check_for_updates(true);
            }
        }
        y += 58.;

        // Section 5: About Walkman & Sony Corporation Attribution
        b.hairline_h(20., y, 320., 26);
        y += 18.;
        b.weight("SST Bold")
            .label(22., y, 316., 11.5, GOLD, "ABOUT WALKMAN", false);
        y += 18.;

        let card_h = 266.;
        b.fill(14., y, 332., card_h, 18., rgba(12));
        b.p.rect_stroke(
            b.rect(14., y, 332., card_h),
            18. * b.s,
            Stroke::new(0.85 * b.s, rgba(28)),
            StrokeKind::Inside,
        );

        let [hw, hh] = self.shell.header.size();
        let mark_w = 50.;
        let mark_h = mark_w * hh as f32 / hw.max(1) as f32;
        b.glow_sprite_blurred(
            &self.shell.header,
            &self.shell.header_blur,
            180.,
            y + 36.,
            mark_w,
            mark_h,
            WHITE,
            GOLD,
            0.55,
        );

        b.weight("SST Bold")
            .text(180., y + 72., 17.5, WHITE, "Walkman");
        b.weight("SST Medium").text(
            180.,
            y + 94.,
            12.,
            GOLD,
            &format!("OpenWalkman  ·  v{}", crate::updater::APP_VERSION),
        );
        b.text(
            180.,
            y + 115.,
            11.8,
            rgba(196),
            "Native Rust bit-transparent audio engine",
        );
        b.text(
            180.,
            y + 132.,
            11.,
            DIM,
            "github.com/ExelecAKL/OpenWalkman",
        );

        b.hairline_h(36., y + 150., 288., 30);

        // Crisp white vector SONY wordmark at the bottom giving full credit to Sony Corporation
        self.icon(
            b,
            "sony_wordmark",
            180.,
            y + 178.,
            96.,
            16.8,
            Color32::from_gray(236),
        );
        b.text(
            180.,
            y + 206.,
            10.6,
            rgba(176),
            "Walkman® heritage, industrial aesthetics, SST typography,",
        );
        b.text(
            180.,
            y + 221.,
            10.6,
            rgba(176),
            "and acoustic craftsmanship credited to Sony Corporation.",
        );
        b.text(
            180.,
            y + 239.,
            10.,
            rgba(126),
            "All Sony trademarks & visual marks belong to Sony Corporation.",
        );
        b.text(
            180.,
            y + 253.,
            10.,
            rgba(126),
            "Independent open-source tribute  ·  Not affiliated with Sony.",
        );

        y += card_h + 18.;
        self.shell.settings_end = y + 20.;
        if self.shell.settings_end > h {
            c.fill(
                355.,
                top + h * self.scroll / self.shell.settings_end,
                2.,
                h * h / self.shell.settings_end,
                1.,
                rgba(56),
            );
        }
        self.mini(c)
    }
}
