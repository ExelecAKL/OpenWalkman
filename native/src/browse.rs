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
        nav.extend([(Sound, "Sound"), (Settings, "Settings")]);
        let height = ((c.h - 86.) / nav.len() as f32).clamp(44., 54.);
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
        c.weight("SST Bold")
            .label(57., 30., w - 159., 19., WHITE, &title, false);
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
                let search_feel = c.feel(Id::new("search-box"), 16., top, w - 122., 33., GOLD);
                c.fill(16., top, w - 122., 33., 12., rgba(14));
                let s_glow = search_feel.glow.max(if self.shell.searching { 0.45 } else { 0. });
                if s_glow > 0.02 {
                    c.p.rect_stroke(
                        c.rect(16., top, w - 122., 33.),
                        12. * c.s,
                        Stroke::new(0.9 * c.s, add_glow(GOLD, 0.24 * s_glow)),
                        StrokeKind::Inside,
                    );
                }
                self.glow_icon(
                    c,
                    "btn_music_library_filter_keyword_search_normal",
                    33.,
                    top + 16.5,
                    17.,
                    17.,
                    mix(DIM, GOLD, s_glow * 0.8),
                    GOLD,
                    s_glow,
                );
                let ctx = c.p.ctx();
                let key = Id::new("search-songs");
                let edit_w = if self.shell.search.is_empty() {
                    w - 166.
                } else {
                    w - 194.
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
                        .hint_text("Search songs, artists, albums")
                        .font(FontId::proportional(13. * c.s))
                        .text_color(WHITE)
                        .frame(false)
                        .vertical_align(Align::Center)
                        .margin(0),
                );
                if self.shell.searching && !response.has_focus() && !response.lost_focus()
                    || c.hit(16., top, 28., 33.)
                {
                    response.request_focus()
                }
                self.shell.searching = response.has_focus();
                if response.changed() {
                    self.scroll = 0.
                }
                if self.shell.searching {
                    c.fill(43., top + 32., w - 183., 1., 1., GOLD.gamma_multiply(0.74));
                }
                if !self.shell.search.is_empty() {
                    self.icon(
                        c,
                        "btn_audio_play_popup_close_normal",
                        w - 122.,
                        top + 16.,
                        23.,
                        23.,
                        WHITE,
                    );
                    if c.hit(w - 140., top, 34., 33.) {
                        self.shell.search.clear();
                        response.request_focus();
                        self.shell.searching = true;
                        self.scroll = 0.;
                    }
                }
                if self.pill(
                    c,
                    w - 96.,
                    top,
                    80.,
                    33.,
                    ["Added", "Title", "Artist"][self.shell.sort],
                ) {
                    self.shell.sort = (self.shell.sort + 1) % 3;
                    self.scroll = 0.;
                }
                top += 43.;
            } else {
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
        let cache_key = (
            page as u8,
            self.lib.songs.len(),
            self.shell.sort,
            self.shell.search.clone(),
            self.shell.group.0,
            self.shell.group.1.clone(),
            self.shell.list_rev,
        );
        if self.shell.row_cache.key != cache_key {
            let query = self.shell.search.to_lowercase();
            let mut items: Vec<usize> = if page == Queue {
                self.q["order"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_u64().map(|id| id as usize))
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
                    .filter(|id| {
                        query.is_empty()
                            || ["artist", "album", "title"].iter().any(|k| {
                                self.lib.songs[*id].text(k).to_lowercase().contains(&query)
                            })
                    })
                    .collect()
            } else {
                self.lib
                    .songs
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, s)| {
                        (match page {
                            Favorites => s.favorite,
                            HiRes => s.info["hires"] == true,
                            Collection if self.shell.group.0 == "directory" => {
                                s.path.parent() == Some(std::path::Path::new(&self.shell.group.1))
                            }
                            Collection if self.shell.group.0 == "artist" => {
                                s.text("artist") == self.shell.group.1
                                    || credits(s.text("artist"))
                                        .contains(&self.shell.group.1.as_str())
                            }
                            Collection => s.text(self.shell.group.0) == self.shell.group.1,
                            Transfers => !s.path.starts_with(self.lib.root.join("demo")),
                            _ => true,
                        }) && (query.is_empty()
                            || ["title", "artist", "album", "genre"]
                                .iter()
                                .any(|k| s.text(k).to_lowercase().contains(&query)))
                    })
                    .map(|(i, _)| i)
                    .collect()
            };
            if page == Transfers {
                items.sort_by_key(|&id| {
                    std::cmp::Reverse(
                        self.lib.songs[id].info["added"]
                            .as_u64()
                            .unwrap_or_default(),
                    )
                });
                items.truncate(TRANSFER_COUNT);
            }
            let mut people = Vec::new();
            if page == Artists {
                let mut seen = HashSet::new();
                let mut pairs = Vec::new();
                for &id in &items {
                    for name in credits(self.lib.songs[id].text("artist")) {
                        if seen.insert(name.to_lowercase()) {
                            pairs.push((id, name.to_string()))
                        }
                    }
                }
                if self.shell.sort != 0 {
                    pairs.sort_by_cached_key(|p| p.1.to_lowercase())
                }
                (items, people) = pairs.into_iter().unzip();
            } else if let Some(g) = group {
                let mut seen = HashSet::new();
                items.retain(|&id| seen.insert(self.lib.songs[id].text(g)));
            }
            if !matches!(page, Queue | Artists) && self.shell.sort != 0 {
                let k = group.unwrap_or(if self.shell.sort == 1 {
                    "title"
                } else {
                    "artist"
                });
                items.sort_by_cached_key(|&i| self.lib.songs[i].text(k).to_lowercase())
            }
            self.shell.row_cache.key = cache_key;
            self.shell.row_cache.items = items;
            self.shell.row_cache.people = people;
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
        let height = if grid { cw + 34. } else { 60. };
        let max_scroll = (item_count.div_ceil(cols) as f32 * height - bottom + top).max(0.);
        let dragging_queue = page == Queue && self.shell.queue_drag.is_some();
        if dragging_queue {
            let dt = c.p.ctx().input(|i| i.stable_dt.clamp(0.001, 0.05));
            if c.pointer.y < top + 28. {
                self.scroll = (self.scroll - 260. * dt).max(0.);
            } else if c.pointer.y > bottom - 28. {
                self.scroll = (self.scroll + 260. * dt).min(max_scroll);
            }
            self.shell.scroll_main.offset = self.scroll;
            self.shell.scroll_main.vel = 0.;
            self.shell.scroll_main.target = None;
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
        let mut chosen = None;
        let mut open_menu: Option<(usize, Option<usize>)> = None;
        let mut toggle_fav: Option<usize> = None;
        let in_list = c.inside(0., top, w, bottom - top);
        let skip_n = ((self.scroll / height) as usize * cols).min(item_count);
        for n in skip_n..item_count {
            let y = top + (n / cols) as f32 * height - self.scroll;
            if y > bottom {
                break;
            }
            let id = self.shell.row_cache.items[n];
            let x = 11. + (n % cols) as f32 * cw;
            let key = self.lib.songs[id].cover.clone();
            let (tex, colors) = self.lib.cover(c.p.ctx(), &key);
            let active = id == self.id;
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
                    self.shell.row_cache.people[n].as_str()
                } else {
                    self.lib.songs[id].text(k)
                };
                area.weight("SST Medium").glow_label(
                    x + 6.,
                    y + cw + 10.,
                    cw - 12.,
                    14.,
                    mix(WHITE, GOLD, art_feel.glow * 0.85),
                    GOLD,
                    art_feel.glow,
                    title_text,
                    false,
                );
                if art_feel.clicked || (in_list && c.hit(x, y, cw, height)) {
                    chosen = Some((n, id))
                }
            } else {
                let is_queue = page == Queue;
                let row_ctx = if is_queue || (page == Collection && self.shell.group.0 == "list") {
                    Some(n)
                } else {
                    None
                };
                let is_dragged_row =
                    is_queue && self.shell.queue_drag.is_some_and(|(from, _)| from == n);
                let feel = area.feel(Id::new(("row-hover", n % 128)), x, y, cw, height, GOLD);
                // Borderless dot-free glow scaled smoothly by row scroll visibility.
                if is_dragged_row {
                    area.fill(x, y + 2., cw, height - 4., 10., Color32::from_rgba_unmultiplied(245, 206, 121, 30));
                    area.p.rect_stroke(
                        area.rect(x, y + 2., cw, height - 4.),
                        10. * area.s,
                        Stroke::new(1.0 * area.s, GOLD.gamma_multiply(0.55)),
                        StrokeKind::Inside,
                    );
                } else {
                    area.surface_glow(x, y + height * 0.5, cw, height, feel, active, GOLD);
                }
                let row_glow = feel.glow.max(if active || is_dragged_row { 0.32 } else { 0. });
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
                    let hg = handle_feel.glow.max(if is_dragged_row { 0.85 } else { 0. });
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
                        self.shell.queue_drag = Some((n, n));
                        self.shell.hold_row = None;
                        #[cfg(target_os = "android")]
                        crate::android_bt::haptic();
                    }
                    left_shift = 24.;
                }
                let song = &self.lib.songs[id];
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
                    song.text("title"),
                    false,
                );
                area.glow_label(
                    text_x + feel.hover * 1.5,
                    y + 40.,
                    title,
                    12.,
                    mix(rgba(170), mix(WHITE, GOLD, 0.42), feel.glow * 0.6),
                    GOLD,
                    feel.glow * 0.55,
                    song.text("artist"),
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
                        song.text("album"),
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
                    &clock(song.duration()),
                );
                area.glow_text(
                    w - 90.,
                    y + 40.,
                    10.5,
                    if song.info["hires"] == true {
                        GOLD
                    } else {
                        mix(DIM, GOLD, feel.glow * 0.6)
                    },
                    GOLD,
                    feel.glow * 0.55,
                    song.text("format"),
                );
                let star = song.favorite;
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
                } else if feel.clicked && !self.shell.hold_consumed && self.shell.queue_drag.is_none() {
                    if !is_queue || c.pointer.x >= x + 32. {
                        chosen = Some((n, id));
                    }
                }
            }
        }
        // Queue drag live target indicator & commit on release.
        if page == Queue {
            if let Some((from, _)) = self.shell.queue_drag {
                let target = (((c.pointer.y + self.scroll - top) / height).floor() as isize)
                    .clamp(0, (item_count.saturating_sub(1)) as isize)
                    as usize;
                self.shell.queue_drag = Some((from, target));
                let slot_y = top
                    + if target > from { target + 1 } else { target } as f32 * height
                    - self.scroll;
                if slot_y >= top - 2. && slot_y <= bottom + 2. {
                    area.ambient_ellipse(
                        area.at(w * 0.5, slot_y),
                        (w * 0.44) * area.s,
                        10. * area.s,
                        GOLD,
                        0.26,
                    );
                    area.fill(16., slot_y - 1.1, w - 32., 2.2, 1.1, GOLD);
                    area.circle(16., slot_y, 3.6, GOLD);
                }
                if !c.held {
                    let (src, dst) = self.shell.queue_drag.take().unwrap();
                    self.shell.hold_consumed = true;
                    if src != dst {
                        self.q = self
                            .queue
                            .update(&json!({"op":"move","from":src,"to":dst}));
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
        } else if let Some((n, id)) = chosen {
            if let Some(k) = group {
                let name = if page == Artists {
                    self.shell.row_cache.people[n].clone()
                } else {
                    self.lib.songs[id].text(k).to_owned()
                };
                self.collection(k, name)
            } else {
                let all_items = self.shell.row_cache.items.clone();
                self.select(id, page, &all_items)
            }
        }
    }
}
// Credit separators require whitespace except metadata delimiters. Keep AC/DC, R&B,
// surname-first credits, and established artist names with an ampersand intact.
fn credits(s: &str) -> Vec<&str> {
    let lowered = s.to_ascii_lowercase();
    let mut ids = vec![];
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
        " with ",
        "、",
        " (feat. ",
        " (ft. ",
    ] {
        for (pos, _) in lowered.match_indices(separator) {
            ids.push((pos, separator.len()))
        }
    }
    ids.sort();
    let mut start = 0;
    let mut names = vec![];
    for (pos, n) in ids {
        if pos >= start {
            names.push(s[start..pos].trim());
            start = pos + n;
        }
    }
    let last = s[start..].trim();
    names.push(if start > 0 && s.contains(" (") {
        last.trim_end_matches(')')
    } else {
        last
    });
    names.retain(|s| !s.is_empty());
    names
}
#[test]
fn split_credits() {
    assert_eq!(credits("AC/DC"), ["AC/DC"]);
    assert_eq!(
        credits("Daryl Hall & John Oates"),
        ["Daryl Hall & John Oates"]
    );
    assert_eq!(credits("One (feat. Two x Three)"), ["One", "Two", "Three"]);
}
