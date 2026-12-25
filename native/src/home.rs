use std::collections::{BTreeMap, HashSet};
const TRANSFER_COUNT: usize = 50;
impl App {
    fn home_counts(&mut self) -> [usize; 8] {
        let songs = &self.lib.songs;
        let peer_items = if self.active_handover_partner().is_some() {
            &self.shell.connect_peer_library.3[..]
        } else {
            &[]
        };
        let total_tag = songs.len() ^ (peer_items.len() << 20);
        if let Some((n, mut counts)) = self.shell.counts {
            if n == total_tag {
                counts[4] = self.shell.lists.len() + 2;
                return counts;
            }
        }
        // Quality-first deduplicated merged track count when connected!
        let mut seen_tracks: HashMap<(String, String), (bool, String, String, String)> =
            HashMap::with_capacity(songs.len() + peer_items.len());
        for s in songs {
            let k = (
                crate::connect::normalize_track_key(s.text("title")),
                crate::connect::normalize_track_key(s.text("artist")),
            );
            seen_tracks.insert(
                k,
                (
                    s.info["hires"] == true || s.bits() == 1,
                    s.text("album").to_owned(),
                    s.text("artist").to_owned(),
                    s.text("genre").to_owned(),
                ),
            );
        }
        for ri in peer_items {
            let k = (
                crate::connect::normalize_track_key(&ri.title),
                crate::connect::normalize_track_key(&ri.artist),
            );
            let ri_hires = ri.hires || ri.bits == 1;
            seen_tracks
                .entry(k)
                .and_modify(|e| {
                    if ri_hires {
                        e.0 = true;
                    }
                })
                .or_insert_with(|| {
                    (ri_hires, ri.album.clone(), ri.artist.clone(), ri.genre.clone())
                });
        }
        let albums_n = seen_tracks
            .values()
            .filter(|(_, a, _, _)| !a.is_empty())
            .map(|(_, a, _, _)| a.to_lowercase())
            .collect::<HashSet<_>>()
            .len();
        let artists_n = seen_tracks
            .values()
            .flat_map(|(_, _, ar, _)| credits(ar).into_iter().map(|v| v.to_lowercase()))
            .collect::<HashSet<_>>()
            .len();
        let genres_n = seen_tracks
            .values()
            .filter(|(_, _, _, g)| !g.is_empty())
            .map(|(_, _, _, g)| g.to_lowercase())
            .collect::<HashSet<_>>()
            .len();
        let hires_n = seen_tracks.values().filter(|(hr, ..)| *hr).count();
        let counts = [
            seen_tracks.len(),
            albums_n,
            artists_n,
            genres_n,
            self.shell.lists.len() + 2,
            hires_n,
            songs
                .iter()
                .filter(|s| !s.path.starts_with(self.lib.root.join("demo")))
                .count()
                .min(TRANSFER_COUNT),
            songs
                .iter()
                .filter_map(|s| s.path.parent())
                .collect::<HashSet<_>>()
                .len(),
        ];
        self.shell.counts = Some((total_tag, counts));
        counts
    }
    fn open_group(&mut self, page: Page) {
        self.shell.search.clear();
        self.scroll = 0.;
        self.goto(page)
    }
    fn home_page(&mut self, c: &Canvas, w: f32) {
        let wide = self.shell.wide;
        let bottom = c.h - if wide { 15. } else { 78. };
        let size = if wide { (w / 408.).clamp(1., 1.15) } else { 1. };
        let left = 20.;
        let edge = w - 21.;
        let mode = if self.shell.tail.is_some() {
            "FADE"
        } else if self.opts.exclusive {
            "EXCL"
        } else if self.opts.equalize && self.opts.fx.dsd_remastering {
            "DSD"
        } else if self.opts.equalize && self.opts.fx.clear_audio_plus {
            "CA+"
        } else if self.opts.equalize {
            "DSP"
        } else if self.volume() != 120 {
            "VOL"
        } else if !self.opts.strict {
            "SHARED"
        } else {
            "DIRECT"
        };
        let top_c = &self.entrance(c, w * 0.5, 29.);
        if wide {
            // Wide mode: Now Playing pane on the right already shows stream format & volume dial.
            // Keep Home header calm, clean, and zero-redundancy with Title + Mode badge + Search + Options.
            top_c
                .weight("SST Bold")
                .label(left, 29., 76., 21., WHITE, "Home", false);
            let badge_x = left + 74.;
            let badge_y = 21.9;
            let badge_h = 16.0;
            let badge_mid = badge_y + badge_h * 0.5;
            let mode_feel = top_c.feel(Id::new("home-mode"), badge_x - 6., 10., 64., 39., GOLD);
            if mode_feel.glow > 0.01 {
                top_c.ambient_ellipse(
                    top_c.at(badge_x + 26., badge_mid),
                    38. * top_c.s,
                    20. * top_c.s,
                    mix(GOLD, WHITE, 0.25 * mode_feel.impact),
                    0.14 * mode_feel.glow,
                );
            }
            let mshift = mode_feel.hover * 0.5 - mode_feel.press * 0.9 + mode_feel.bounce * 1.0;
            top_c.fill(
                badge_x - mshift,
                badge_y - mshift * 0.4,
                52. + mshift * 2.,
                badge_h + mshift * 0.8,
                3.5,
                mix(GOLD, WHITE, (0.20 * mode_feel.hover + 0.28 * mode_feel.impact).min(0.55)),
            );
            top_c.weight("SST Bold").text(
                badge_x + 26.,
                badge_mid - 0.7,
                9.8,
                Color32::from_rgb(32, 24, 11),
                mode,
            );
            if mode_feel.clicked {
                self.open_sound(0);
            }
            let sx = w - 72.;
            let search_feel = top_c.glass(sx, 29., 17., false);
            let sboost = search_feel.hover * 1.5 - search_feel.press * 1.6 + search_feel.bounce * 1.8;
            self.glow_icon(
                top_c,
                "btn_music_library_filter_keyword_search_normal",
                sx,
                29.,
                21. + sboost,
                21. + sboost,
                mix(WHITE, GOLD, search_feel.glow * 0.74),
                GOLD,
                search_feel.glow,
            );
            if search_feel.clicked || top_c.hit(sx - 20., 7., 40., 44.) {
                self.open_group(Library);
                self.shell.searching = true;
            }
            self.more(top_c, w - 29., Home);
        } else {
            let badge_y = 21.0;
            let badge_h = 16.0;
            let badge_mid = badge_y + badge_h * 0.5;
            let mode_feel = top_c.feel(Id::new("home-mode"), 10., 6., 69., 43., GOLD);
            if mode_feel.glow > 0.01 {
                top_c.ambient_ellipse(
                    top_c.at(left + 26., badge_mid),
                    38. * top_c.s,
                    20. * top_c.s,
                    mix(GOLD, WHITE, 0.25 * mode_feel.impact),
                    0.14 * mode_feel.glow,
                );
            }
            let mshift = mode_feel.hover * 0.5 - mode_feel.press * 0.9 + mode_feel.bounce * 1.0;
            top_c.fill(
                left - mshift,
                badge_y - mshift * 0.4,
                52. + mshift * 2.,
                badge_h + mshift * 0.8,
                3.5,
                mix(GOLD, WHITE, (0.20 * mode_feel.hover + 0.28 * mode_feel.impact).min(0.55)),
            );
            top_c.weight("SST Bold").text(
                left + 26.,
                badge_mid - 0.7,
                9.8,
                Color32::from_rgb(32, 24, 11),
                mode,
            );
            let fmt_feel = top_c.feel(Id::new("home-format"), 80., 6., w - 173., 44., GOLD);
            top_c.weight("SST Medium").glow_label(
                82.,
                29.,
                w - 175.,
                12.5,
                mix(rgba(229), GOLD, fmt_feel.glow * 0.68),
                GOLD,
                fmt_feel.glow,
                &self.song().label(),
                true,
            );
            if mode_feel.clicked {
                self.open_sound(0);
            }
            if fmt_feel.clicked {
                self.goto(Info)
            }
            let vol_feel = top_c.feel(Id::new("home-vol"), w - 91., 7., 41., 43., GOLD);
            if vol_feel.glow > 0.01 {
                top_c.ambient_glow(
                    top_c.at(w - 71., 29.),
                    30. * top_c.s,
                    mix(GOLD, WHITE, 0.3 * vol_feel.impact),
                    0.16 * vol_feel.glow,
                );
            }
            let hvol = self.effective_volume();
            self.ticks(top_c, w - 71., 29., 16., 24, hvol as f32 / 120.);
            top_c.weight("SST Bold").glow_text(
                w - 71.,
                29.,
                11.,
                mix(WHITE, GOLD, vol_feel.glow * 0.72),
                GOLD,
                vol_feel.glow,
                &hvol.to_string(),
            );
            if vol_feel.clicked {
                self.goto(Volume)
            }
            self.more(top_c, w - 29., Home);
            let toolbar = 87.;
            let tb_mid = (left + edge) * 0.5;
            for (i, x) in [left + 24., left + 82., tb_mid, edge - 82., edge - 24.]
                .into_iter()
                .enumerate()
            {
                let c = &self.entrance(c, x, toolbar);
                let feel = c.glass(x, toolbar, 23., false);
                let col = mix(WHITE, GOLD, feel.glow * 0.74);
                let boost = feel.hover * 2.0 - feel.press * 2.2 + feel.bounce * 2.4;
                match i {
                    0 => {
                        c.weight("SST Bold")
                            .glow_text(x, toolbar, 13. + boost * 0.25, col, GOLD, feel.glow, "DAC");
                    }
                    1 => self.glow_icon(
                        c,
                        "a_mdr_navi_icon_main_inactive",
                        x,
                        toolbar,
                        25. + boost,
                        25. + boost,
                        col,
                        GOLD,
                        feel.glow,
                    ),
                    2 => {
                        let active = self.shell.connect_active_output.is_some();
                        self.draw_connect_icon(
                            c,
                            x,
                            toolbar,
                            if active { GOLD } else { col },
                            feel.glow,
                            active,
                        );
                    }
                    3 => self.glow_icon(
                        c,
                        "btn_music_library_filter_favorite_normal",
                        x,
                        toolbar,
                        28. + boost,
                        28. + boost,
                        col,
                        GOLD,
                        feel.glow,
                    ),
                    _ => self.glow_icon(
                        c,
                        "btn_music_library_filter_keyword_search_normal",
                        x,
                        toolbar,
                        29. + boost,
                        29. + boost,
                        col,
                        GOLD,
                        feel.glow,
                    ),
                }
                if feel.clicked || c.hit(x - 25., toolbar - 25., 50., 50.) {
                    match i {
                        0 => self.goto(Devices),
                        1 => self.open_sound(2),
                        2 => self.goto(Connect),
                        3 => self.open_group(Favorites),
                        _ => {
                            self.open_group(Library);
                            self.shell.searching = true
                        }
                    }
                }
            }
        }
        let top = if wide { 68. } else { 137. };
        let step = if wide {
            ((bottom - top - 196.) / 4.).clamp(66., 98.)
        } else {
            ((bottom - top - 62.) / 4.).clamp(63., 96.)
        };
        let counts = self.home_counts();
        let col = (w - 24.) / 2.;
        for (i, (page, key, label)) in [
            (Library, "all_songs", "All Songs"),
            (Albums, "albums", "Albums"),
            (Artists, "artists", "Artists"),
            (Genres, "genres", "Genres"),
            (Playlists, "playlists", "Playlists"),
            (HiRes, "hi_res", "Hi-Res"),
            (Transfers, "recently_added", "Recent Transfers"),
            (Directories, "folders", "Folders"),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 12. + col * (i % 2) as f32;
            let y = top + step * (i / 2) as f32;
            let mid = y + step / 2.;
            let c = &self.entrance(c, x + col * 0.5, mid);
            let id = Id::new(("category", i));
            let feel = c.feel(id, x, y, col, step, GOLD);
            // Borderless, zero-dot optical surface glow on unclipped bloom layer.
            c.surface_glow(x, mid, col, step, feel, false, GOLD);
            if i < 6 {
                c.hairline_h(x + 10., y + step, col - 20., 26);
            }
            let image_size =
                (29. + feel.hover * 2.8 - feel.press * 2.8 + feel.bounce * 2.6) * size;
            let icon_col = if page == HiRes {
                mix(GOLD, WHITE, feel.glow * 0.30)
            } else {
                mix(WHITE, GOLD, feel.glow * 0.72)
            };
            self.glow_icon(
                c,
                &format!("btn_music_library_filter_{key}_normal"),
                x + 24. * size,
                mid,
                image_size,
                image_size,
                icon_col,
                GOLD,
                feel.glow.max(if page == HiRes { 0.20 } else { 0. }),
            );
            let a = x + 47. * size + feel.hover * 2.0;
            let width = col - 48. * size - 1.;
            let ink = if page == HiRes {
                mix(GOLD, WHITE, feel.glow * 0.25)
            } else {
                mix(WHITE, GOLD, feel.glow * 0.85)
            };
            let count = counts[i];
            let quantity = match page {
                Library | HiRes | Transfers => "track",
                Albums => "album",
                Artists => "artist",
                Genres => "genre",
                Playlists => "playlist",
                _ => "folder",
            };
            let caption = format!(
                "{} {}{}",
                count,
                quantity,
                if count == 1 { "" } else { "s" }
            );
            let fs = if i == 6 && width < 135. {
                13.
            } else {
                15.5 * size
            };
            c.weight("SST Bold").glow_label(
                a,
                mid - 8.,
                width,
                fs,
                ink,
                GOLD,
                feel.glow.max(if page == HiRes { 0.16 } else { 0. }),
                label,
                false,
            );
            c.glow_label(
                a,
                mid + 12.,
                width,
                11.7 * size,
                mix(rgba(157), mix(WHITE, GOLD, 0.48), feel.glow * 0.65),
                GOLD,
                feel.glow * 0.68,
                &caption,
                false,
            );
            if feel.clicked {
                self.open_group(page)
            }
        }
        let foot = top + step * 4. + 15.;
        if wide && bottom - foot > 118. {
            let head_c = &self.entrance(c, w * 0.5, foot + 7.);
            head_c.weight("SST Bold").label(
                left,
                foot + 7.,
                w - 124.,
                17.,
                WHITE,
                "Recently added",
                false,
            );
            let see_feel = head_c.feel(Id::new("see-all"), w - 95., foot - 10., 89., 34., GOLD);
            head_c.glow_label(
                w - 88.,
                foot + 7.,
                74.,
                13.,
                mix(GOLD, WHITE, see_feel.glow * 0.32),
                GOLD,
                see_feel.glow,
                "See all",
                true,
            );
            if see_feel.clicked {
                self.open_group(Library)
            }
            let n = (((w - 25.) / (bottom - foot - 24.).min(148.)).ceil() as usize).clamp(4, 6);
            let slot = (w - 27.) / n as f32;
            let sz = (slot - 12.).min(bottom - foot - 34.);
            for (i, id) in (0..self.lib.songs.len())
                .rev()
                .filter(|&id| id != self.id)
                .take(n)
                .collect::<Vec<_>>()
                .into_iter()
                .enumerate()
            {
                let x = left + i as f32 * slot;
                let y = foot + 30.;
                let cx = x + sz * 0.5;
                let cy = y + sz * 0.5;
                let c = &self.entrance(c, cx, cy);
                let (tex, colors) = self.lib.cover(c.p.ctx(), &self.lib.songs[id].cover.clone());
                let focus = self.album_pulse(
                    c,
                    cx,
                    cy,
                    sz,
                    colors,
                    Id::new(("recent-art", id)),
                );
                let art_feel = focus.feel;
                let u = ease(art_feel.hover);
                let lift = u * 3.6 - art_feel.press * 2.5 + art_feel.bounce * 2.6;
                let draw_sz = sz + lift;
                let draw_cy = cy - u * 3.2;
                c.art(&tex, cx, draw_cy, draw_sz, 7.);
                if u > 0.004 {
                    // Fluidly animated frosted dark bottom scrim + Song Title / Artist split.
                    c.art_scrim(cx, draw_cy, draw_sz, 7., u);
                    let song = &self.lib.songs[id];
                    let title = song.text("title");
                    let artist_parts = credits(song.text("artist"));
                    let artist = if artist_parts.len() > 1 {
                        artist_parts.join(" · ")
                    } else {
                        song.text("artist").to_owned()
                    };
                    let mut ov = c.clone();
                    ov.p = c.p.with_clip_rect(
                        c.rect(cx - draw_sz * 0.5, draw_cy - draw_sz * 0.5, draw_sz, draw_sz)
                            .intersect(c.p.clip_rect()),
                    );
                    ov.fade(u);
                    let pad = 7.5;
                    let text_w = (draw_sz - pad * 2.).max(16.);
                    let text_x = cx - draw_sz * 0.5 + pad;
                    let bot = draw_cy + draw_sz * 0.5;
                    let title_y = bot - 28.5 + 9.5 * (1. - u);
                    let split_y = bot - 18.2 + 11. * (1. - u);
                    let artist_y = bot - 9.8 + 13.5 * (1. - u);
                    ov.weight("SST Bold").glow_label(
                        text_x,
                        title_y,
                        text_w,
                        (draw_sz * 0.102).clamp(10.5, 12.6),
                        mix(WHITE, GOLD, 0.20 * u),
                        GOLD,
                        0.42 * u,
                        title,
                        false,
                    );
                    let line_w = (text_w * 0.44) * u;
                    if line_w > 1. {
                        ov.fill(
                            text_x,
                            split_y,
                            line_w,
                            1.0,
                            0.5,
                            GOLD.gamma_multiply(0.72 * u),
                        );
                    }
                    ov.weight("SST Medium").glow_label(
                        text_x,
                        artist_y,
                        text_w,
                        (draw_sz * 0.088).clamp(9.2, 11.0),
                        mix(rgba(214), GOLD, 0.30 * u),
                        GOLD,
                        0.26 * u,
                        &artist,
                        false,
                    );
                }
                focus.rim(c, cx, draw_cy, draw_sz, 7.);
                if art_feel.clicked {
                    self.select(
                        id,
                        Library,
                        &(0..self.lib.songs.len()).rev().collect::<Vec<_>>(),
                    )
                }
            }
        } else {
            let buttons = if PC {
                vec![(Queue, "Play queue"), (Sound, "Sound"), (Disc, "Discman")]
            } else {
                vec![(Queue, "Play queue"), (Sound, "Sound")]
            };
            let col = (w - 28.) / buttons.len() as f32;
            let py = foot + (bottom - foot - 36.).max(0.) * 0.4;
            for (i, (page, name)) in buttons.into_iter().enumerate() {
                let px = 18. + col * i as f32;
                let pc = &self.entrance(c, px + (col - 8.) * 0.5, py + 17.5);
                if self.pill(pc, px, py, col - 8., 35., name) {
                    self.goto(page)
                }
            }
        }
        self.mini(c)
    }

