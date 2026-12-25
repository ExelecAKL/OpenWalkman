impl App {
    fn rail(&mut self, c: &Canvas, w: f32) {
        // Containerless sidebar with a single subtle feathered hairline divider on the right edge.
        // Zero-redundancy 7-item nav (Albums/Artists/Hi-Res live on Home grid & Library tabs;
        // Sound + Music Control unified under Sound; Music folder moved inside Settings).
        let div = self.entrance(c, w - 8., c.h * 0.5);
        div.hairline_v(w - 8., 22., c.h - 44., 26);
        let mut nav = vec![
            (Home, "Home"),
            (Library, "Library"),
            (Favorites, "Favorites"),
            (Queue, "Play queue"),
        ];
        let split_at = nav.len();
        if PC {
            nav.push((Disc, "Discman"));
        }
        nav.extend([(Connect, "Connect"), (Sound, "Sound"), (Settings, "Settings")]);
        let nav_len = nav.len();
        let footer_reserve = if PC { 132. } else { 86. };
        let height = ((c.h - footer_reserve) / nav_len as f32).clamp(42., 52.);
        let row_y = |i: usize| 28. + i as f32 * height + if i >= split_at { 18. } else { 0. };
        let active_idx = nav
            .iter()
            .position(|(page, _)| match page {
                Home => self.page == Home,
                Library => matches!(
                    self.page,
                    Library
                        | Albums
                        | Artists
                        | HiRes
                        | Genres
                        | Transfers
                        | Directories
                        | Playlists
                        | Collection
                ),
                Favorites => self.page == Favorites,
                Queue => self.page == Queue,
                Disc => self.page == Disc,
                Connect => self.page == Connect,
                Sound => matches!(self.page, Sound | Effects | Headphones | Devices | Volume),
                Settings => matches!(self.page, Settings | Folder),
                _ => self.page == *page,
            });
        // Fluidly gliding gold indicator bar along the left rail edge.
        if let Some(ai) = active_idx {
            let target_y = row_y(ai) + height * 0.5;
            let bar_y = c
                .p
                .ctx()
                .animate_value_with_time(Id::new("rail-active-y"), target_y, 0.24);
            let bar_c = self.entrance(c, 9., bar_y);
            bar_c.ambient_glow(bar_c.at(9., bar_y), 16. * bar_c.s, GOLD, 0.18);
            bar_c.fill(8., bar_y - height * 0.22, 2.6, height * 0.44, 1.3, GOLD);
        }
        for (i, (page, title)) in nav.into_iter().enumerate() {
            let y = row_y(i);
            let rc = &self.entrance(c, w * 0.5, y + height * 0.5);
            if i == split_at {
                rc.hairline_h(16., y - 9., w - 40., 24);
            }
            let on = active_idx == Some(i);
            let feel = rc.feel(Id::new(("rail", i)), 6., y, w - 20., height, GOLD);
            rc.surface_glow(6., y + height * 0.5, w - 20., height, feel, on, GOLD);
            let glow = feel.glow.max(if on { 0.42 } else { 0. });
            let color = if on {
                mix(GOLD, WHITE, feel.glow * 0.24)
            } else {
                mix(Color32::from_gray(214), GOLD, feel.glow * 0.88)
            };
            if page == Home {
                let sc = 1. + feel.hover * 0.08 - feel.press * 0.08 + feel.bounce * 0.08;
                rc.glow_sprite(
                    &self.shell.header,
                    29.,
                    y + height * 0.5,
                    24. * sc,
                    11.55 * sc,
                    mix(WHITE, GOLD, feel.glow * 0.35),
                    GOLD,
                    glow,
                )
            } else {
                self.symbol(rc, 29., y + height * 0.5, page, color, glow);
            }
            rc.weight("SST Medium").glow_label(
                49. + 2.2 * feel.hover,
                y + height / 2.,
                105.,
                14.,
                color,
                GOLD,
                glow,
                title,
                false,
            );
            if feel.clicked {
                self.shell.search.clear();
                if page == Sound {
                    self.open_sound(self.shell.sound_tab);
                } else {
                    self.goto(page);
                }
            }
        }
        // PlayStation DualShock / DualSense controls legend tucked seamlessly in the lower-left rail
        // below Settings (containerless Walkman style, zero floating bottom toast overlap).
        #[cfg(windows)]
        {
            let gp_visible = self.shell.gamepad_mode
                && self.shell.gamepad_snap.connected
                && self.shell.intro.is_none()
                && self.shell.quit_outro.is_none();
            let gp_alpha = c.p.ctx().animate_bool_with_time(
                Id::new("rail-gp-legend-vis"),
                gp_visible,
                0.22,
            );
            if gp_alpha > 0.01 {
                use crate::win_gamepad::btn;
                let snap = self.shell.gamepad_snap;
                let nav_bottom = row_y(nav_len.saturating_sub(1)) + height;
                let footer_top = c.h - 58.;
                let avail_h = footer_top - nav_bottom;
                if avail_h >= 104. {
                    let mut gc = self.entrance(c, w * 0.5, (nav_bottom + footer_top) * 0.5);
                    gc.fade(gp_alpha);
                    let div_y = nav_bottom + 10.;
                    gc.hairline_h(16., div_y, w - 40., 24);

                    let model_tag = match (snap.model, snap.battery_pct) {
                        (Some(m), Some(pct)) => format!(
                            "{} · {}%{}",
                            m.display_name(),
                            pct,
                            if snap.charging { " ⚡" } else { "" }
                        ),
                        (Some(m), None) => m.display_name().to_owned(),
                        _ => "Controller".to_owned(),
                    };
                    gc.weight("SST Bold").label(
                        18.,
                        div_y + 18.,
                        w - 30.,
                        10.6,
                        GOLD,
                        &model_tag,
                        false,
                    );

                    // (glyph_kind, text_key, label, active_now)
                    let items: Vec<(Option<u8>, &str, &str, bool)> = if self.has_modal() {
                        vec![
                            (Some(0), "", "Select", (snap.buttons & btn::CROSS) != 0),
                            (Some(1), "", "Close", (snap.buttons & btn::CIRCLE) != 0),
                            (None, "R-Stick", "Scroll", snap.ry.abs() > 0.16),
                        ]
                    } else {
                        vec![
                            (Some(0), "", "Select", (snap.buttons & btn::CROSS) != 0),
                            (
                                Some(1),
                                "",
                                if self.page == Home { "Hold Quit" } else { "Back" },
                                (snap.buttons & btn::CIRCLE) != 0,
                            ),
                            (
                                Some(2),
                                "",
                                "Play / Pause",
                                (snap.buttons & btn::TRIANGLE) != 0,
                            ),
                            (Some(3), "", "Favorite", (snap.buttons & btn::SQUARE) != 0),
                            (
                                None,
                                "L1 / R1",
                                "Track",
                                (snap.buttons & (btn::L1 | btn::R1)) != 0,
                            ),
                            (
                                None,
                                "L2 / R2",
                                "Volume",
                                snap.l2 > 0.12 || snap.r2 > 0.12,
                            ),
                            (
                                None,
                                "R-Stick",
                                "Scroll",
                                snap.ry.abs() > 0.16 || snap.rx.abs() > 0.55,
                            ),
                        ]
                    };

                    let list_top = div_y + 39.;
                    let row_step = ((footer_top - list_top - 4.) / items.len() as f32)
                        .clamp(17.5, 24.5);
                    let lbl_x = 68.;
                    for (idx, (glyph, key_txt, lbl, lit)) in items.into_iter().enumerate() {
                        let ry = list_top + idx as f32 * row_step;
                        if ry + 8. > footer_top {
                            break;
                        }
                        if let Some(gkind) = glyph {
                            if lit {
                                gc.ambient_glow(gc.at(25., ry), 13. * gc.s, GOLD, 0.28);
                            }
                            draw_ps_glyph(&gc.p, gc.at(25., ry), 7.2 * gc.s, gkind);
                        } else {
                            let kcol = if lit { GOLD } else { rgba(176) };
                            gc.weight("SST Bold").label(
                                18.,
                                ry,
                                46.,
                                10.2,
                                kcol,
                                key_txt,
                                false,
                            );
                        }
                        let lcol = if lit { GOLD } else { rgba(196) };
                        gc.weight("SST Medium").label(
                            lbl_x,
                            ry,
                            w - lbl_x - 14.,
                            11.5,
                            lcol,
                            lbl,
                            false,
                        );
                    }
                }
            }
        }
        // Subtle WMC-style desktop fullscreen toggle + close controls tucked cleanly at the bottom of the rail.
        if PC {
            let fy = c.h - 32.;
            let fc = &self.entrance(c, w * 0.5, fy);
            fc.hairline_h(16., fy - 24., w - 40., 22);
            let is_fs = self.shell.fullscreen;

            // Left: Fullscreen / Windowed toggle
            let fs_feel = fc.feel(Id::new("rail-fs-btn"), 14., fy - 16., 64., 32., GOLD);
            fc.surface_glow(14., fy, 64., 32., fs_feel, false, GOLD);
            let fs_col = mix(rgba(135), GOLD, fs_feel.glow.max(if is_fs { 0.25 } else { 0. }));
            let cx = 46.;
            let cy = fy;
            if is_fs {
                // Inward 4-corner contract icon (exit fullscreen)
                for (dx, dy) in [(-1.0f32, -1.0f32), (1., -1.), (1., 1.), (-1., 1.)] {
                    let tip = fc.at(cx + dx * 2.4, cy + dy * 2.4);
                    let pts = vec![
                        tip + vec2(dx * 4.2, 0.) * fc.s,
                        tip,
                        tip + vec2(0., dy * 4.2) * fc.s,
                    ];
                    fc.p.add(Shape::line(pts, Stroke::new(1.35 * fc.s, fs_col)));
                }
            } else {
                // Outward 4-corner expand icon (enter fullscreen)
                for (dx, dy) in [(-1.0f32, -1.0f32), (1., -1.), (1., 1.), (-1., 1.)] {
                    let corner = fc.at(cx + dx * 6.2, cy + dy * 6.2);
                    let pts = vec![
                        corner - vec2(dx * 4.0, 0.) * fc.s,
                        corner,
                        corner - vec2(0., dy * 4.0) * fc.s,
                    ];
                    fc.p.add(Shape::line(pts, Stroke::new(1.35 * fc.s, fs_col)));
                }
            }
            if fs_feel.clicked {
                let next = !is_fs;
                self.shell.fullscreen = next;
                fc.p.ctx().send_viewport_cmd(ViewportCommand::Fullscreen(next));
            }

            // Right: Quiet Close Walkman button
            let close_feel = fc.feel(Id::new("rail-close-btn"), 86., fy - 16., 64., 32., GOLD);
            fc.surface_glow(86., fy, 64., 32., close_feel, false, Color32::from_rgb(235, 118, 106));
            let cl_col = mix(rgba(135), Color32::from_rgb(245, 146, 134), close_feel.glow);
            let qx = 118.;
            let d = 5.2;
            fc.p.line_segment(
                [fc.at(qx - d, cy - d), fc.at(qx + d, cy + d)],
                Stroke::new(1.4 * fc.s, cl_col),
            );
            fc.p.line_segment(
                [fc.at(qx + d, cy - d), fc.at(qx - d, cy + d)],
                Stroke::new(1.4 * fc.s, cl_col),
            );
            if close_feel.clicked {
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                self.open_quit_modal();
                #[cfg(any(target_os = "android", target_os = "ios"))]
                {
                    self.save();
                    fc.p.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }
    fn symbol(&mut self, c: &Canvas, x: f32, y: f32, page: Page, col: Color32, glow: f32) {
        let (name, size) = match page {
            Home => ("a_asc_location_type_icon_home", 19.),
            Library => ("btn_audio_action_item_transition_to_library_normal", 23.),
            Albums => ("btn_music_library_filter_albums_normal", 21.),
            Artists => ("btn_music_library_filter_artists_normal", 21.),
            Favorites => ("btn_music_library_filter_favorite_normal", 21.),
            HiRes => ("btn_music_library_filter_hi_res_normal", 22.),
            Queue => ("btn_listsort_handle_normal", 23.),
            Devices | Headphones => ("a_mdr_navi_icon_main_inactive", 19.),
            Playlists => ("btn_music_library_filter_playlists_normal", 21.),
            // There is no CD drive or standalone band-adjustment icon in this set.
            Settings => {
                let center = c.at(x, y);
                if glow > 0.02 {
                    c.ambient_glow(center, 22. * c.s, GOLD, 0.16 * glow);
                    let halo = add_glow(GOLD, 0.24 * glow);
                    c.p.circle_stroke(center, 6.2 * c.s, Stroke::new(4.2 * c.s, halo));
                }
                c.p.circle_stroke(center, 6.2 * c.s, Stroke::new(1.7 * c.s, col));
                c.p.circle_stroke(center, 2.25 * c.s, Stroke::new(1.4 * c.s, col));
                for n in 0..8 {
                    let d = Vec2::angled(n as f32 * std::f32::consts::TAU / 8.) * c.s;
                    c.p.line_segment(
                        [center + d * 6., center + d * 8.6],
                        Stroke::new(2.2 * c.s, col),
                    );
                }
                return;
            }
            Disc => {
                if glow > 0.02 {
                    c.ambient_glow(c.at(x, y), 22. * c.s, GOLD, 0.16 * glow);
                    c.p.circle_stroke(
                        c.at(x, y),
                        7.7 * c.s,
                        Stroke::new(4.0 * c.s, add_glow(GOLD, 0.24 * glow)),
                    );
                }
                for r in [7.7, 2.] {
                    c.p.circle_stroke(c.at(x, y), r * c.s, Stroke::new(c.s * 1.35, col));
                }
                c.p.line_segment(
                    [c.at(x + 2., y - 2.), c.at(x + 4.3, y - 4.3)],
                    Stroke::new(c.s * 1.3, col),
                );
                return;
            }
            Connect => {
                let casting = self.shell.connect_active_output.is_some();
                let ink = if casting { GOLD } else { col };
                self.draw_connect_icon(c, x, y, ink, glow, casting);
                return;
            }
            _ => {
                if glow > 0.02 {
                    c.ambient_glow(c.at(x, y), 22. * c.s, GOLD, 0.16 * glow);
                }
                for i in 0..3 {
                    let a = i as f32 * 5. - 5.;
                    if glow > 0.02 {
                        c.circle(x + a, y + if i == 1 { 3. } else { -2. }, 4.2, add_glow(GOLD, 0.26 * glow));
                    }
                    c.fill(x + a - 0.7, y - 7., 1.4, 14., 0.7, col);
                    c.circle(x + a, y + if i == 1 { 3. } else { -2. }, 2., col)
                }
                return;
            }
        };
        let sz = size + glow.min(1.) * 1.8;
        self.glow_icon(c, name, x, y, sz, sz, col, GOLD, glow)
    }
    fn collection(&mut self, key: &'static str, name: String) {
        self.shell.group = (key, name);
        self.shell.search.clear();
        self.goto(Collection)
    }
    fn browse(&mut self, c: &Canvas, w: f32, page: Page, _rail: bool) {
        if page == Home {
            self.home_page(c, w);
            return;
        }
        let title = match page {
            Genres => "Genres",
            Playlists => "Playlists",
            Transfers => "Recent Transfers",
            Directories => "Folders",
            Collection if self.shell.group.0 == "directory" => {
                std::path::Path::new(&self.shell.group.1)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Folder")
            }
            Library => "Library",
            Queue => "Play queue",
            Albums => "Albums",
            Artists => "Artists",
            Collection => self.shell.group.1.as_str(),
            Favorites => "Favorites",
            _ => "Hi-Res",
        }
        .to_string();
        self.arrow(c);
        let mut title_x = 57.;
        if page == Collection && self.shell.group.0 == "artist" {
            if let Some(portrait_path) = self.shell.artist_art.portrait_for(&title) {
                let (ptex, pcols) = self.lib.cover(c.p.ctx(), &portrait_path);
                c.ambient_glow(c.at(68., 29.), 20. * c.s, pcols[0], 0.16);
                c.art(&ptex, 68., 29., 30., 15.);
                c.p.circle_stroke(
                    c.at(68., 29.),
                    15. * c.s,
                    Stroke::new(0.85 * c.s, GOLD.gamma_multiply(0.45)),
                );
                title_x = 91.;
            }
        }
        c.weight("SST Bold").label(
            title_x,
            30.,
            w - 102. - title_x,
            19.,
            WHITE,
            &title,
            false,
        );
        let add_feel = c.glass(w - 73., 29., 17., false);
        self.glow_icon(
            c,
            "btn_import_database_add",
            w - 73.,
            29.,
            22. + add_feel.hover * 1.4 - add_feel.press * 1.4,
            22. + add_feel.hover * 1.4 - add_feel.press * 1.4,
            mix(WHITE, GOLD, add_feel.glow * 0.72),
            GOLD,
            add_feel.glow,
        );
        if add_feel.clicked || c.hit(w - 94., 7., 40., 43.) {
            self.pick()
        }
        let q_feel = c.glass(w - 28., 29., 17., false);
        self.glow_icon(
            c,
            if page == Queue {
                "btn_music_library_filter_all_songs_normal"
            } else {
                "btn_listsort_handle_normal"
            },
            w - 28.,
            29.,
            22. + q_feel.hover * 1.4 - q_feel.press * 1.4,
            22. + q_feel.hover * 1.4 - q_feel.press * 1.4,
            mix(WHITE, GOLD, q_feel.glow * 0.72),
            GOLD,
            q_feel.glow,
        );
        if q_feel.clicked || c.hit(w - 48., 7., 40., 44.) {
            self.goto(if page == Queue { Library } else { Queue })
        }
        if matches!(page, Directories | Playlists) {
            self.lists_page(c, w, page);
            self.mini(c);
            return;
        }
        {
            let mut top = 65.;
            if matches!(page, Library | Albums | Artists | Favorites | HiRes) {
                for (i, (p, name)) in [
                    (Library, "Songs"),
                    (Albums, "Albums"),
                    (Artists, "Artists"),
                    (Favorites, "Favorites"),
                    (HiRes, "Hi-Res"),
                ]
                .into_iter()
                .enumerate()
                {
                    let col = (w - 26.) / 5.;
                    let x = 13. + col * i as f32;
                    let feel = c.feel(Id::new(("tab", i)), x, 60., col, 34., GOLD);
                    if p == page {
                        let focus = c.p.ctx().animate_value_with_time(
                            Id::new("section"),
                            x + col * 0.5,
                            0.30,
                        );
                        c.ambient_ellipse(
                            c.at(focus, 77.),
                            col * 0.62 * c.s,
                            24. * c.s,
                            GOLD,
                            0.18,
                        );
                        c.fill(focus - 9., 92., 18., 1.8, 1., GOLD)
                    } else if feel.glow > 0.01 {
                        c.surface_glow(x, 77., col, 34., feel, false, GOLD);
                    }
                    let tab_glow = feel.glow.max(if p == page { 0.36 } else { 0. });
                    c.glow_text(
                        x + col / 2.,
                        77.,
                        if w < 400. { 11.6 } else { 13. },
                        if p == page {
                            mix(GOLD, WHITE, feel.glow * 0.25)
                        } else {
                            mix(DIM, GOLD, feel.glow * 0.85)
                        },
                        GOLD,
                        tab_glow,
                        name,
                    );
                    if feel.clicked {
                        self.goto(p)
                    }
                }
                top = 104.;
            }
            if page != Queue {
                let sort_w = 102.;
                let pill_w = w - sort_w - 40.;
                let search_feel = c.feel(Id::new("search-box"), 16., top, pill_w, 33., GOLD);
                let focus_t = ease(c.p.ctx().animate_bool_with_time(
                    Id::new("search-focus"),
                    self.shell.searching,
                    0.22,
                ));
                let s_glow = focus_t.max(search_feel.glow * 0.78);
                c.fill(
                    16.,
                    top,
                    pill_w,
                    33.,
                    16.5,
                    mix(rgba(14), Color32::from_rgb(24, 22, 18), focus_t * 0.65),
                );
                c.pill_outline_glow(16., top, pill_w, 33., 16.5, GOLD, s_glow);
                self.glow_icon(
                    c,
                    "btn_music_library_filter_keyword_search_normal",
                    34.,
                    top + 16.5,
                    17.,
                    17.,
                    mix(DIM, GOLD, s_glow.clamp(0., 1.) * 0.88),
                    GOLD,
                    s_glow,
                );
                let ctx = c.p.ctx();
                let key = Id::new("search-songs");
                let edit_w = if self.shell.search.is_empty() {
                    pill_w - 44.
                } else {
                    pill_w - 72.
                };
                let mut ui = Ui::new(
                    ctx.clone(),
                    Id::new("music-filter"),
                    UiBuilder::new().layer_id(c.p.layer_id()).max_rect(c.rect(
                        48.,
                        top + 1.,
                        edit_w,
                        31.,
                    )),
                );
                ui.set_clip_rect(c.rect(48., top, edit_w, 33.));
                let response = ui.put(
                    c.rect(48., top + 1., edit_w, 31.),
                    TextEdit::singleline(&mut self.shell.search)
                        .id(key)
                        .hint_text("Search music, artists, format")
                        .font(FontId::proportional(13. * c.s))
                        .text_color(WHITE)
                        .frame(false)
                        .vertical_align(Align::Center)
                        .margin(0),
                );
                if (self.shell.searching && !response.has_focus() && !response.lost_focus()
                    || c.hit(16., top, 28., 33.))
                    && !self.has_modal()
                {
                    response.request_focus()
                }
                self.shell.searching = response.has_focus();
                if response.changed() {
                    self.scroll = 0.
                }
                if !self.shell.search.is_empty() {
                    let clr_x = 16. + pill_w - 16.;
                    let clr_feel = c.feel(Id::new("search-clear"), clr_x - 16., top, 32., 33., GOLD);
                    self.glow_icon(
                        c,
                        "btn_audio_play_popup_close_normal",
                        clr_x,
                        top + 16.5,
                        22.,
                        22.,
                        mix(rgba(210), GOLD, clr_feel.glow * 0.85),
                        GOLD,
                        clr_feel.glow,
                    );
                    if clr_feel.clicked || c.hit(clr_x - 18., top, 34., 33.) {
                        self.shell.search.clear();
                        response.request_focus();
                        self.shell.searching = true;
                        self.scroll = 0.;
                    }
                }
                // Premium Walkman Sort & Filter button pill (opens full Sort & Filter modal)
                let eff_sort = self.shell.sort.effective(page, self.shell.group.0);
                let eff_filter = self.shell.audio_filter.effective(page);
                let has_active_filter = eff_filter != AudioFilter::All;
                let non_default_sort = eff_sort != SortMode::for_page(page, self.shell.group.0)[0]
                    || self.shell.sort_desc != eff_sort.default_desc();
                let sx = w - sort_w - 16.;
                let sf = c.feel(Id::new("sort-filter-pill"), sx, top, sort_w, 33., GOLD);
                let accent = if has_active_filter {
                    0.85
                } else if non_default_sort {
                    0.48
                } else {
                    0.0
                };
                let pill_glow = sf.glow.max(accent * 0.45);
                c.fill(
                    sx,
                    top,
                    sort_w,
                    33.,
                    16.5,
                    mix(
                        rgba(16),
                        Color32::from_rgb(38, 31, 18),
                        (accent * 0.85 + sf.hover * 0.35).clamp(0., 1.),
                    ),
                );
                c.p.rect_stroke(
                    c.rect(sx, top, sort_w, 33.),
                    16.5 * c.s,
                    Stroke::new(
                        0.85 * c.s,
                        mix(rgba(40), GOLD, pill_glow.clamp(0., 1.)),
                    ),
                    StrokeKind::Inside,
                );
                // Crisp geometric 3-bar sort icon on left
                let ix = sx + 12.;
                let iy = top + 16.5;
                let icon_col = if has_active_filter || non_default_sort {
                    mix(GOLD, WHITE, sf.glow * 0.25)
                } else {
                    mix(rgba(195), GOLD, sf.glow * 0.85)
                };
                for (bi, bw) in [(0, 10.5f32), (1, 7.2), (2, 4.2)] {
                    let by = iy - 3.6 + bi as f32 * 3.6;
                    c.fill(ix, by - 0.65, bw, 1.3, 0.65, icon_col);
                }
                let sort_lbl = eff_sort.pill_label(page, self.shell.sort_desc);
                c.weight("SST Medium").glow_label(
                    sx + 27.,
                    top + 16.5,
                    sort_w - if has_active_filter { 40. } else { 32. },
                    11.8,
                    if has_active_filter || non_default_sort {
                        mix(GOLD, WHITE, sf.glow * 0.25)
                    } else {
                        mix(WHITE, GOLD, sf.glow * 0.72)
                    },
                    GOLD,
                    sf.glow,
                    &sort_lbl,
                    false,
                );
                if has_active_filter {
                    c.ambient_glow(c.at(sx + sort_w - 11., top + 16.5), 9. * c.s, GOLD, 0.38);
                    c.circle(sx + sort_w - 11., top + 16.5, 3.0, GOLD);
                }
                if sf.clicked {
                    self.open_sort_modal(page);
                }
                top += 42.;

                // Compact active filter chip banner when an audio filter is applied
                if has_active_filter {
                    let chip_lbl = format!("Filter  ·  {}", eff_filter.label());
                    c.fill(
                        16.,
                        top,
                        126.,
                        24.,
                        12.,
                        Color32::from_rgba_unmultiplied(245, 206, 121, 24),
                    );
                    c.p.rect_stroke(
                        c.rect(16., top, 126., 24.),
                        12. * c.s,
                        Stroke::new(0.75 * c.s, GOLD.gamma_multiply(0.55)),
                        StrokeKind::Inside,
                    );
                    c.weight("SST Medium").label(
                        27.,
                        top + 12.,
                        106.,
                        11.0,
                        GOLD,
                        &chip_lbl,
                        false,
                    );
                    let clr_f = c.feel(Id::new("clear-audio-filter"), 148., top, 54., 24., GOLD);
                    c.weight("SST Medium").glow_label(
                        152.,
                        top + 12.,
                        48.,
                        11.0,
                        mix(DIM, GOLD, clr_f.glow * 0.85),
                        GOLD,
                        clr_f.glow,
                        "Clear",
                        false,
                    );
                    if clr_f.clicked {
                        self.shell.audio_filter = AudioFilter::All;
                        self.scroll = 0.;
                        self.shell.scroll_main.reset();
                    }
                    top += 31.;
                }
            } else {
                if self.shell.connect_active_output.is_some() {
                    let bottom = c.h - if self.shell.wide { 22. } else { 86. };
                    self.render_remote_queue_rows(c, w, top, bottom);
                    self.mini(c);
                    return;
                }
                if self.shell.connect_shared_queue.is_some() {
                    let bottom = c.h - if self.shell.wide { 22. } else { 86. };
                    self.render_local_shared_queue_rows(c, w, top, bottom);
                    self.mini(c);
                    return;
                }
                // Play Queue compact header bar: track count + drag hint + Clear button.
                let q_len = self.q["order"]
                    .as_array()
                    .map(|a| a.len())
                    .unwrap_or(0);
                c.label(
                    18.,
                    top + 16.,
                    w - 110.,
                    12.,
                    DIM,
                    &if q_len <= 1 {
                        format!("{q_len} track in queue")
                    } else {
                        format!("{q_len} tracks  ·  Drag handle to reorder")
                    },
                    false,
                );
                if q_len > 1 && self.pill(c, w - 82., top + 1., 66., 30., "Clear") {
                    self.q = self
                        .queue
                        .update(&json!({"op":"load","id":self.id,"items":[self.id]}));
                    self.sync_bg_deck();
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.save();
                    self.notice("Queue cleared");
                }
                top += 39.;
            }
            let u = ease(((self.time - self.navigated) / 0.32) as f32);
            let mut rows = c.shift(0., (1. - u) * 10.);
            rows.fade(u);
            self.rows(
                &rows,
                w,
                top,
                c.h - if self.shell.wide { 22. } else { 86. },
                page,
            );
        }
        self.mini(c);
    }
    fn rows(&mut self, c: &Canvas, w: f32, top: f32, bottom: f32, page: Page) {
        let group = match page {
            Genres => Some("genre"),
            Albums => Some("album"),
            Artists => Some("artist"),
            _ => None,
        };
        let eff_sort = self.shell.sort.effective(page, self.shell.group.0);
        let eff_filter = self.shell.audio_filter.effective(page);
        let partner_linked = self.active_handover_partner().is_some();
        let peer_lib_sig = if partner_linked {
            self.shell
                .connect_peer_library
                .2
                .wrapping_mul(31)
                .wrapping_add(self.shell.connect_peer_library.3.len() as u64)
        } else {
            0
        };
        let cache_key = (
            page as u8,
            self.lib.songs.len(),
            eff_sort as u8,
            self.shell.sort_desc,
            eff_filter as u8,
            self.shell.search.clone(),
            self.shell.group.0,
            self.shell.group.1.clone(),
            self.shell.list_rev,
            peer_lib_sig,
        );
        if self.shell.row_cache.key != cache_key {
            let tokens: Vec<String> = self
                .shell
                .search
                .split_whitespace()
                .map(|t| t.to_lowercase())
                .collect();
            let matches_query = |s: &Song| -> bool {
                if tokens.is_empty() {
                    return true;
                }
                let hay = format!(
                    "{} {} {} {} {} {} {} {} {}",
                    s.text("title"),
                    s.text("artist"),
                    s.text("album"),
                    s.info["album_artist"].as_str().unwrap_or(""),
                    s.text("genre"),
                    s.info["composer"].as_str().unwrap_or(""),
                    s.info["label"].as_str().unwrap_or(""),
                    s.info["date"].as_str().unwrap_or(""),
                    s.label(),
                )
                .to_lowercase();
                tokens.iter().all(|tok| hay.contains(tok))
            };
            let matches_remote_query = |ri: &crate::connect::RemoteLibraryItem| -> bool {
                if tokens.is_empty() {
                    return true;
                }
                let hay = format!(
                    "{} {} {} {} {}",
                    ri.title, ri.artist, ri.album, ri.genre, ri.format
                )
                .to_lowercase();
                tokens.iter().all(|tok| hay.contains(tok))
            };
            let allow_merge = partner_linked
                && !self.shell.connect_peer_library.3.is_empty()
                && matches!(page, Library | HiRes | Albums | Artists | Genres)
                || (partner_linked
                    && !self.shell.connect_peer_library.3.is_empty()
                    && page == Collection
                    && matches!(self.shell.group.0, "album" | "artist" | "genre"));

            let mut items: Vec<BrowseEntry> = if page == Queue {
                self.q["order"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_u64().map(|id| BrowseEntry::Local(id as usize)))
                    .collect()
            } else if page == Collection && self.shell.group.0 == "list" {
                let reverse: HashMap<_, _> = self
                    .lib
                    .songs
                    .iter()
                    .enumerate()
                    .map(|(id, t)| (&t.path, id))
                    .collect();
                self.shell
                    .lists
                    .iter()
                    .find(|(name, _)| name == &self.shell.group.1)
                    .into_iter()
                    .flat_map(|(_, paths)| paths)
                    .filter_map(|p| reverse.get(p).copied())
                    .filter(|&id| {
                        let s = &self.lib.songs[id];
                        eff_filter.matches(s) && matches_query(s)
                    })
                    .map(BrowseEntry::Local)
                    .collect()
            } else {
                let local_ids: Vec<usize> = self
                    .lib
                    .songs
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, s)| {
                        (match page {
                            Favorites => s.favorite,
                            HiRes => s.info["hires"] == true || s.bits() == 1,
                            Collection if self.shell.group.0 == "directory" => {
                                s.path.parent() == Some(std::path::Path::new(&self.shell.group.1))
                            }
                            Collection if self.shell.group.0 == "artist" => {
                                s.text("artist").eq_ignore_ascii_case(&self.shell.group.1)
                                    || credits(s.text("artist"))
                                        .iter()
                                        .any(|c| c.eq_ignore_ascii_case(&self.shell.group.1))
                            }
                            Collection => s.text(self.shell.group.0).eq_ignore_ascii_case(&self.shell.group.1),
                            Transfers => !s.path.starts_with(self.lib.root.join("demo")),
                            _ => true,
                        }) && eff_filter.matches(s)
                            && matches_query(s)
                    })
                    .map(|(i, _)| i)
                    .collect();
                if allow_merge {
                    // Audiophile quality-first deduplication across local + partner collections!
                    // Whenever BOTH devices have the same song, automatically pick the highest-res
                    // master (e.g., PC 24-bit/DSD beats Phone 16-bit/MP3); equal quality stays local.
                    let mut merged: Vec<BrowseEntry> = Vec::with_capacity(
                        local_ids.len() + self.shell.connect_peer_library.3.len(),
                    );
                    let mut key_slot: HashMap<(String, String), (usize, u64)> =
                        HashMap::with_capacity(local_ids.len());
                    for sid in local_ids {
                        let s = &self.lib.songs[sid];
                        let k = (
                            crate::connect::normalize_track_key(s.text("title")),
                            crate::connect::normalize_track_key(s.text("artist")),
                        );
                        let q = Self::song_connect_quality(s);
                        if !k.0.is_empty() && !k.1.is_empty() {
                            if let Some(&(slot, old_q)) = key_slot.get(&k) {
                                if q > old_q {
                                    merged[slot] = BrowseEntry::Local(sid);
                                    key_slot.insert(k, (slot, q));
                                }
                                continue;
                            }
                            let slot = merged.len();
                            merged.push(BrowseEntry::Local(sid));
                            key_slot.insert(k, (slot, q));
                        } else {
                            merged.push(BrowseEntry::Local(sid));
                        }
                    }
                    for (ridx, ri) in self.shell.connect_peer_library.3.iter().enumerate() {
                        let page_ok = match page {
                            HiRes => ri.hires || ri.bits == 1,
                            Collection if self.shell.group.0 == "artist" => {
                                ri.artist.eq_ignore_ascii_case(&self.shell.group.1)
                                    || credits(&ri.artist)
                                        .iter()
                                        .any(|c| c.eq_ignore_ascii_case(&self.shell.group.1))
                            }
                            Collection if self.shell.group.0 == "album" => {
                                ri.album.eq_ignore_ascii_case(&self.shell.group.1)
                            }
                            Collection if self.shell.group.0 == "genre" => {
                                ri.genre.eq_ignore_ascii_case(&self.shell.group.1)
                            }
                            _ => true,
                        };
                        if !page_ok
                            || !eff_filter.matches_remote(ri)
                            || !matches_remote_query(ri)
                        {
                            continue;
                        }
                        let k = (
                            crate::connect::normalize_track_key(&ri.title),
                            crate::connect::normalize_track_key(&ri.artist),
                        );
                        let rq = crate::connect::audio_quality_score(
                            &ri.format,
                            ri.bits,
                            ri.rate,
                            ri.hires,
                        );
                        if !k.0.is_empty() && !k.1.is_empty() {
                            if let Some(&(slot, old_q)) = key_slot.get(&k) {
                                // Strictly better partner master replaces lower-res local copy!
                                if rq > old_q {
                                    merged[slot] = BrowseEntry::Remote(ridx);
                                    key_slot.insert(k, (slot, rq));
                                }
                            } else {
                                let slot = merged.len();
                                merged.push(BrowseEntry::Remote(ridx));
                                key_slot.insert(k, (slot, rq));
                            }
                        } else {
                            merged.push(BrowseEntry::Remote(ridx));
                        }
                    }
                    merged
                } else {
                    local_ids.into_iter().map(BrowseEntry::Local).collect()
                }
            };
            if page == Transfers {
                items.sort_by_key(|e| {
                    let added = e
                        .local_id()
                        .map(|id| self.lib.songs[id].info["added"].as_u64().unwrap_or_default())
                        .unwrap_or(0);
                    std::cmp::Reverse(added)
                });
                items.truncate(TRANSFER_COUNT);
            }
            let songs_ref = &self.lib.songs;
            let peer_ref = &self.shell.connect_peer_library.3;
            let e_title = |e: BrowseEntry| -> &str {
                match e {
                    BrowseEntry::Local(i) => songs_ref[i].text("title"),
                    BrowseEntry::Remote(i) => peer_ref[i].title.as_str(),
                }
            };
            let e_artist = |e: BrowseEntry| -> &str {
                match e {
                    BrowseEntry::Local(i) => songs_ref[i].text("artist"),
                    BrowseEntry::Remote(i) => peer_ref[i].artist.as_str(),
                }
            };
            let e_album = |e: BrowseEntry| -> &str {
                match e {
                    BrowseEntry::Local(i) => songs_ref[i].text("album"),
                    BrowseEntry::Remote(i) => peer_ref[i].album.as_str(),
                }
            };
            let e_genre = |e: BrowseEntry| -> &str {
                match e {
                    BrowseEntry::Local(i) => songs_ref[i].text("genre"),
                    BrowseEntry::Remote(i) => peer_ref[i].genre.as_str(),
                }
            };
            let e_year = |e: BrowseEntry| -> u64 {
                match e {
                    BrowseEntry::Local(i) => songs_ref[i].info["year"].as_u64().unwrap_or(0),
                    BrowseEntry::Remote(i) => peer_ref[i].year,
                }
            };
            let e_disc = |e: BrowseEntry| -> u64 {
                match e {
                    BrowseEntry::Local(i) => songs_ref[i].info["disc_number"].as_u64().unwrap_or(1),
                    BrowseEntry::Remote(i) => peer_ref[i].disc_number.max(1),
                }
            };
            let e_track = |e: BrowseEntry| -> u64 {
                match e {
                    BrowseEntry::Local(i) => songs_ref[i].info["track_number"]
                        .as_u64()
                        .unwrap_or(u64::MAX),
                    BrowseEntry::Remote(i) => {
                        if peer_ref[i].track_number == 0 {
                            u64::MAX
                        } else {
                            peer_ref[i].track_number
                        }
                    }
                }
            };
            let e_dur = |e: BrowseEntry| -> f64 {
                match e {
                    BrowseEntry::Local(i) => songs_ref[i].duration(),
                    BrowseEntry::Remote(i) => peer_ref[i].duration_s,
                }
            };
            let e_qual = |e: BrowseEntry| -> u64 {
                match e {
                    BrowseEntry::Local(i) => Self::song_connect_quality(&songs_ref[i]),
                    BrowseEntry::Remote(i) => {
                        let ri = &peer_ref[i];
                        crate::connect::audio_quality_score(&ri.format, ri.bits, ri.rate, ri.hires)
                    }
                }
            };

            let desc = self.shell.sort_desc;
            let mut people = Vec::new();
            let mut counts = Vec::new();
            let mut group_labels = Vec::new();
            if page == Artists {
                let mut map: HashMap<String, (BrowseEntry, String, usize, usize)> = HashMap::new();
                for (ord, &entry) in items.iter().enumerate() {
                    for name in credits(e_artist(entry)) {
                        let key = name.to_lowercase();
                        map.entry(key)
                            .and_modify(|e| {
                                e.2 += 1;
                                // Prefer a local representative so local cover art displays when available!
                                if matches!(e.0, BrowseEntry::Remote(_))
                                    && matches!(entry, BrowseEntry::Local(_))
                                {
                                    e.0 = entry;
                                }
                            })
                            .or_insert((entry, name.to_string(), 1, ord));
                    }
                }
                let mut entries: Vec<(BrowseEntry, String, usize, usize)> =
                    map.into_values().collect();
                match eff_sort {
                    SortMode::Added => entries.sort_by_key(|e| e.3),
                    SortMode::Title => {
                        entries.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                    }
                    SortMode::Tracks => entries.sort_by(|a, b| {
                        a.2.cmp(&b.2)
                            .then_with(|| b.1.to_lowercase().cmp(&a.1.to_lowercase()))
                    }),
                    _ => {}
                }
                if (eff_sort == SortMode::Added && !desc) || (eff_sort != SortMode::Added && desc) {
                    entries.reverse();
                }
                items = Vec::with_capacity(entries.len());
                for (entry, name, cnt, _) in entries {
                    items.push(entry);
                    people.push(name);
                    counts.push(cnt);
                }
            } else if let Some(g) = group {
                struct GroupEntry {
                    rep: BrowseEntry,
                    label: String,
                    name_lc: String,
                    artist_lc: String,
                    count: usize,
                    max_quality: u64,
                    max_year: u64,
                    first_ord: usize,
                }
                let mut map: HashMap<String, GroupEntry> = HashMap::new();
                for (ord, &entry) in items.iter().enumerate() {
                    let gname = if g == "genre" {
                        e_genre(entry)
                    } else {
                        e_album(entry)
                    };
                    let gkey = gname.to_lowercase();
                    let qscore = e_qual(entry);
                    let yr = e_year(entry);
                    map.entry(gkey)
                        .and_modify(|e| {
                            e.count += 1;
                            if qscore > e.max_quality {
                                e.max_quality = qscore;
                            }
                            if yr > e.max_year {
                                e.max_year = yr;
                            }
                            if matches!(e.rep, BrowseEntry::Remote(_))
                                && matches!(entry, BrowseEntry::Local(_))
                            {
                                e.rep = entry;
                            }
                        })
                        .or_insert_with(|| {
                            let art_key = match entry {
                                BrowseEntry::Local(i) => songs_ref[i].info["album_artist"]
                                    .as_str()
                                    .filter(|x| !x.is_empty())
                                    .unwrap_or_else(|| songs_ref[i].text("artist"))
                                    .to_lowercase(),
                                BrowseEntry::Remote(i) => peer_ref[i].artist.to_lowercase(),
                            };
                            GroupEntry {
                                rep: entry,
                                label: gname.to_owned(),
                                name_lc: gname.to_lowercase(),
                                artist_lc: art_key,
                                count: 1,
                                max_quality: qscore,
                                max_year: yr,
                                first_ord: ord,
                            }
                        });
                }
                let mut entries: Vec<GroupEntry> = map.into_values().collect();
                match eff_sort {
                    SortMode::Added => entries.sort_by_key(|e| e.first_ord),
                    SortMode::Title => entries.sort_by(|a, b| a.name_lc.cmp(&b.name_lc)),
                    SortMode::Artist => entries.sort_by(|a, b| {
                        a.artist_lc
                            .cmp(&b.artist_lc)
                            .then_with(|| a.name_lc.cmp(&b.name_lc))
                    }),
                    SortMode::Year => entries.sort_by(|a, b| {
                        a.max_year
                            .cmp(&b.max_year)
                            .then_with(|| a.name_lc.cmp(&b.name_lc))
                    }),
                    SortMode::Tracks => entries.sort_by(|a, b| {
                        a.count
                            .cmp(&b.count)
                            .then_with(|| b.name_lc.cmp(&a.name_lc))
                    }),
                    SortMode::Quality => entries.sort_by(|a, b| {
                        a.max_quality
                            .cmp(&b.max_quality)
                            .then_with(|| b.name_lc.cmp(&a.name_lc))
                    }),
                    _ => entries.sort_by_key(|e| e.first_ord),
                }
                if (eff_sort == SortMode::Added && !desc) || (eff_sort != SortMode::Added && desc) {
                    entries.reverse();
                }
                items = Vec::with_capacity(entries.len());
                for e in entries {
                    items.push(e.rep);
                    counts.push(e.count);
                    group_labels.push(e.label);
                }
            } else if page != Queue {
                match eff_sort {
                    SortMode::Added => {
                        if !desc {
                            items.reverse();
                        }
                    }
                    SortMode::Title => {
                        items.sort_by_cached_key(|&e| e_title(e).to_lowercase());
                        if desc {
                            items.reverse();
                        }
                    }
                    SortMode::Artist => {
                        items.sort_by_cached_key(|&e| {
                            (
                                e_artist(e).to_lowercase(),
                                e_album(e).to_lowercase(),
                                e_title(e).to_lowercase(),
                            )
                        });
                        if desc {
                            items.reverse();
                        }
                    }
                    SortMode::Album => {
                        items.sort_by_cached_key(|&e| {
                            (
                                e_album(e).to_lowercase(),
                                e_disc(e),
                                e_track(e),
                                e_title(e).to_lowercase(),
                            )
                        });
                        if desc {
                            items.reverse();
                        }
                    }
                    SortMode::TrackNo => {
                        items.sort_by_cached_key(|&e| {
                            (e_disc(e), e_track(e), e_title(e).to_lowercase())
                        });
                        if desc {
                            items.reverse();
                        }
                    }
                    SortMode::Year => {
                        items.sort_by_cached_key(|&e| {
                            (e_year(e), e_album(e).to_lowercase(), e_track(e))
                        });
                        if desc {
                            items.reverse();
                        }
                    }
                    SortMode::Duration => {
                        items.sort_by(|&a, &b| e_dur(a).total_cmp(&e_dur(b)));
                        if desc {
                            items.reverse();
                        }
                    }
                    SortMode::Quality => {
                        items.sort_by_key(|&e| e_qual(e));
                        if desc {
                            items.reverse();
                        }
                    }
                    SortMode::Tracks => {}
                }
            }
            self.shell.row_cache.key = cache_key;
            self.shell.row_cache.items = items;
            self.shell.row_cache.people = people;
            self.shell.row_cache.counts = counts;
            self.shell.row_cache.group_labels = group_labels;
        }
        let item_count = self.shell.row_cache.items.len();
        if page == Transfers && item_count == 0 && self.shell.search.is_empty() {
            c.label(
                15.,
                top + 58.,
                w - 30.,
                15.,
                DIM,
                "Your latest imports will appear here.",
                true,
            );
            if self.pill(
                c,
                w / 2. - 110.,
                top + 91.,
                220.,
                39.,
                "Choose music folder",
            ) {
                self.goto(Folder)
            }
            return;
        }
        if item_count == 0 {
            c.text(w / 2., top + 60., 16., DIM, "No matching music");
            return;
        }
        let grid = group.is_some();
        let cols = if grid {
            (w / 145.).floor().max(2.) as usize
        } else {
            1
        };
        let cw = (w - 22.) / cols as f32;
        let height = if grid { cw + 46. } else { 60. };
        let max_scroll = (item_count.div_ceil(cols) as f32 * height - bottom + top).max(0.);
        let dragging_queue = page == Queue && self.shell.queue_drag.is_some();
        let dt = c.p.ctx().input(|i| i.stable_dt.clamp(0.001, 0.045));
        if let Some((_, ref mut dy)) = self.shell.queue_drop_settle {
            *dy *= (-19. * dt).exp();
            if dy.abs() < 0.35 {
                self.shell.queue_drop_settle = None;
            }
        }
        if dragging_queue {
            // Smooth proportional auto-scroll when dragging near top or bottom edges.
            let zone = 46.;
            if c.pointer.y < top + zone {
                let k = ((top + zone - c.pointer.y) / zone).clamp(0., 1.);
                self.scroll = (self.scroll - (140. + 320. * k * k) * dt).max(0.);
            } else if c.pointer.y > bottom - zone {
                let k = ((c.pointer.y - (bottom - zone)) / zone).clamp(0., 1.);
                self.scroll = (self.scroll + (140. + 320. * k * k) * dt).min(max_scroll);
            }
            self.shell.scroll_main.offset = self.scroll;
            self.shell.scroll_main.vel = 0.;
            self.shell.scroll_main.target = None;
            if let Some(ref mut qd) = self.shell.queue_drag {
                qd.lift_t = (qd.lift_t + dt / 0.16).min(1.0);
                let goal_y = (c.pointer.y - qd.grab_offset_y).clamp(top - 6., bottom - height + 6.);
                qd.drag_y += (goal_y - qd.drag_y) * (1. - (-32. * dt).exp());
                let new_target = (((qd.drag_y + height * 0.5 + self.scroll - top) / height).floor() as isize)
                    .clamp(0, (item_count.saturating_sub(1)) as isize)
                    as usize;
                if new_target != qd.target {
                    qd.target = new_target;
                    #[cfg(target_os = "android")]
                    crate::android_bt::haptic();
                }
            }
        } else {
            self.shell.scroll_main.offset = self.scroll;
            self.scroll = self.shell.scroll_main.step(
                c.p.ctx(),
                c.inside(0., top, w, bottom - top),
                c.held,
                c.s,
                max_scroll,
                self.time,
            );
        }
        let mut area = c.clone();
        // Clip strictly vertically to scroll bounds; widen horizontal clip so glows never slice at edges.
        area.p = c.p.with_clip_rect(Rect::from_min_max(
            pos2(c.pane.left(), c.at(0., top).y),
            pos2(c.pane.right(), c.at(0., bottom).y),
        ));
        let (just_pressed, right_click) = c
            .p
            .ctx()
            .input(|i| (i.pointer.primary_pressed(), i.pointer.secondary_clicked()));
        if just_pressed {
            self.shell.hold_consumed = false;
        }
        let mut chosen: Option<(usize, BrowseEntry)> = None;
        let mut open_menu: Option<(usize, Option<usize>)> = None;
        let mut toggle_fav: Option<usize> = None;
        let in_list = c.inside(0., top, w, bottom - top);
        let drag_snap = if page == Queue { self.shell.queue_drag } else { None };
        // Draw subtle recessed magnetic landing slot behind parting rows while dragging!
        if let Some(qd) = drag_snap {
            let slot_top = top + qd.target as f32 * height - self.scroll;
            if slot_top + height > top && slot_top < bottom {
                let lift = ease(qd.lift_t);
                area.fill(
                    13.,
                    slot_top + 4.,
                    cw - 4.,
                    height - 8.,
                    10.,
                    Color32::from_rgba_unmultiplied(245, 206, 121, (14. * lift) as u8),
                );
                area.p.rect_stroke(
                    area.rect(13., slot_top + 4., cw - 4., height - 8.),
                    10. * area.s,
                    Stroke::new(0.9 * area.s, GOLD.gamma_multiply(0.32 * lift)),
                    StrokeKind::Inside,
                );
            }
        }
        let skip_n = ((self.scroll / height) as usize * cols).min(item_count);
        for n in skip_n..item_count {
            let base_y = top + (n / cols) as f32 * height - self.scroll;
            if base_y > bottom + height {
                break;
            }
            if drag_snap.is_some_and(|qd| qd.from == n) {
                continue; // Rendered LAST on top as the elevated floating card!
            }
            let entry = self.shell.row_cache.items[n];
            // Smooth spring-animated row parting during queue drag + post-drop settle!
            let shift_y = if let Some(qd) = drag_snap {
                let goal = if qd.from < qd.target && n > qd.from && n <= qd.target {
                    -height
                } else if qd.from > qd.target && n >= qd.target && n < qd.from {
                    height
                } else {
                    0.
                };
                c.p.ctx()
                    .animate_value_with_time(Id::new(("q-shift", entry)), goal, 0.19)
            } else {
                // Keep animation state snapped back to 0 when not dragging
                let _ = c
                    .p
                    .ctx()
                    .animate_value_with_time(Id::new(("q-shift", entry)), 0., 0.01);
                if page == Queue {
                    self.shell
                        .queue_drop_settle
                        .and_then(|(dst, dy)| (dst == n).then_some(dy))
                        .unwrap_or(0.)
                } else {
                    0.
                }
            };
            let y = base_y + shift_y;
            if y > bottom || y + height < top - 4. {
                continue;
            }
            let x = 11. + (n % cols) as f32 * cw;
            let key: PathBuf = if page == Artists {
                let artist_name = self.shell.row_cache.people[n].clone();
                self.shell
                    .artist_art
                    .portrait_for(&artist_name)
                    .unwrap_or_else(|| match entry {
                        BrowseEntry::Local(id) => self.lib.songs[id].cover.clone(),
                        BrowseEntry::Remote(_) => PathBuf::new(),
                    })
            } else {
                match entry {
                    BrowseEntry::Local(id) => self.lib.songs[id].cover.clone(),
                    BrowseEntry::Remote(ridx) => {
                        let alb = self
                            .shell
                            .connect_peer_library
                            .3
                            .get(ridx)
                            .map(|ri| ri.album.as_str())
                            .unwrap_or("");
                        if !alb.is_empty() {
                            self.lib
                                .songs
                                .iter()
                                .find(|s| {
                                    s.text("album").eq_ignore_ascii_case(alb)
                                        && !s.cover.as_os_str().is_empty()
                                })
                                .map(|s| s.cover.clone())
                                .unwrap_or_default()
                        } else {
                            PathBuf::new()
                        }
                    }
                }
            };
            let (tex, colors) = self.lib.cover(c.p.ctx(), &key);
            let active = match entry {
                BrowseEntry::Local(id) => {
                    self.shell.connect_active_output.is_none()
                        && self.shell.connect_incoming_stream.is_none()
                        && !self.idle_session()
                        && id == self.id
                }
                BrowseEntry::Remote(ridx) => self
                    .shell
                    .connect_peer_library
                    .3
                    .get(ridx)
                    .is_some_and(|ri| {
                        let nt = crate::connect::normalize_track_key(&ri.title);
                        if let Some((_, _, ref rst, _)) = self.active_remote_state() {
                            !nt.is_empty() && crate::connect::normalize_track_key(&rst.title) == nt
                        } else if let Some(ref ls) = self.shell.connect_incoming_stream {
                            !nt.is_empty() && crate::connect::normalize_track_key(&ls.title) == nt
                        } else {
                            false
                        }
                    }),
            };
            let mut area = area.clone();
            let visibility = ((y + height - top).min(bottom - y) / (height * 0.72)).clamp(0., 1.);
            area.fade(ease(visibility));
            if let Some(k) = group {
                let focus = self.album_pulse(
                    &area,
                    x + cw / 2.,
                    y + cw / 2.,
                    cw - 13.,
                    colors,
                    Id::new(("grid-art", n % 128)),
                );
                let art_feel = focus.feel;
                let lift = art_feel.hover * 2.2 - art_feel.press * 2.4 + art_feel.bounce * 2.4;
                let draw_sz = cw - 13. + lift;
                let draw_cy = y + cw / 2. - art_feel.hover * 2.;
                area.art(&tex, x + cw / 2., draw_cy, draw_sz, 7.);
                focus.rim(&area, x + cw / 2., draw_cy, draw_sz, 7.);
                let title_text = if page == Artists {
                    self.shell.row_cache.people[n].clone()
                } else if let Some(lbl) = self.shell.row_cache.group_labels.get(n) {
                    lbl.clone()
                } else {
                    match entry {
                        BrowseEntry::Local(id) => self.lib.songs[id].text(k).to_owned(),
                        BrowseEntry::Remote(ridx) => self
                            .shell
                            .connect_peer_library
                            .3
                            .get(ridx)
                            .map(|ri| {
                                if k == "genre" {
                                    ri.genre.clone()
                                } else {
                                    ri.album.clone()
                                }
                            })
                            .unwrap_or_default(),
                    }
                };
                area.weight("SST Medium").glow_label(
                    x + 6.,
                    y + cw + 9.,
                    cw - 12.,
                    13.5,
                    mix(WHITE, GOLD, art_feel.glow * 0.85),
                    GOLD,
                    art_feel.glow,
                    &title_text,
                    false,
                );
                let cnt = self.shell.row_cache.counts.get(n).copied().unwrap_or(1);
                let sub_line = if page == Albums {
                    let art = match entry {
                        BrowseEntry::Local(id) => {
                            let s = &self.lib.songs[id];
                            s.info["album_artist"]
                                .as_str()
                                .filter(|v| !v.is_empty())
                                .unwrap_or_else(|| s.text("artist"))
                                .to_owned()
                        }
                        BrowseEntry::Remote(ridx) => self
                            .shell
                            .connect_peer_library
                            .3
                            .get(ridx)
                            .map(|ri| ri.artist.clone())
                            .unwrap_or_default(),
                    };
                    format!("{}  ·  {} {}", format_artists(&art), cnt, if cnt == 1 { "track" } else { "tracks" })
                } else {
                    format!("{cnt} {}", if cnt == 1 { "track" } else { "tracks" })
                };
                area.label(
                    x + 6.,
                    y + cw + 25.,
                    cw - 12.,
                    11.2,
                    DIM,
                    &sub_line,
                    false,
                );
                if art_feel.clicked || (in_list && c.hit(x, y, cw, height)) {
                    chosen = Some((n, entry))
                }
            } else {
                let is_queue = page == Queue;
                let row_ctx = if is_queue || (page == Collection && self.shell.group.0 == "list") {
                    Some(n)
                } else {
                    None
                };
                let feel = if dragging_queue {
                    Feel::default()
                } else {
                    area.feel(Id::new(("row-hover", n % 128)), x, y, cw, height, GOLD)
                };
                area.surface_glow(x, y + height * 0.5, cw, height, feel, active, GOLD);
                let row_glow = feel.glow.max(if active { 0.32 } else { 0. });
                if active {
                    area.ambient_glow(area.at(x + 1., y + 30.), 16. * area.s, GOLD, 0.24);
                    area.fill(x, y + 16., 2., 28., 1., GOLD)
                }
                let mut left_shift = 0.;
                if is_queue {
                    let handle_feel = area.feel(
                        Id::new(("q-handle", n % 128)),
                        x - 2.,
                        y + 4.,
                        32.,
                        52.,
                        GOLD,
                    );
                    let hg = handle_feel.glow;
                    self.glow_icon(
                        &area,
                        "btn_listsort_handle_normal",
                        x + 14.,
                        y + 30.,
                        21. + hg * 1.6,
                        21. + hg * 1.6,
                        mix(rgba(155), GOLD, hg.max(feel.glow * 0.45)),
                        GOLD,
                        hg,
                    );
                    if in_list
                        && just_pressed
                        && self.shell.queue_drag.is_none()
                        && c.inside(x - 4., y, 36., height)
                    {
                        self.shell.queue_drag = Some(QueueDrag {
                            from: n,
                            target: n,
                            grab_offset_y: (c.pointer.y - y).clamp(8., height - 8.),
                            drag_y: y,
                            lift_t: 0.,
                        });
                        self.shell.hold_row = None;
                        #[cfg(target_os = "android")]
                        crate::android_bt::haptic();
                    }
                    left_shift = 24.;
                }
                let (row_title, row_artist_raw, row_album, row_dur, row_fmt, row_hires, local_id_opt) =
                    match entry {
                        BrowseEntry::Local(id) => {
                            let s = &self.lib.songs[id];
                            (
                                s.text("title").to_owned(),
                                s.text("artist").to_owned(),
                                s.text("album").to_owned(),
                                s.duration(),
                                s.text("format").to_owned(),
                                s.info["hires"] == true || s.bits() == 1,
                                Some(id),
                            )
                        }
                        BrowseEntry::Remote(ridx) => {
                            let Some(ri) = self.shell.connect_peer_library.3.get(ridx) else {
                                continue;
                            };
                            let short_fmt = ri
                                .format
                                .split_whitespace()
                                .next()
                                .unwrap_or("STREAM")
                                .to_owned();
                            (
                                ri.title.clone(),
                                ri.artist.clone(),
                                ri.album.clone(),
                                ri.duration_s,
                                short_fmt,
                                ri.hires || ri.bits == 1,
                                None,
                            )
                        }
                    };
                let artist_disp = format_artists(&row_artist_raw);
                let art_cx = x + 28. + left_shift;
                let art_sz = if is_queue { 40. } else { 42. };
                area.art(
                    &tex,
                    art_cx,
                    y + 30.,
                    art_sz + feel.hover * 1.4 - feel.press * 1.5,
                    5.,
                );
                let text_x = x + 58. + left_shift;
                let title = if w >= 545. {
                    (cw - 168. - left_shift) * 0.54
                } else {
                    (w - 114. - text_x).max(84.)
                };
                area.weight("SST Medium").glow_label(
                    text_x + feel.hover * 1.5,
                    y + 20.,
                    title,
                    14.5,
                    if active {
                        mix(GOLD, WHITE, feel.glow * 0.22)
                    } else {
                        mix(WHITE, GOLD, feel.glow * 0.82)
                    },
                    GOLD,
                    row_glow,
                    &row_title,
                    false,
                );
                let artist_x = if local_id_opt.is_none() {
                    self.draw_mini_wave_icon(
                        &area,
                        text_x + 5.5 + feel.hover * 1.5,
                        y + 40.,
                        if active { GOLD } else { mix(rgba(138), GOLD, feel.glow * 0.7) },
                    );
                    text_x + 16.
                } else {
                    text_x
                };
                area.glow_label(
                    artist_x + feel.hover * 1.5,
                    y + 40.,
                    (title - (artist_x - text_x)).max(40.),
                    12.,
                    mix(rgba(170), mix(WHITE, GOLD, 0.42), feel.glow * 0.6),
                    GOLD,
                    feel.glow * 0.55,
                    &artist_disp,
                    false,
                );
                if w >= 545. {
                    let album_x = text_x + title + 12.;
                    let album_w = (w - 120. - album_x).max(60.);
                    area.glow_label(
                        album_x,
                        y + 30.,
                        album_w,
                        13.,
                        mix(DIM, mix(WHITE, GOLD, 0.4), feel.glow * 0.55),
                        GOLD,
                        feel.glow * 0.5,
                        &row_album,
                        false,
                    )
                }
                area.glow_text(
                    w - 90.,
                    y + 20.,
                    11.5,
                    if active {
                        GOLD
                    } else {
                        mix(DIM, GOLD, feel.glow * 0.72)
                    },
                    GOLD,
                    feel.glow * 0.65,
                    &clock(row_dur),
                );
                area.glow_text(
                    w - 90.,
                    y + 40.,
                    10.5,
                    if row_hires {
                        GOLD
                    } else {
                        mix(DIM, GOLD, feel.glow * 0.6)
                    },
                    GOLD,
                    feel.glow * 0.55,
                    &row_fmt,
                );
                if let Some(id) = local_id_opt {
                    let star = self.lib.songs[id].favorite;
                    let star_feel =
                        area.feel(Id::new(("row-star", n % 128)), w - 66., y + 6., 30., 48., GOLD);
                    let star_glow = star_feel
                        .glow
                        .max(if star { 0.30 } else { 0. })
                        .max(feel.glow * 0.35);
                    self.glow_icon(
                        &area,
                        if star {
                            "btn_audio_play_favorite_on_normal"
                        } else {
                            "btn_audio_play_favorite_off_normal"
                        },
                        w - 51.,
                        y + 30.,
                        30. + star_feel.hover * 2. - star_feel.press * 2. + star_feel.bounce * 2.4,
                        30. + star_feel.hover * 2. - star_feel.press * 2. + star_feel.bounce * 2.4,
                        if star {
                            mix(GOLD, WHITE, star_feel.glow * 0.28)
                        } else {
                            mix(rgba(135), GOLD, star_feel.glow.max(feel.glow * 0.45))
                        },
                        GOLD,
                        star_glow,
                    );
                    // 3 vertical dots (Song action menu trigger)
                    let more_feel =
                        area.feel(Id::new(("row-more", n % 128)), w - 36., y + 6., 30., 48., GOLD);
                    let more_glow = more_feel.glow.max(feel.glow * 0.32);
                    let dot_col = mix(rgba(162), GOLD, more_glow);
                    if more_feel.glow > 0.02 {
                        area.ambient_glow(
                            area.at(w - 21., y + 30.),
                            18. * area.s,
                            GOLD,
                            0.18 * more_feel.glow,
                        );
                    }
                    let dot_r = 1.65 + more_feel.hover * 0.22 - more_feel.press * 0.2;
                    for dy in [-5.4, 0., 5.4] {
                        area.circle(w - 21., y + 30. + dy, dot_r, dot_col);
                    }

                    // Trigger 1: 3-dot button click
                    if more_feel.clicked {
                        open_menu = Some((id, row_ctx));
                    } else if star_feel.clicked {
                        toggle_fav = Some(id);
                    } else if in_list && right_click && c.inside(x, y, cw, height) {
                        // Trigger 2: Desktop right-click anywhere on row
                        open_menu = Some((id, row_ctx));
                    } else if in_list
                        && just_pressed
                        && self.shell.queue_drag.is_none()
                        && c.inside(x + left_shift, y, cw - left_shift - 68., height)
                    {
                        // Trigger 3: Start 420ms press-and-hold timer
                        self.shell.hold_row = Some((id, row_ctx, self.time, c.pointer));
                    } else if feel.clicked
                        && !self.shell.hold_consumed
                        && self.shell.queue_drag.is_none()
                    {
                        if !is_queue || c.pointer.x >= x + 32. {
                            chosen = Some((n, entry));
                        }
                    }
                } else if feel.clicked && !self.shell.hold_consumed && self.shell.queue_drag.is_none() {
                    chosen = Some((n, entry));
                }
            }
        }
        // Elevated floating dragged queue card rendered LAST (above all rows) + spring settle on release!
        if page == Queue {
            if let Some(qd) = self.shell.queue_drag {
                if let Some(id) = self.shell.row_cache.items.get(qd.from).and_then(|e| e.local_id()) {
                    let lift = ease(qd.lift_t);
                    let y = qd.drag_y;
                    let x = 11.;
                    let pad_x = 4. * lift;
                    let card_x = x - pad_x;
                    let card_w = cw + pad_x * 2.;
                    let card_h = height - 2. + 2. * lift;
                    let key = self.lib.songs[id].cover.clone();
                    let (tex, _) = self.lib.cover(c.p.ctx(), &key);
                    let active = id == self.id;
                    // Soft elevated drop shadow + warm ambient aura + obsidian lifted card with luminous gold rim
                    let shadow_r = area.rect(card_x - 3., y + 5. * lift, card_w + 6., card_h + 6.);
                    area.p.rect_filled(
                        shadow_r,
                        14. * area.s,
                        Color32::from_black_alpha((125. * lift) as u8),
                    );
                    area.ambient_ellipse(
                        area.at(x + cw * 0.5, y + height * 0.5),
                        (cw * 0.45) * area.s,
                        (height * 0.65) * area.s,
                        GOLD,
                        0.12 * lift,
                    );
                    area.fill(
                        card_x,
                        y + 1.,
                        card_w,
                        card_h,
                        12.,
                        Color32::from_rgba_unmultiplied(24, 24, 29, 246),
                    );
                    area.pill_outline_glow(card_x, y + 1., card_w, card_h, 12., GOLD, 0.82 * lift);

                    self.glow_icon(
                        &area,
                        "btn_listsort_handle_normal",
                        x + 14.,
                        y + 30.,
                        23.5,
                        23.5,
                        GOLD,
                        GOLD,
                        0.95 * lift,
                    );
                    let song = &self.lib.songs[id];
                    let artist_disp = format_artists(song.text("artist"));
                    let left_shift = 24.;
                    area.art(&tex, x + 28. + left_shift, y + 30., 40. + 2. * lift, 5.);
                    let text_x = x + 58. + left_shift;
                    let title_w = if w >= 545. {
                        (cw - 168. - left_shift) * 0.54
                    } else {
                        (w - 114. - text_x).max(84.)
                    };
                    area.weight("SST Medium").glow_label(
                        text_x + 2. * lift,
                        y + 20.,
                        title_w,
                        14.8,
                        if active { GOLD } else { mix(WHITE, GOLD, 0.48 * lift) },
                        GOLD,
                        0.65 * lift,
                        song.text("title"),
                        false,
                    );
                    area.glow_label(
                        text_x + 2. * lift,
                        y + 40.,
                        title_w,
                        12.,
                        mix(rgba(185), GOLD, 0.35 * lift),
                        GOLD,
                        0.3 * lift,
                        &artist_disp,
                        false,
                    );
                    area.glow_text(
                        w - 90.,
                        y + 20.,
                        11.5,
                        GOLD,
                        GOLD,
                        0.45 * lift,
                        &clock(song.duration()),
                    );
                }
                if !c.held {
                    let qd = self.shell.queue_drag.take().unwrap();
                    self.shell.hold_consumed = true;
                    let rest_y = top + qd.target as f32 * height - self.scroll;
                    self.shell.queue_drop_settle = Some((qd.target, qd.drag_y - rest_y));
                    if qd.from != qd.target {
                        self.q = self
                            .queue
                            .update(&json!({"op":"move","from":qd.from,"to":qd.target}));
                        self.sync_bg_deck();
                        self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                        self.save();
                        self.notice("Queue order updated");
                    }
                }
            }
        }
        // Long-press evaluation (420ms with <10dp travel guard).
        if let Some((hid, hctx, t0, origin)) = self.shell.hold_row {
            if !c.held
                || (c.pointer - origin).length() > 10.
                || self.shell.queue_drag.is_some()
                || open_menu.is_some()
            {
                self.shell.hold_row = None;
            } else if self.time - t0 >= 0.42 {
                #[cfg(target_os = "android")]
                crate::android_bt::haptic();
                open_menu = Some((hid, hctx));
                self.shell.hold_row = None;
                self.shell.hold_consumed = true;
            }
        }
        if let Some((mid, mctx)) = open_menu {
            self.open_song_menu(mid, mctx);
            self.shell.hold_row = None;
        } else if let Some(fid) = toggle_fav {
            self.lib.songs[fid].favorite = !self.lib.songs[fid].favorite;
            self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
            self.save();
        } else if let Some((n, entry)) = chosen {
            if let Some(k) = group {
                let name = if page == Artists {
                    self.shell.row_cache.people[n].clone()
                } else if let Some(lbl) = self.shell.row_cache.group_labels.get(n) {
                    lbl.clone()
                } else {
                    match entry {
                        BrowseEntry::Local(id) => self.lib.songs[id].text(k).to_owned(),
                        BrowseEntry::Remote(ridx) => self
                            .shell
                            .connect_peer_library
                            .3
                            .get(ridx)
                            .map(|ri| {
                                if k == "genre" {
                                    ri.genre.clone()
                                } else {
                                    ri.album.clone()
                                }
                            })
                            .unwrap_or_default(),
                    }
                };
                self.collection(k, name)
            } else {
                let all_items = self.shell.row_cache.items.clone();
                self.select_merged_entry(entry, page, &all_items)
            }
        }
    }
}
// Smart Artist Divider Identifier: splits multi-artist credits (including `, `, `;`, `feat.`,
// `ft.`, `x`, `×`, ` / `, ` + `, and comma-list ` & `) while protecting compound band/artist
// names (`Tyler, The Creator`, `Earth, Wind & Fire`, `Daryl Hall & John Oates`, `AC/DC`) and
// generational/article suffixes (`, Jr.`, `, Sr.`, `, The`).
const PROTECTED_ARTISTS: &[&str] = &[
    "crosby, stills, nash & young",
    "crosby, stills & nash",
    "tyler, the creator",
    "earth, wind & fire",
    "emerson, lake & palmer",
    "blood, sweat & tears",
    "peter, bjorn and john",
    "peter, paul and mary",
    "black country, new road",
    "daryl hall & john oates",
    "hall & oates",
    "simon & garfunkel",
    "kool & the gang",
    "florence + the machine",
    "mike + the mechanics",
    "dan + shay",
    "sly & the family stone",
    "bob marley & the wailers",
    "huey lewis & the news",
    "gladys knight & the pips",
    "smokey robinson & the miracles",
    "echo & the bunnymen",
    "mumford & sons",
    "above & beyond",
    "brooks & dunn",
    "tears for fears",
    "guns n' roses",
    "ac/dc",
    "r&b",
];

fn is_word_boundary(bytes: &[u8], idx: usize) -> bool {
    idx == 0 || idx >= bytes.len() || !bytes[idx].is_ascii_alphanumeric()
}

fn is_protected_comma_suffix(after_comma: &str) -> bool {
    let trimmed = after_comma.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    // Inverted article ("Beatles, The") only applies when "The" ends the segment,
    // NOT when followed by another word like "Phil Collins, The Emotions" or "Daft Punk, The Weeknd".
    if lower == "the" {
        return true;
    }
    for suffix in [
        "jr.", "jr", "sr.", "sr", "ii", "iii", "iv", "ph.d.", "phd", "inc.", "inc", "llc", "ltd.",
        "ltd",
    ] {
        if let Some(rest) = lower.strip_prefix(suffix) {
            if rest.is_empty()
                || rest.starts_with([' ', ',', ';', '(', '[', '&', '/'])
            {
                return true;
            }
        }
    }
    false
}

fn credits(s: &str) -> Vec<&str> {
    let lowered = s.to_ascii_lowercase();
    let lbytes = lowered.as_bytes();
    // 1. Mark character byte spans belonging to protected compound artist/group names.
    let mut protected = vec![false; lowered.len()];
    for &entity in PROTECTED_ARTISTS {
        let mut search_from = 0;
        while let Some(rel) = lowered[search_from..].find(entity) {
            let pos = search_from + rel;
            let end = pos + entity.len();
            let left_ok = pos == 0 || is_word_boundary(lbytes, pos - 1);
            let right_ok = end == lbytes.len() || is_word_boundary(lbytes, end);
            if left_ok && right_ok {
                protected[pos..end].fill(true);
            }
            search_from = pos + 1;
        }
    }

    let mut ids: Vec<(usize, usize)> = Vec::new();
    let mut has_comma_split = false;

    for separator in [
        ";",
        "\0",
        " feat. ",
        " feat ",
        " ft. ",
        " ft ",
        " featuring ",
        " x ",
        " / ",
        " × ",
        " vs. ",
        " vs ",
        " with ",
        " + ",
        "、",
        "，",
        ", ",
        " (feat. ",
        " (ft. ",
        " [feat. ",
        " [ft. ",
        " (with ",
    ] {
        for (pos, _) in lowered.match_indices(separator) {
            let end = pos + separator.len();
            if protected[pos..end].iter().any(|&p| p) {
                continue;
            }
            if separator == ", " && is_protected_comma_suffix(&s[end..]) {
                continue;
            }
            if matches!(separator, ", " | "，" | "、") {
                has_comma_split = true;
            }
            ids.push((pos, separator.len()));
        }
    }

    // Split `" & "` when it appears inside a comma-delimited multi-artist list
    // (e.g., "Calvin Harris, Dua Lipa & Young Thug") while leaving standalone duos intact!
    if has_comma_split {
        for (pos, _) in lowered.match_indices(" & ") {
            let end = pos + 3;
            if !protected[pos..end].iter().any(|&p| p) {
                ids.push((pos, 3));
            }
        }
    }

    ids.sort_unstable();
    let mut start = 0;
    let mut names: Vec<&str> = Vec::new();
    for (pos, n) in ids {
        if pos >= start {
            let seg = s[start..pos].trim().trim_end_matches([')', ']']).trim();
            if !seg.is_empty() {
                names.push(seg);
            }
            start = pos + n;
        }
    }
    let last = s[start..].trim();
    let cleaned_last = if start > 0 && (s.contains(" (") || s.contains(" [")) {
        last.trim_end_matches([')', ']']).trim()
    } else {
        last
    };
    if !cleaned_last.is_empty() {
        names.push(cleaned_last);
    }
    // Deduplicate case-insensitively while preserving original order & casing
    let mut dedup: Vec<&str> = Vec::with_capacity(names.len());
    for name in names {
        if !dedup.iter().any(|x| x.eq_ignore_ascii_case(name)) {
            dedup.push(name);
        }
    }
    dedup
}

fn format_artists(s: &str) -> String {
    let parts = credits(s);
    if parts.len() > 1 {
        parts.join(" · ")
    } else {
        s.to_owned()
    }
}

#[test]
fn split_credits() {
    assert_eq!(credits("AC/DC"), ["AC/DC"]);
    assert_eq!(
        credits("Daryl Hall & John Oates"),
        ["Daryl Hall & John Oates"]
    );
    assert_eq!(credits("One (feat. Two x Three)"), ["One", "Two", "Three"]);
    assert_eq!(credits("Phil Collins, Disney"), ["Phil Collins", "Disney"]);
    assert_eq!(
        format_artists("Phil Collins, Disney"),
        "Phil Collins · Disney"
    );
    assert_eq!(
        credits("Tyler, The Creator, Kali Uchis"),
        ["Tyler, The Creator", "Kali Uchis"]
    );
    assert_eq!(
        credits("Earth, Wind & Fire, The Emotions"),
        ["Earth, Wind & Fire", "The Emotions"]
    );
    assert_eq!(
        credits("Calvin Harris, Dua Lipa & Young Thug"),
        ["Calvin Harris", "Dua Lipa", "Young Thug"]
    );
    assert_eq!(credits("Sammy Davis, Jr."), ["Sammy Davis, Jr."]);
    assert_eq!(
        credits("Florence + The Machine"),
        ["Florence + The Machine"]
    );
}