    fn lists_page(&mut self, c: &Canvas, w: f32, page: Page) {
        let lists = page == Playlists;
        // (title, detail, dest, collection_name, custom_list_index)
        let mut rows: Vec<(String, String, Page, String, Option<usize>)> = Vec::new();
        if lists {
            let half = (w - 46.) * 0.5;
            // Gold-accented "+ New playlist" pill
            let new_feel = c.feel(Id::new("new-playlist-btn"), 18., 65., half, 38., GOLD);
            if new_feel.glow > 0.01 {
                c.ambient_ellipse(
                    c.at(18. + half * 0.5, 84.),
                    (half * 0.55) * c.s,
                    24. * c.s,
                    GOLD,
                    0.18 * new_feel.glow,
                );
            }
            c.fill(
                18.,
                65.,
                half,
                38.,
                19.,
                mix(GOLD, WHITE, 0.16 * new_feel.hover + 0.12 * new_feel.impact),
            );
            c.weight("SST Bold").text(
                18. + half * 0.5,
                84.,
                13.5,
                Color32::from_rgb(28, 22, 11),
                "+ New playlist",
            );
            if new_feel.clicked {
                self.open_playlist_dialog(PlaylistDialog::Create {
                    name: String::new(),
                    add_song: None,
                });
            }
            if self.pill(c, 28. + half, 65., half, 38., "Save queue") {
                let paths: Vec<_> = self.q["order"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| {
                        self.lib
                            .songs
                            .get(v.as_u64()? as usize)
                            .map(|s| s.path.clone())
                    })
                    .collect();
                if !paths.is_empty() {
                    let name = format!(
                        "{:02}   {}",
                        self.shell.lists.len() + 1,
                        self.song().text("title")
                    );
                    self.shell.lists.push((name, paths));
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.save();
                    self.notice("Queue saved as playlist");
                }
            }
            rows.push((
                "Play queue".into(),
                "Current order".into(),
                Queue,
                String::new(),
                None,
            ));
            rows.push((
                "Favorites".into(),
                "Starred songs".into(),
                Favorites,
                String::new(),
                None,
            ));
            for (orig_idx, (title, paths)) in self.shell.lists.iter().enumerate().rev() {
                rows.push((
                    title.clone(),
                    format!(
                        "{} {}",
                        paths.len(),
                        if paths.len() == 1 { "track" } else { "tracks" }
                    ),
                    Collection,
                    title.clone(),
                    Some(orig_idx),
                ))
            }
        } else {
            if self.pill(c, 18., 65., w - 36., 38., "Manage music folder") {
                self.goto(Folder)
            }
            let mut groups = BTreeMap::new();
            for song in &self.lib.songs {
                if let Some(d) = song.path.parent() {
                    *groups.entry(d).or_insert(0usize) += 1
                }
            }
            for (folder, n) in groups {
                let path = folder.to_string_lossy().into_owned();
                let title = if folder == self.lib.root.join("demo") {
                    "Demo collection".into()
                } else {
                    folder
                        .file_name()
                        .map_or(path.clone(), |v| v.to_string_lossy().into_owned())
                };
                rows.push((
                    title,
                    format!("{} tracks   ·   {}", n, path),
                    Collection,
                    path,
                    None,
                ));
            }
        }
        let h = c.h - 116. - if self.shell.wide { 12. } else { 76. };
        let max_scroll = (rows.len() as f32 * 64. - h).max(0.);
        self.shell.scroll_main.offset = self.scroll;
        self.scroll = self.shell.scroll_main.step(
            c.p.ctx(),
            c.inside(0., 115., w, h),
            c.held,
            c.s,
            max_scroll,
            self.time,
        );
        let (just_pressed, right_click) = c
            .p
            .ctx()
            .input(|i| (i.pointer.primary_pressed(), i.pointer.secondary_clicked()));
        if just_pressed {
            self.shell.hold_consumed = false;
        }
        let mut area = c.clone();
        // Clip strictly vertically for scroll bounds while leaving horizontal glow unclipped.
        area.p = c.p.with_clip_rect(Rect::from_min_max(
            pos2(c.pane.left(), c.at(0., 115.).y),
            pos2(c.pane.right(), c.at(0., 115. + h).y),
        ));
        let in_list = c.inside(0., 115., w, h);
        let mut open_pl_menu: Option<usize> = None;
        for (i, (title, detail, dest, name, list_idx)) in rows.into_iter().enumerate() {
            let y = 115. + 64. * i as f32 - self.scroll;
            if y < 50. || y > 115. + h {
                continue;
            }
            let vis = ((y + 64. - 115.).min(115. + h - y) / 46.).clamp(0., 1.);
            let mut row = area.clone();
            row.fade(ease(vis));
            let feel = row.feel(Id::new(("list-row", i)), 12., y, w - 24., 62., GOLD);
            row.surface_glow(12., y + 31., w - 24., 62., feel, false, GOLD);
            self.glow_icon(
                &row,
                if lists {
                    "btn_music_library_filter_playlists_normal"
                } else {
                    "btn_music_library_filter_folders_normal"
                },
                36.,
                y + 31.,
                27. + feel.hover * 2. - feel.press * 2.,
                27. + feel.hover * 2. - feel.press * 2.,
                mix(GOLD, WHITE, feel.glow * 0.3),
                GOLD,
                feel.glow.max(0.22),
            );
            let label_w = if list_idx.is_some() { w - 116. } else { w - 86. };
            row.weight("SST Bold").glow_label(
                62. + feel.hover * 1.8,
                y + 21.,
                label_w,
                15.,
                mix(WHITE, GOLD, feel.glow * 0.78),
                GOLD,
                feel.glow,
                &title,
                false,
            );
            row.glow_label(
                62. + feel.hover * 1.8,
                y + 42.,
                label_w,
                11.,
                mix(DIM, mix(WHITE, GOLD, 0.4), feel.glow * 0.55),
                GOLD,
                feel.glow * 0.55,
                &detail,
                false,
            );
            let mut more_clicked = false;
            if let Some(orig_idx) = list_idx {
                let more_feel = row.feel(
                    Id::new(("list-more", i)),
                    w - 44.,
                    y + 6.,
                    32.,
                    50.,
                    GOLD,
                );
                let mg = more_feel.glow.max(feel.glow * 0.32);
                if more_feel.glow > 0.02 {
                    row.ambient_glow(
                        row.at(w - 28., y + 31.),
                        18. * row.s,
                        GOLD,
                        0.18 * more_feel.glow,
                    );
                }
                let col = mix(rgba(162), GOLD, mg);
                let dr = 1.65 + more_feel.hover * 0.22 - more_feel.press * 0.2;
                for dy in [-5.4, 0., 5.4] {
                    row.circle(w - 28., y + 31. + dy, dr, col);
                }
                if more_feel.clicked {
                    open_pl_menu = Some(orig_idx);
                    more_clicked = true;
                } else if in_list && right_click && c.inside(12., y, w - 24., 62.) {
                    open_pl_menu = Some(orig_idx);
                    more_clicked = true;
                } else if in_list && just_pressed && c.inside(12., y, w - 58., 62.) {
                    self.shell.hold_row = Some((orig_idx, Some(usize::MAX), self.time, c.pointer));
                }
            }
            if !more_clicked && feel.clicked && !self.shell.hold_consumed {
                if dest == Collection {
                    if lists {
                        self.shell.sort = SortMode::Added;
                        self.shell.sort_desc = false;
                    } else {
                        self.shell.sort = SortMode::Title;
                        self.shell.sort_desc = false;
                    }
                    self.collection(if lists { "list" } else { "directory" }, name)
                } else {
                    self.open_group(dest)
                }
            }
        }
        // Long-press on custom playlist row opens Playlist Action Menu.
        if let Some((orig_idx, Some(usize::MAX), t0, origin)) = self.shell.hold_row {
            if !c.held || (c.pointer - origin).length() > 10. || open_pl_menu.is_some() {
                self.shell.hold_row = None;
            } else if self.time - t0 >= 0.42 {
                #[cfg(target_os = "android")]
                crate::android_bt::haptic();
                open_pl_menu = Some(orig_idx);
                self.shell.hold_row = None;
                self.shell.hold_consumed = true;
            }
        }
        if let Some(orig_idx) = open_pl_menu {
            self.open_playlist_menu(orig_idx);
            self.shell.hold_row = None;
        }
    }
}
