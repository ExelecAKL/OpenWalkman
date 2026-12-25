// Unified Walkman Connect UI, Spotify Connect-style Audio Handoff/Casting,
// Bidirectional Offline Remote Control & Quick Share Transfer handlers.

#[derive(Clone, Debug)]
struct IncomingCastSession {
    from_id: String,
    from_name: String,
    audio_path: PathBuf,
    lyric_path: Option<PathBuf>,
    from_local_library: bool,
    song_id: usize,
}

impl App {
    fn connect_save_dir(&self) -> PathBuf {
        let base = self
            .shell
            .folders
            .first()
            .cloned()
            .unwrap_or_else(|| self.lib.folder.join("Music"));
        base.join("Walkman Connect")
    }

    fn connect_cast_cache_dir(&self) -> PathBuf {
        self.lib.folder.join("cast_cache")
    }

    fn build_local_connect_state(&self) -> crate::connect::RemotePlaybackState {
        let idle = self.idle_session();
        let (title, artist, album, format, dur, fname, fsize, cover_hash) =
            if idle || self.lib.songs.is_empty() {
                (
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    0.0,
                    String::new(),
                    0,
                    String::new(),
                )
            } else {
                let s = self.song();
                let fname = s
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let fsize = s
                    .info
                    .get("file_size")
                    .and_then(|v| v.as_u64())
                    .or_else(|| std::fs::metadata(&s.path).ok().map(|m| m.len()))
                    .unwrap_or(0);
                let chash = if !s.cover.as_os_str().is_empty() {
                    crate::connect::sha256_bytes(s.cover.to_string_lossy().as_bytes())
                        [..16]
                        .to_owned()
                } else {
                    String::new()
                };
                (
                    s.text("title").to_owned(),
                    s.text("artist").to_owned(),
                    s.text("album").to_owned(),
                    s.label().to_owned(),
                    s.duration(),
                    fname,
                    fsize,
                    chash,
                )
            };
        let (cast_from_id, cast_from_name, cast_cached_only) =
            if let Some(ref ic) = self.shell.connect_incoming_cast {
                if ic.song_id == self.id && !idle {
                    (
                        Some(ic.from_id.clone()),
                        Some(ic.from_name.clone()),
                        !ic.from_local_library,
                    )
                } else {
                    (None, None, false)
                }
            } else {
                (None, None, false)
            };
        crate::connect::RemotePlaybackState {
            has_session: !idle && !self.lib.songs.is_empty(),
            playing: self.is_playing(),
            title,
            artist,
            album,
            format,
            position_s: if idle { 0.0 } else { self.position },
            duration_s: dur,
            volume: self.volume(),
            ceiling: self.shell.ceiling,
            shuffled: self.q["shuffled"] == true,
            repeat: self.q["repeat"].as_u64().unwrap_or(0).min(2) as u8,
            cover_hash,
            track_file_name: fname,
            track_file_size: fsize,
            cast_from_device_id: cast_from_id,
            cast_from_name,
            cast_is_cached_only: cast_cached_only,
            song_count: self.lib.songs.len(),
        }
    }

    fn sync_connect_library_index(&mut self) {
        let cache_dir = self.connect_cast_cache_dir();
        let entries: Vec<crate::connect::LocalLibraryEntry> = self
            .lib
            .songs
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.path.starts_with(&cache_dir))
            .map(|(id, s)| {
                let file_name = s
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let file_size = s
                    .info
                    .get("file_size")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                crate::connect::LocalLibraryEntry {
                    id,
                    title: s.text("title").to_owned(),
                    artist: s.text("artist").to_owned(),
                    album: s.text("album").to_owned(),
                    format: s.label().to_owned(),
                    duration_s: s.duration(),
                    hires: s.info["hires"] == true || s.bits() == 1,
                    path: s.path.clone(),
                    file_name,
                    file_size,
                }
            })
            .collect();
        self.shell.connect.update_local_library(entries);
        self.shell.connect_last_lib_rev = self.shell.list_rev;
    }

    fn collect_song_with_lyrics(&self, song_id: usize) -> Vec<PathBuf> {
        let Some(song) = self.lib.songs.get(song_id) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if song.path.is_file() {
            out.push(song.path.clone());
        }
        let lyric = song.words.clone().or_else(|| {
            crate::lyrics::sidecar_for_song(
                &song.path,
                song.text("title"),
                song.text("artist"),
            )
        });
        if let Some(lp) = lyric {
            if lp.is_file() {
                out.push(lp);
            }
        }
        out
    }

    fn start_connect_send_tracks(&mut self, song_ids: Vec<usize>, label: String) {
        if song_ids.is_empty() {
            self.notice("No tracks to send");
            return;
        }
        self.shell.connect_send_picker = Some((song_ids, label));
        self.shell.connect_sub_tab = 1;
        self.goto(Connect);
    }

    fn send_tracks_to_peer(&mut self, peer: crate::connect::DiscoveredPeer, song_ids: &[usize]) {
        let mut files = Vec::new();
        for &sid in song_ids {
            files.extend(self.collect_song_with_lyrics(sid));
        }
        if files.is_empty() {
            self.notice("Selected tracks could not be read from disk");
            return;
        }
        self.notice(format!("Sending {} file(s) to {}…", files.len(), peer.name));
        self.shell.connect.send_files(peer, files);
    }

    fn cast_song_to_peer(
        &mut self,
        peer: crate::connect::DiscoveredPeer,
        song_id: usize,
        start_pos_s: f64,
        purpose: crate::connect::TransferPurpose,
    ) {
        let Some(song) = self.lib.songs.get(song_id) else {
            return;
        };
        if !song.path.is_file() {
            self.notice("Track file unavailable on disk");
            return;
        }
        let audio_path = song.path.clone();
        let lyric_path = song.words.clone().or_else(|| {
            crate::lyrics::sidecar_for_song(
                &song.path,
                song.text("title"),
                song.text("artist"),
            )
        });
        let audio_file_name = audio_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "track.flac".into());
        let audio_file_size = std::fs::metadata(&audio_path).map(|m| m.len()).unwrap_or(0);
        let lyric_file_name = lyric_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        let meta = crate::connect::CastPlayMeta {
            start_position_s: start_pos_s.max(0.0),
            title: song.text("title").to_owned(),
            artist: song.text("artist").to_owned(),
            album: song.text("album").to_owned(),
            format: song.label().to_owned(),
            duration_s: song.duration(),
            auto_play: true,
            source_device_id: self.shell.connect.device_id().to_owned(),
            source_device_name: self.shell.connect.device_name(),
            audio_file_name,
            audio_file_size,
            lyric_file_name,
        };
        if purpose == crate::connect::TransferPurpose::CastPlay {
            // Spotify Connect handoff: immediately pause/stop local output so audio moves cleanly!
            self.stop_player();
            self.sync_bg_deck();
            self.sync_os_media(true);
            self.shell.connect_selected_peer = Some(peer.device_id.clone());
            self.shell.connect_sub_tab = 0;
            self.shell.connect_precast_sent = None;
            self.notice(format!("Handing off audio to {}…", peer.name));
        }
        self.shell
            .connect
            .cast_track(peer, audio_path, lyric_path, meta, purpose);
    }

    fn return_cast_to_this_device(&mut self) {
        let Some((peer_id, peer_name, ip, port)) = self.shell.connect_active_output.take() else {
            return;
        };
        let resume_pos = self
            .shell
            .connect_peer_states
            .get(&peer_id)
            .map(|s| s.position_s)
            .unwrap_or(self.position);
        let peer = self
            .shell
            .connect
            .peers()
            .into_iter()
            .find(|p| p.device_id == peer_id)
            .unwrap_or_else(|| crate::connect::DiscoveredPeer {
                device_id: peer_id,
                name: peer_name.clone(),
                os: String::new(),
                ip,
                tcp_port: port,
                playing: false,
                title: String::new(),
                artist: String::new(),
                trusted: true,
                last_seen: std::time::Instant::now(),
                manual: true,
            });
        self.shell
            .connect
            .send_remote_cmd(peer, crate::connect::RemoteCmd::StopCast);
        self.shell.connect_precast_sent = None;
        if !self.lib.songs.is_empty() {
            self.has_session = true;
            self.position = resume_pos.clamp(0.0, self.song().duration().max(0.0));
            self.start();
        }
        self.notice(format!("Returned playback from {peer_name}"));
    }

    fn save_incoming_cast_to_library(&mut self) {
        let Some(ic) = self.shell.connect_incoming_cast.clone() else {
            return;
        };
        if ic.from_local_library || !ic.audio_path.is_file() {
            self.notice("Already in your library");
            return;
        }
        let save_dir = self.connect_save_dir();
        if let Err(e) = std::fs::create_dir_all(&save_dir) {
            self.notice(format!("Could not create folder: {e}"));
            return;
        }
        let Some(fname) = ic.audio_path.file_name().map(|n| n.to_string_lossy().into_owned())
        else {
            return;
        };
        let dst_audio = save_dir.join(&fname);
        if let Err(e) = std::fs::copy(&ic.audio_path, &dst_audio) {
            self.notice(format!("Save failed: {e}"));
            return;
        }
        let mut dst_lyric = None;
        if let Some(lp) = &ic.lyric_path {
            if lp.is_file() {
                if let Some(lfname) = lp.file_name() {
                    let target = save_dir.join(lfname);
                    if std::fs::copy(lp, &target).is_ok() {
                        dst_lyric = Some(target);
                    }
                }
            }
        }
        if let Some(song) = self.lib.songs.get_mut(ic.song_id) {
            song.path = dst_audio;
            if let Some(dl) = dst_lyric {
                song.words = Some(dl);
            }
        }
        if let Some(ic_mut) = self.shell.connect_incoming_cast.as_mut() {
            ic_mut.from_local_library = true;
        }
        if let Some(parent) = save_dir.parent() {
            let p = parent.to_path_buf();
            if !self.shell.folders.contains(&p) {
                self.shell.folders.push(p);
            }
        }
        self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
        self.save();
        self.notice("Saved track to Walkman Connect library");
    }

    fn pump_connect(&mut self, ctx: &Context) {
        if std::env::var_os("WM_PREVIEW").is_some() {
            return;
        }
        // Keep local library index fresh for remote search & zero-copy cast matching
        if self.shell.connect_last_lib_rev != self.shell.list_rev {
            self.sync_connect_library_index();
        }
        // Push local playback snapshot every ~0.35s so remote controllers stay live
        if self.time - self.shell.connect_last_state_push >= 0.35 {
            self.shell.connect_last_state_push = self.time;
            let st = self.build_local_connect_state();
            let cover = if self.idle_session() || self.lib.songs.is_empty() {
                PathBuf::new()
            } else {
                self.song().cover.clone()
            };
            self.shell
                .connect
                .update_local_state(st, cover, self.connect_save_dir());
        }

        // Poll selected or active-cast peer's live state
        let poll_interval = if self.page == Connect { 0.65 } else { 1.25 };
        if self.time - self.shell.connect_last_poll >= poll_interval {
            let target_id = self
                .shell
                .connect_active_output
                .as_ref()
                .map(|(id, _, _, _)| id.clone())
                .or_else(|| {
                    (self.page == Connect)
                        .then(|| self.shell.connect_selected_peer.clone())
                        .flatten()
                });
            if let Some(tid) = target_id {
                self.shell.connect_last_poll = self.time;
                if let Some(peer) = self
                    .shell
                    .connect
                    .peers()
                    .into_iter()
                    .find(|p| p.device_id == tid)
                {
                    let known_hash = self
                        .shell
                        .connect_peer_covers
                        .get(&tid)
                        .map(|(h, _)| h.clone())
                        .unwrap_or_default();
                    self.shell.connect.poll_peer_state(peer, known_hash);
                }
            }
        }

        // Auto next-track pre-casting (~10 s before cast track finishes) & seamless queue advance!
        if let Some((ref peer_id, _, _, _)) = self.shell.connect_active_output.clone() {
            if let Some(rstate) = self.shell.connect_peer_states.get(peer_id).cloned() {
                if rstate.cast_from_device_id.as_deref() == Some(self.shell.connect.device_id())
                    && rstate.duration_s > 12.0
                {
                    let rem = rstate.duration_s - rstate.position_s;
                    if rstate.playing && rem <= 10.5 && rem > 1.5 {
                        if let Some(next_id) = self.queue_neighbor(1) {
                            if self.shell.connect_precast_sent != Some((self.id, next_id)) {
                                self.shell.connect_precast_sent = Some((self.id, next_id));
                                if let Some(peer) = self
                                    .shell
                                    .connect
                                    .peers()
                                    .into_iter()
                                    .find(|p| p.device_id == *peer_id)
                                {
                                    self.cast_song_to_peer(
                                        peer,
                                        next_id,
                                        0.0,
                                        crate::connect::TransferPurpose::CastPreload,
                                    );
                                }
                            }
                        }
                    } else if !rstate.playing
                        && rstate.position_s >= rstate.duration_s - 0.85
                        && self.shell.connect_precast_sent.is_some_and(|(cur, _)| cur == self.id)
                    {
                        if let Some((_, next_id)) = self.shell.connect_precast_sent.take() {
                            if let Some(peer) = self
                                .shell
                                .connect
                                .peers()
                                .into_iter()
                                .find(|p| p.device_id == *peer_id)
                            {
                                self.command(json!({"op": "select", "id": next_id}), false);
                                self.cast_song_to_peer(
                                    peer,
                                    next_id,
                                    0.0,
                                    crate::connect::TransferPurpose::CastPlay,
                                );
                            }
                        }
                    }
                }
            }
        }

        // Process all incoming Connect events
        let events = self.shell.connect.drain_events();
        for ev in events {
            use crate::connect::{ConnectEvent, RemoteCmd, TransferPurpose};
            match ev {
                ConnectEvent::ConsentNeeded(req) => {
                    self.shell.connect_consent_queue.push_back(req);
                    self.shell.modal_closing = false;
                    if self.shell.modal_t < 0.05 {
                        self.shell.modal_t = 0.0;
                    }
                    ctx.request_repaint();
                }
                ConnectEvent::PeerTrusted(tp) => {
                    if let Some(ex) = self
                        .shell
                        .connect_trusted
                        .iter_mut()
                        .find(|p| p.device_id == tp.device_id)
                    {
                        *ex = tp;
                    } else {
                        self.shell.connect_trusted.push(tp);
                    }
                    self.save();
                }
                ConnectEvent::PeerStateUpdated { peer_id, state } => {
                    self.shell.connect_peer_states.insert(peer_id, state);
                    ctx.request_repaint();
                }
                ConnectEvent::PeerCoverReceived {
                    peer_id,
                    cover_hash,
                    bytes,
                } => {
                    if let Ok(im) = image::load_from_memory(&bytes) {
                        let rgba = im.into_rgba8();
                        let tex = ctx.load_texture(
                            format!("connect-cover-{peer_id}-{cover_hash}"),
                            ColorImage::from_rgba_unmultiplied(
                                [rgba.width() as usize, rgba.height() as usize],
                                &rgba,
                            ),
                            TextureOptions::LINEAR,
                        );
                        self.shell
                            .connect_peer_covers
                            .insert(peer_id, (cover_hash, tex));
                        ctx.request_repaint();
                    }
                }
                ConnectEvent::PeerLibraryResults {
                    peer_id,
                    query,
                    items,
                } => {
                    if self.shell.connect_selected_peer.as_deref() == Some(peer_id.as_str()) {
                        self.shell.connect_peer_lib = items;
                        self.shell.connect_peer_lib_loaded_for = Some((peer_id, query));
                        ctx.request_repaint();
                    }
                }
                ConnectEvent::RemoteCommandReceived {
                    from_name, cmd, ..
                } => {
                    match cmd {
                        RemoteCmd::Play => {
                            if !self.is_playing() {
                                self.toggle();
                            }
                        }
                        RemoteCmd::Pause => {
                            if self.is_playing() {
                                self.toggle();
                            }
                        }
                        RemoteCmd::Toggle => self.toggle(),
                        RemoteCmd::Next => self.step("next"),
                        RemoteCmd::Prev => self.step("prev"),
                        RemoteCmd::Seek { position_s } => self.jump(position_s),
                        RemoteCmd::SetVolume { volume } => {
                            self.set_volume(volume);
                            self.save();
                        }
                        RemoteCmd::ToggleShuffle => {
                            self.q = self.queue.update(&json!({"op": "shuffle"}));
                            self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                            self.sync_bg_deck();
                            self.sync_os_media(true);
                        }
                        RemoteCmd::CycleRepeat => {
                            self.q = self.queue.update(&json!({"op": "repeat"}));
                            self.sync_bg_deck();
                            self.sync_os_media(true);
                        }
                        RemoteCmd::PlayTrack { id } => {
                            if id < self.lib.songs.len() {
                                let all: Vec<usize> = (0..self.lib.songs.len()).collect();
                                self.select(id, Library, &all);
                            }
                        }
                        RemoteCmd::QueueTrack { id } => {
                            if id < self.lib.songs.len() {
                                self.q = self.queue.update(&json!({"op": "append", "id": id}));
                                self.sync_bg_deck();
                                self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                                self.notice(format!("Queued by {from_name}"));
                            }
                        }
                        RemoteCmd::StopCast => {
                            if self.is_playing() {
                                self.stop_player();
                                self.sync_bg_deck();
                                self.sync_os_media(true);
                            }
                            self.shell.connect_incoming_cast = None;
                            self.shell.connect.clean_cast_cache();
                            self.notice(format!("Returned playback to {from_name}"));
                        }
                        RemoteCmd::SaveCastToLibrary => {
                            self.save_incoming_cast_to_library();
                        }
                        RemoteCmd::QueryLibrary { .. } => {}
                    }
                    // Immediately push refreshed local state so remote UI reflects changes instantly
                    let st = self.build_local_connect_state();
                    let cover = if self.idle_session() || self.lib.songs.is_empty() {
                        PathBuf::new()
                    } else {
                        self.song().cover.clone()
                    };
                    self.shell
                        .connect
                        .update_local_state(st, cover, self.connect_save_dir());
                }
                ConnectEvent::FilesReceived {
                    from_name,
                    saved_paths,
                } => {
                    let count = saved_paths.len();
                    if let Some(parent) = self.connect_save_dir().parent() {
                        let p = parent.to_path_buf();
                        if !self.shell.folders.contains(&p) {
                            self.shell.folders.push(p);
                        }
                    }
                    let mut imported_songs = 0usize;
                    let mut lyric_paths = Vec::new();
                    for path in saved_paths {
                        if crate::lyrics::is_lyric_file(&path) {
                            lyric_paths.push(path);
                        } else if self.lib.import(&path).is_ok() {
                            imported_songs += 1;
                        }
                    }
                    // Attach any received lyric sidecars to matching library songs
                    for lp in lyric_paths {
                        let lkey = lp
                            .file_stem()
                            .map(|s| crate::lyrics::normalize_match_key(&s.to_string_lossy()))
                            .unwrap_or_default();
                        if !lkey.is_empty() {
                            for song in &mut self.lib.songs {
                                if song.path.file_stem().is_some_and(|st| {
                                    crate::lyrics::normalize_match_key(&st.to_string_lossy())
                                        == lkey
                                }) {
                                    song.words = Some(lp.clone());
                                }
                            }
                        }
                    }
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.shell.counts = None;
                    self.save();
                    self.notice(format!(
                        "Received {} ({} file{}) from {}",
                        if imported_songs == 1 {
                            "1 track".to_owned()
                        } else {
                            format!("{imported_songs} tracks")
                        },
                        count,
                        if count == 1 { "" } else { "s" },
                        from_name
                    ));
                }
                ConnectEvent::CastPlayReceived {
                    from_id,
                    from_name,
                    audio_path,
                    lyric_path,
                    meta,
                    from_local_library,
                } => {
                    let song_idx = if from_local_library {
                        self.lib
                            .songs
                            .iter()
                            .position(|s| s.path == audio_path)
                            .or_else(|| self.lib.import(&audio_path).ok())
                    } else {
                        self.lib.import(&audio_path).ok()
                    };
                    if let Some(sid) = song_idx {
                        if let Some(lp) = &lyric_path {
                            if let Some(s) = self.lib.songs.get_mut(sid) {
                                s.words = Some(lp.clone());
                            }
                        }
                        self.shell.connect_incoming_cast = Some(IncomingCastSession {
                            from_id,
                            from_name: from_name.clone(),
                            audio_path,
                            lyric_path,
                            from_local_library,
                            song_id: sid,
                        });
                        // Stop casting out if we were previously casting elsewhere
                        self.shell.connect_active_output = None;
                        self.has_session = true;
                        self.id = sid;
                        self.prev = sid;
                        let all: Vec<usize> = (0..self.lib.songs.len()).collect();
                        self.q = self.queue.update(&json!({
                            "op": "load",
                            "id": sid,
                            "items": all,
                        }));
                        self.lines = self.song().lyrics();
                        self.position = meta
                            .start_position_s
                            .clamp(0.0, self.song().duration().max(0.0));
                        self.change = self.time;
                        if meta.auto_play {
                            self.start();
                        }
                        self.notice(format!("Playing from {from_name}"));
                    } else {
                        self.notice(format!("Could not decode cast audio from {from_name}"));
                    }
                }
                ConnectEvent::CastPreloaded { .. } => {
                    // Ready in cast_cache/ for zero-copy instant switch when track ends!
                }
                ConnectEvent::CastOutputActive {
                    peer_id,
                    peer_name,
                    peer_ip,
                    peer_port,
                } => {
                    self.shell.connect_active_output =
                        Some((peer_id.clone(), peer_name.clone(), peer_ip, peer_port));
                    self.shell.connect_selected_peer = Some(peer_id);
                    self.notice(format!("Playing on {peer_name}"));
                    ctx.request_repaint();
                }
                ConnectEvent::TransferFinished {
                    outgoing,
                    purpose,
                    peer_name,
                    count,
                    ok,
                    message,
                } => {
                    if !ok {
                        self.notice(format!("Walkman Connect: {message}"));
                    } else if outgoing && purpose == TransferPurpose::LibrarySave {
                        self.shell.connect_send_picker = None;
                        self.notice(format!("Sent {count} file(s) to {peer_name}"));
                    }
                    ctx.request_repaint();
                }
                ConnectEvent::Notice(msg) => {
                    self.notice(msg);
                }
            }
        }
    }

    /// Crisp vector wireless concentric-wave icon for Walkman Connect.
    fn draw_connect_icon(&self, c: &Canvas, x: f32, y: f32, col: Color32, glow: f32, active: bool) {
        let center = c.at(x, y);
        if glow > 0.02 || active {
            c.ambient_glow(center, 22. * c.s, GOLD, 0.16 * glow.max(if active { 0.45 } else { 0. }));
        }
        let sw = 1.45 * c.s;
        c.circle(x, y + 3.8, 2.2, col);
        for (rad, a_start, a_end) in [
            (6.2f32, -138.0f32, -42.0f32),
            (10.2f32, -142.0f32, -38.0f32),
        ] {
            let steps = 12;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let deg = a_start + (a_end - a_start) * (i as f32 / steps as f32);
                let v = Vec2::angled(deg.to_radians()) * (rad * c.s);
                pts.push(c.at(x, y + 3.8) + v);
            }
            c.p.add(Shape::line(pts, Stroke::new(sw, col)));
        }
    }

    /// Slim gold active-output banner displayed on Now Playing / mini bar when casting to another Walkman.
    fn render_cast_banner(&mut self, c: &Canvas, y: f32) -> bool {
        if let Some((_, ref peer_name, _, _)) = self.shell.connect_active_output.clone() {
            let bf = c.feel(Id::new("cast-out-banner"), 16., y, 328., 32., GOLD);
            c.fill(16., y, 328., 32., 16., Color32::from_rgb(34, 28, 16));
            c.p.rect_stroke(
                c.rect(16., y, 328., 32.),
                16. * c.s,
                Stroke::new(0.85 * c.s, GOLD.gamma_multiply(0.68)),
                StrokeKind::Inside,
            );
            c.circle(30., y + 16., 3.5, GOLD);
            c.weight("SST Medium").label(
                40.,
                y + 16.,
                194.,
                11.8,
                GOLD,
                &format!("Playing on {peer_name}"),
                false,
            );
            let sf = c.feel(Id::new("cast-switch-back"), 240., y + 4., 98., 24., GOLD);
            c.fill(
                240.,
                y + 4.,
                98.,
                24.,
                12.,
                mix(GOLD, WHITE, sf.hover * 0.16),
            );
            c.weight("SST Bold").text(
                289.,
                y + 16.,
                11.,
                Color32::from_rgb(20, 16, 10),
                "Switch back",
            );
            if sf.clicked {
                self.return_cast_to_this_device();
            } else if bf.clicked {
                self.goto(Connect);
            }
            return true;
        }
        if let Some(ref ic) = self.shell.connect_incoming_cast.clone() {
            if ic.song_id == self.id && !self.idle_session() {
                c.fill(16., y, 328., 32., 16., Color32::from_rgb(24, 22, 18));
                c.p.rect_stroke(
                    c.rect(16., y, 328., 32.),
                    16. * c.s,
                    Stroke::new(0.75 * c.s, GOLD.gamma_multiply(0.42)),
                    StrokeKind::Inside,
                );
                c.circle(30., y + 16., 3.2, GOLD);
                c.weight("SST Medium").label(
                    40.,
                    y + 16.,
                    if ic.from_local_library { 286. } else { 184. },
                    11.5,
                    rgba(220),
                    &format!("Cast from {}", ic.from_name),
                    false,
                );
                if !ic.from_local_library {
                    let svf = c.feel(Id::new("cast-save-lib"), 230., y + 4., 108., 24., GOLD);
                    c.fill(
                        230.,
                        y + 4.,
                        108.,
                        24.,
                        12.,
                        mix(rgba(36), GOLD, svf.hover * 0.35),
                    );
                    c.p.rect_stroke(
                        c.rect(230., y + 4., 108., 24.),
                        12. * c.s,
                        Stroke::new(0.8 * c.s, GOLD.gamma_multiply(0.6)),
                        StrokeKind::Inside,
                    );
                    c.weight("SST Bold").text(
                        284.,
                        y + 16.,
                        10.8,
                        GOLD,
                        "Save to Library",
                    );
                    if svf.clicked {
                        self.save_incoming_cast_to_library();
                    }
                }
                return true;
            }
        }
        false
    }

    /// Unified Walkman Connect Hub (`Page::Connect`) — Output & Nearby Devices,
    /// Spotify Connect–style Audio Handoff, Offline Remote Control, and Quick Share.
    fn connect_page(&mut self, c: &Canvas) {
        let top = 62.;
        let bottom = c.h - if self.shell.wide { 12. } else { 74. };
        let h = (bottom - top).max(160.);
        let max_scroll = (self.shell.connect_end - h).max(0.);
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
        let enabled = self.shell.connect_enabled;
        let peers = self.shell.connect.peers();
        let progress = self.shell.connect.progress();
        let local_ip = crate::connect::local_ipv4();
        let local_port = self.shell.connect.tcp_port();

        // Pending Quick Share send-tracks banner (when opened from Song ⋮ or Playlist ⋮)
        if let Some((ref ids, ref label)) = self.shell.connect_send_picker.clone() {
            b.fill(14., y, 332., 48., 14., Color32::from_rgb(36, 30, 17));
            b.p.rect_stroke(
                b.rect(14., y, 332., 48.),
                14. * b.s,
                Stroke::new(0.9 * b.s, GOLD.gamma_multiply(0.75)),
                StrokeKind::Inside,
            );
            b.weight("SST Bold")
                .label(26., y + 17., 242., 13., GOLD, &format!("Ready to send: {label}"), false);
            b.label(
                26.,
                y + 34.,
                242.,
                11.,
                rgba(210),
                &format!("Tap Send on any Walkman below ({} track{})", ids.len(), if ids.len() == 1 { "" } else { "s" }),
                false,
            );
            if self.pill(b, 276., y + 10., 60., 28., "Cancel") {
                self.shell.connect_send_picker = None;
            }
            y += 58.;
        }

        // Live Transfer / Cast Progress Banner
        if progress.active {
            let frac = if progress.bytes_total > 0 {
                (progress.bytes_done as f32 / progress.bytes_total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            b.fill(14., y, 332., 66., 14., Color32::from_rgb(20, 22, 28));
            b.p.rect_stroke(
                b.rect(14., y, 332., 66.),
                14. * b.s,
                Stroke::new(0.9 * b.s, GOLD.gamma_multiply(0.65)),
                StrokeKind::Inside,
            );
            let verb = if progress.outgoing { "Sending to" } else { "Receiving from" };
            b.weight("SST Bold").label(
                26.,
                y + 18.,
                220.,
                13.,
                WHITE,
                &format!("{verb} {}", progress.peer_name),
                false,
            );
            b.weight("SST Bold").label(
                248.,
                y + 18.,
                86.,
                11.8,
                GOLD,
                &format!("{:.1} MB/s", progress.speed_mb_s),
                true,
            );
            b.label(
                26.,
                y + 36.,
                308.,
                11.,
                DIM,
                &format!(
                    "{} ({}/{})  ·  {:.0}%",
                    progress.current_file,
                    progress.file_index,
                    progress.file_count,
                    frac * 100.0
                ),
                false,
            );
            b.fill(26., y + 51., 308., 4.0, 2.0, rgba(36));
            b.fill(26., y + 51., (308. * frac).max(6.), 4.0, 2.0, GOLD);
            y += 76.;
            c.p.ctx().request_repaint();
        }

        // Top Identity & Status Card ("This Device")
        let casting_out = self.shell.connect_active_output.is_some();
        let this_active = !casting_out;
        let card_h = 84.;
        b.fill(14., y, 332., card_h, 16., rgba(12));
        b.p.rect_stroke(
            b.rect(14., y, 332., card_h),
            16. * b.s,
            Stroke::new(
                0.85 * b.s,
                if this_active && enabled {
                    GOLD.gamma_multiply(0.55)
                } else {
                    rgba(28)
                },
            ),
            StrokeKind::Inside,
        );
        self.draw_connect_icon(b, 36., y + 30., if enabled { GOLD } else { DIM }, 0.35, enabled);
        let my_name = self.shell.connect.device_name();
        b.weight("SST Bold")
            .label(56., y + 22., 186., 14.5, WHITE, &my_name, false);
        b.label(
            56.,
            y + 40.,
            186.,
            11.4,
            if enabled { GOLD } else { DIM },
            &if !enabled {
                "Offline Connect is turned off".into()
            } else if casting_out {
                format!("Controlling remote  ·  {local_ip}:{local_port}")
            } else {
                format!("This Device  ·  {local_ip}:{local_port}")
            },
            false,
        );
        b.label(
            56.,
            y + 58.,
            274.,
            10.8,
            DIM,
            "100% offline over Wi-Fi or Phone Hotspot  ·  Zero internet",
            false,
        );
        if casting_out {
            let ret_f = b.feel(Id::new("conn-return-here"), 246., y + 16., 88., 30., GOLD);
            b.fill(246., y + 16., 88., 30., 15., mix(GOLD, WHITE, ret_f.hover * 0.15));
            b.weight("SST Bold")
                .text(290., y + 31., 11.4, Color32::from_rgb(20, 16, 10), "Play here");
            if ret_f.clicked {
                self.return_cast_to_this_device();
            }
        } else if self.sa_switch(b, Id::new("conn-master-sw"), 290., y + 30., enabled) {
            self.shell.connect_enabled = !enabled;
            self.shell.connect.set_enabled(self.shell.connect_enabled);
            self.save();
        }
        y += card_h + 14.;

        if !enabled {
            b.label(
                22.,
                y + 18.,
                316.,
                13.,
                DIM,
                "Enable Walkman Connect to discover nearby PCs & Android devices, hand off lossless audio, remote control, and share songs offline.",
                true,
            );
            self.shell.connect_end = y + 90.;
            self.mini(c);
            return;
        }

        // Section: Nearby Walkman Devices
        b.weight("SST Bold").label(
            20.,
            y + 6.,
            200.,
            11.,
            GOLD,
            &format!("NEARBY WALKMAN DEVICES ({})", peers.len()),
            false,
        );
        let man_lbl = if self.shell.connect_manual_open {
            "Hide IP"
        } else {
            "+ Manual IP"
        };
        if self.pill(b, 248., y - 6., 96., 26., man_lbl) {
            self.shell.connect_manual_open = !self.shell.connect_manual_open;
        }
        y += 28.;

        // Optional Manual IPv4 Connect Bar (for isolated guest Wi-Fi routers)
        if self.shell.connect_manual_open {
            b.fill(14., y, 332., 44., 12., Color32::from_rgb(14, 15, 20));
            b.p.rect_stroke(
                b.rect(14., y, 332., 44.),
                12. * b.s,
                Stroke::new(0.8 * b.s, GOLD.gamma_multiply(0.45)),
                StrokeKind::Inside,
            );
            let er = b.rect(24., y + 5., 226., 34.);
            let mut ui = Ui::new(
                b.p.ctx().clone(),
                Id::new("conn-manual-ip-ui"),
                UiBuilder::new().layer_id(b.p.layer_id()).max_rect(er),
            );
            ui.set_clip_rect(er);
            ui.put(
                er,
                TextEdit::singleline(&mut self.shell.connect_manual_ip)
                    .id(Id::new("conn-manual-ip-input"))
                    .hint_text("192.168.x.x (or ip:41721)")
                    .font(FontId::proportional(13. * b.s))
                    .text_color(WHITE)
                    .frame(false)
                    .vertical_align(Align::Center)
                    .margin(0),
            );
            let cf = b.feel(Id::new("conn-manual-go"), 258., y + 7., 80., 30., GOLD);
            b.fill(258., y + 7., 80., 30., 15., mix(GOLD, WHITE, cf.hover * 0.16));
            b.weight("SST Bold")
                .text(298., y + 22., 12., Color32::from_rgb(20, 16, 10), "Connect");
            if cf.clicked {
                let target = self.shell.connect_manual_ip.clone();
                self.shell.connect.add_manual_peer(target);
            }
            y += 52.;
        }

        if peers.is_empty() {
            b.fill(14., y, 332., 76., 14., rgba(10));
            b.p.rect_stroke(
                b.rect(14., y, 332., 76.),
                14. * b.s,
                Stroke::new(0.75 * b.s, rgba(24)),
                StrokeKind::Inside,
            );
            b.weight("SST Medium").text(
                180.,
                y + 26.,
                13.5,
                rgba(205),
                "Listening for nearby Walkman devices…",
            );
            b.text(
                180.,
                y + 50.,
                11.2,
                DIM,
                "Open Walkman on your PC & phone on the same Wi-Fi or Hotspot",
            );
            y += 88.;
        } else {
            for (idx, peer) in peers.iter().enumerate() {
                let is_selected = self.shell.connect_selected_peer.as_deref()
                    == Some(peer.device_id.as_str());
                let is_casting = self
                    .shell
                    .connect_active_output
                    .as_ref()
                    .is_some_and(|(id, _, _, _)| id == &peer.device_id);
                let ph = 84.;
                let pf = b.feel(Id::new(("conn-peer-card", idx)), 14., y, 332., ph, GOLD);
                b.fill(
                    14.,
                    y,
                    332.,
                    ph,
                    15.,
                    if is_selected || is_casting {
                        Color32::from_rgb(24, 22, 18)
                    } else {
                        rgba(12)
                    },
                );
                b.p.rect_stroke(
                    b.rect(14., y, 332., ph),
                    15. * b.s,
                    Stroke::new(
                        0.9 * b.s,
                        if is_casting {
                            GOLD.gamma_multiply(0.85)
                        } else if is_selected {
                            GOLD.gamma_multiply(0.50)
                        } else {
                            mix(rgba(26), GOLD, pf.glow * 0.45)
                        },
                    ),
                    StrokeKind::Inside,
                );
                let status_line = if is_casting {
                    "Playing your audio now".to_owned()
                } else if peer.playing && !peer.title.is_empty() {
                    format!("▶ {} · {}", peer.title, peer.artist)
                } else if peer.trusted {
                    format!("{} · Trusted · {}", peer.os, peer.ip)
                } else {
                    format!("{} · {}", peer.os, peer.ip)
                };
                b.weight("SST Bold").label(
                    26.,
                    y + 20.,
                    220.,
                    14.2,
                    if is_casting { GOLD } else { WHITE },
                    &peer.name,
                    false,
                );
                b.label(
                    26.,
                    y + 39.,
                    304.,
                    11.4,
                    if is_casting || peer.playing { GOLD } else { DIM },
                    &status_line,
                    false,
                );
                // Inline action buttons: "Play here" (Spotify Connect handoff) + "Send" (Quick Share)
                let play_lbl = if is_casting { "Switch back" } else { "Play here" };
                let pbf = b.feel(Id::new(("conn-play-here", idx)), 26., y + 51., 144., 25., GOLD);
                b.fill(
                    26.,
                    y + 51.,
                    144.,
                    25.,
                    12.5,
                    if is_casting {
                        rgba(34)
                    } else {
                        mix(GOLD, WHITE, pbf.hover * 0.16)
                    },
                );
                if is_casting {
                    b.p.rect_stroke(
                        b.rect(26., y + 51., 144., 25.),
                        12.5 * b.s,
                        Stroke::new(0.8 * b.s, GOLD.gamma_multiply(0.7)),
                        StrokeKind::Inside,
                    );
                }
                b.weight("SST Bold").text(
                    98.,
                    y + 63.5,
                    11.4,
                    if is_casting {
                        GOLD
                    } else {
                        Color32::from_rgb(20, 16, 10)
                    },
                    play_lbl,
                );

                let sbf = b.feel(Id::new(("conn-send-btn", idx)), 178., y + 51., 156., 25., GOLD);
                b.fill(
                    178.,
                    y + 51.,
                    156.,
                    25.,
                    12.5,
                    mix(rgba(26), rgba(40), sbf.hover),
                );
                b.p.rect_stroke(
                    b.rect(178., y + 51., 156., 25.),
                    12.5 * b.s,
                    Stroke::new(0.8 * b.s, mix(rgba(48), GOLD, sbf.glow * 0.65)),
                    StrokeKind::Inside,
                );
                b.weight("SST Medium").text(
                    256.,
                    y + 63.5,
                    11.4,
                    WHITE,
                    if self.shell.connect_send_picker.is_some() {
                        "Send selected ›"
                    } else {
                        "Quick Share"
                    },
                );

                if pbf.clicked {
                    if is_casting {
                        self.return_cast_to_this_device();
                    } else if !self.lib.songs.is_empty() {
                        let start_p = if self.idle_session() { 0.0 } else { self.position };
                        self.cast_song_to_peer(
                            peer.clone(),
                            self.id,
                            start_p,
                            crate::connect::TransferPurpose::CastPlay,
                        );
                    } else {
                        self.shell.connect_selected_peer = Some(peer.device_id.clone());
                        self.shell.connect_sub_tab = 0;
                        self.shell.connect.poll_peer_state(peer.clone(), String::new());
                    }
                } else if sbf.clicked {
                    self.shell.connect_selected_peer = Some(peer.device_id.clone());
                    self.shell.connect_sub_tab = 1;
                    if let Some((ids, _)) = self.shell.connect_send_picker.clone() {
                        self.send_tracks_to_peer(peer.clone(), &ids);
                    }
                } else if pf.clicked {
                    self.shell.connect_selected_peer = Some(peer.device_id.clone());
                    self.shell.connect.poll_peer_state(peer.clone(), String::new());
                }
                y += ph + 10.;
            }
        }

        // Active Session Panel for Selected Peer (Remote Control | Quick Share)
        let active_peer = self
            .shell
            .connect_selected_peer
            .as_deref()
            .and_then(|sid| peers.iter().find(|p| p.device_id == sid).cloned())
            .or_else(|| peers.first().cloned());

        if let Some(peer) = active_peer {
            if self.shell.connect_selected_peer.as_deref() != Some(peer.device_id.as_str()) {
                self.shell.connect_selected_peer = Some(peer.device_id.clone());
            }
            y += 4.;
            b.hairline_h(18., y, 324., 26);
            y += 14.;

            // Segmented inline tab switcher: Remote Control | Quick Share
            let tw = 162.;
            for (ti, lbl) in ["Now Playing / Remote", "Quick Share"].into_iter().enumerate() {
                let tx = 14. + ti as f32 * (tw + 8.);
                let on = self.shell.connect_sub_tab == ti;
                let tf = b.feel(Id::new(("conn-subtab", ti)), tx, y, tw, 30., GOLD);
                b.fill(tx, y, tw, 30., 15., if on { GOLD } else { rgba(22) });
                b.weight("SST Medium").text(
                    tx + tw * 0.5,
                    y + 15.,
                    11.8,
                    if on {
                        Color32::from_rgb(20, 16, 10)
                    } else {
                        mix(WHITE, GOLD, tf.glow * 0.7)
                    },
                    lbl,
                );
                if tf.clicked {
                    self.shell.connect_sub_tab = ti;
                }
            }
            y += 40.;

            if self.shell.connect_sub_tab == 0 {
                y = self.render_connect_remote_panel(b, &peer, y);
            } else {
                y = self.render_connect_quick_share_panel(b, &peer, y);
            }
        }

        self.shell.connect_end = y + 24.;
        if self.shell.connect_end > h {
            c.fill(
                355.,
                top + h * self.scroll / self.shell.connect_end,
                2.,
                (h * h / self.shell.connect_end).max(24.),
                1.,
                rgba(56),
            );
        }
        self.mini(c);
    }

    fn render_connect_remote_panel(
        &mut self,
        b: &Canvas,
        peer: &crate::connect::DiscoveredPeer,
        mut y: f32,
    ) -> f32 {
        use crate::connect::RemoteCmd;

        let rstate = self
            .shell
            .connect_peer_states
            .get(&peer.device_id)
            .cloned()
            .unwrap_or_default();

        // Live Remote Now Playing Card
        let card_h = 204.;
        b.fill(14., y, 332., card_h, 16., rgba(12));
        b.p.rect_stroke(
            b.rect(14., y, 332., card_h),
            16. * b.s,
            Stroke::new(0.8 * b.s, rgba(28)),
            StrokeKind::Inside,
        );

        // Cover art thumbnail
        let cover_tex = self
            .shell
            .connect_peer_covers
            .get(&peer.device_id)
            .map(|(_, t)| t.clone());
        if let Some(tex) = cover_tex {
            b.art(&tex, 54., y + 46., 58., 8.);
        } else {
            b.fill(25., y + 17., 58., 58., 8., rgba(24));
            self.draw_connect_icon(b, 54., y + 46., GOLD.gamma_multiply(0.75), 0.15, false);
        }

        let title = if rstate.title.is_empty() {
            "Nothing playing on device"
        } else {
            rstate.title.as_str()
        };
        let artist = if rstate.artist.is_empty() {
            peer.name.as_str()
        } else {
            rstate.artist.as_str()
        };
        b.weight("SST Bold")
            .label(94., y + 26., 238., 14.5, WHITE, title, false);
        b.weight("SST Medium")
            .label(94., y + 46., 238., 12.2, rgba(192), artist, false);
        let fmt_txt = if rstate.format.is_empty() {
            format!("{} tracks in library", rstate.song_count)
        } else {
            rstate.format.clone()
        };
        b.label(94., y + 65., 238., 10.8, GOLD, &fmt_txt, false);

        // Interactive Remote Seek Bar
        let bar_y = y + 96.;
        let dur = rstate.duration_s.max(0.01);
        let frac = (rstate.position_s / dur).clamp(0.0, 1.0) as f32;
        b.text(38., bar_y - 11., 10.5, DIM, &clock(rstate.position_s));
        b.text(320., bar_y - 11., 10.5, DIM, &clock(rstate.duration_s));
        let sk_f = b.feel(Id::new("conn-rem-seek"), 24., bar_y - 8., 312., 18., GOLD);
        b.fill(26., bar_y, 308., 3.5, 1.75, rgba(42));
        b.fill(26., bar_y, 308. * frac, 3.5, 1.75, GOLD);
        b.circle(26. + 308. * frac, bar_y + 1.75, 4.5, WHITE);
        if sk_f.clicked && rstate.duration_s > 0.5 {
            let target = ((b.pointer.x - 26.) / 308.).clamp(0.0, 1.0) as f64 * rstate.duration_s;
            self.shell
                .connect
                .send_remote_cmd(peer.clone(), RemoteCmd::Seek { position_s: target });
        }

        // Transport Buttons: Shuffle · Prev · Play/Pause · Next · Repeat
        let ty = y + 132.;
        if self.pill(
            b,
            24.,
            ty - 14.,
            48.,
            28.,
            if rstate.shuffled { "SHF*" } else { "SHF" },
        ) {
            self.shell
                .connect
                .send_remote_cmd(peer.clone(), RemoteCmd::ToggleShuffle);
        }
        if self.pill(b, 80., ty - 14., 52., 28., "⏮") {
            self.shell
                .connect
                .send_remote_cmd(peer.clone(), RemoteCmd::Prev);
        }
        let ppf = b.feel(Id::new("conn-rem-toggle"), 140., ty - 16., 80., 32., GOLD);
        b.fill(140., ty - 16., 80., 32., 16., mix(GOLD, WHITE, ppf.hover * 0.16));
        b.weight("SST Bold").text(
            180.,
            ty,
            13.,
            Color32::from_rgb(20, 16, 10),
            if rstate.playing { "Pause" } else { "Play" },
        );
        if ppf.clicked {
            self.shell
                .connect
                .send_remote_cmd(peer.clone(), RemoteCmd::Toggle);
        }
        if self.pill(b, 228., ty - 14., 52., 28., "⏭") {
            self.shell
                .connect
                .send_remote_cmd(peer.clone(), RemoteCmd::Next);
        }
        let rep_lbl = match rstate.repeat {
            1 => "ALL",
            2 => "1",
            _ => "REP",
        };
        if self.pill(b, 288., ty - 14., 48., 28., rep_lbl) {
            self.shell
                .connect
                .send_remote_cmd(peer.clone(), RemoteCmd::CycleRepeat);
        }

        // Remote Volume Controls (0..ceiling)
        let vy = y + 174.;
        b.label(
            26.,
            vy,
            92.,
            11.8,
            DIM,
            &format!("Vol  {}/{}", rstate.volume, rstate.ceiling.max(1)),
            false,
        );
        if self.pill(b, 126., vy - 13., 48., 26., "−") {
            let v = rstate.volume.saturating_sub(6);
            self.shell
                .connect
                .send_remote_cmd(peer.clone(), RemoteCmd::SetVolume { volume: v });
        }
        if self.pill(b, 182., vy - 13., 48., 26., "+") {
            let v = (rstate.volume + 6).min(rstate.ceiling.max(120));
            self.shell
                .connect
                .send_remote_cmd(peer.clone(), RemoteCmd::SetVolume { volume: v });
        }
        if self.pill(b, 240., vy - 13., 94., 26., "Refresh") {
            self.shell.connect.poll_peer_state(peer.clone(), String::new());
        }
        y += card_h + 14.;

        // Searchable Remote Library Section
        b.weight("SST Bold")
            .label(20., y + 6., 320., 11., GOLD, &format!("{} LIBRARY", peer.name.to_uppercase()), false);
        y += 22.;
        b.fill(14., y, 332., 34., 17., rgba(14));
        b.p.rect_stroke(
            b.rect(14., y, 332., 34.),
            17. * b.s,
            Stroke::new(0.8 * b.s, rgba(34)),
            StrokeKind::Inside,
        );
        let qrect = b.rect(28., y + 2., 228., 30.);
        let mut qui = Ui::new(
            b.p.ctx().clone(),
            Id::new("conn-rem-lib-search"),
            UiBuilder::new().layer_id(b.p.layer_id()).max_rect(qrect),
        );
        qui.set_clip_rect(qrect);
        let qresp = qui.put(
            qrect,
            TextEdit::singleline(&mut self.shell.connect_peer_lib_query)
                .id(Id::new("conn-rem-lib-input"))
                .hint_text("Search remote songs, artists…")
                .font(FontId::proportional(12.5 * b.s))
                .text_color(WHITE)
                .frame(false)
                .vertical_align(Align::Center)
                .margin(0),
        );
        let load_clicked = self.pill(b, 264., y + 3., 76., 28., "Browse");
        let need_initial = self
            .shell
            .connect_peer_lib_loaded_for
            .as_ref()
            .is_none_or(|(pid, _)| pid != &peer.device_id);
        if load_clicked
            || (qresp.lost_focus() && b.p.ctx().input(|i| i.key_pressed(Key::Enter)))
            || (need_initial && peer.trusted)
        {
            self.shell.connect_peer_lib_loaded_for = Some((
                peer.device_id.clone(),
                self.shell.connect_peer_lib_query.clone(),
            ));
            self.shell.connect.send_remote_cmd(
                peer.clone(),
                RemoteCmd::QueryLibrary {
                    query: self.shell.connect_peer_lib_query.clone(),
                    limit: 40,
                },
            );
        }
        y += 42.;

        let items = self.shell.connect_peer_lib.clone();
        if items.is_empty() {
            b.label(
                20.,
                y + 14.,
                320.,
                12.,
                DIM,
                "Tap Browse to view and play songs on this Walkman.",
                true,
            );
            y += 38.;
        } else {
            for (i, item) in items.iter().take(30).enumerate() {
                let rf = b.feel(Id::new(("conn-rem-song", i)), 14., y, 332., 48., GOLD);
                b.surface_glow(14., y + 24., 332., 46., rf, false, GOLD);
                b.weight("SST Medium").glow_label(
                    24.,
                    y + 16.,
                    246.,
                    13.5,
                    mix(WHITE, GOLD, rf.glow * 0.8),
                    GOLD,
                    rf.glow,
                    &item.title,
                    false,
                );
                b.label(
                    24.,
                    y + 34.,
                    246.,
                    11.2,
                    if item.hires { GOLD } else { DIM },
                    &format!("{}  ·  {}", item.artist, item.format),
                    false,
                );
                b.text(308., y + 24., 11., DIM, &clock(item.duration_s));
                if rf.clicked {
                    self.shell
                        .connect
                        .send_remote_cmd(peer.clone(), RemoteCmd::PlayTrack { id: item.id });
                }
                b.hairline_h(22., y + 47., 316., 18);
                y += 48.;
            }
        }
        y
    }

    fn render_connect_quick_share_panel(
        &mut self,
        b: &Canvas,
        peer: &crate::connect::DiscoveredPeer,
        mut y: f32,
    ) -> f32 {
        b.label(
            18.,
            y + 6.,
            324.,
            11.5,
            DIM,
            &format!(
                "Send permanent copies (+ .elrc/.lrc lyrics) directly into {}'s Music folder.",
                peer.name
            ),
            false,
        );
        y += 24.;

        // Mode chips: Songs | Albums | Playlists
        let cw = 104.;
        for (mi, lbl) in ["Songs", "Albums", "Playlists"].into_iter().enumerate() {
            let cx = 16. + mi as f32 * (cw + 8.);
            let on = self.shell.connect_quick_share_mode == mi;
            let mf = b.feel(Id::new(("conn-qs-mode", mi)), cx, y, cw, 28., GOLD);
            b.fill(cx, y, cw, 28., 14., if on { GOLD } else { rgba(22) });
            b.weight("SST Medium").text(
                cx + cw * 0.5,
                y + 14.,
                11.6,
                if on {
                    Color32::from_rgb(20, 16, 10)
                } else {
                    mix(WHITE, GOLD, mf.glow * 0.7)
                },
                lbl,
            );
            if mf.clicked {
                self.shell.connect_quick_share_mode = mi;
            }
        }
        y += 36.;

        // Filter box
        b.fill(14., y, 332., 32., 16., rgba(14));
        b.p.rect_stroke(
            b.rect(14., y, 332., 32.),
            16. * b.s,
            Stroke::new(0.8 * b.s, rgba(32)),
            StrokeKind::Inside,
        );
        let fr = b.rect(28., y + 1., 304., 30.);
        let mut fui = Ui::new(
            b.p.ctx().clone(),
            Id::new("conn-qs-filter"),
            UiBuilder::new().layer_id(b.p.layer_id()).max_rect(fr),
        );
        fui.set_clip_rect(fr);
        fui.put(
            fr,
            TextEdit::singleline(&mut self.shell.connect_quick_share_filter)
                .id(Id::new("conn-qs-filter-input"))
                .hint_text("Filter your library to send…")
                .font(FontId::proportional(12.5 * b.s))
                .text_color(WHITE)
                .frame(false)
                .vertical_align(Align::Center)
                .margin(0),
        );
        y += 40.;

        let q = self.shell.connect_quick_share_filter.trim().to_lowercase();
        let cache_dir = self.connect_cast_cache_dir();
        let mut send_batch: Option<Vec<usize>> = None;

        match self.shell.connect_quick_share_mode {
            0 => {
                // Songs (A-Z)
                let mut rows: Vec<(usize, String, String, String)> = self
                    .lib
                    .songs
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.path.starts_with(&cache_dir))
                    .filter(|(_, s)| {
                        q.is_empty()
                            || s.text("title").to_lowercase().contains(&q)
                            || s.text("artist").to_lowercase().contains(&q)
                            || s.text("album").to_lowercase().contains(&q)
                    })
                    .map(|(id, s)| {
                        (
                            id,
                            s.text("title").to_owned(),
                            s.text("artist").to_owned(),
                            s.label().to_owned(),
                        )
                    })
                    .collect();
                rows.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
                for (i, (sid, title, artist, fmt)) in rows.into_iter().take(40).enumerate() {
                    let sf = b.feel(Id::new(("conn-qs-song", i)), 14., y, 332., 48., GOLD);
                    b.surface_glow(14., y + 24., 332., 46., sf, false, GOLD);
                    b.weight("SST Medium").glow_label(
                        24.,
                        y + 16.,
                        242.,
                        13.5,
                        mix(WHITE, GOLD, sf.glow * 0.8),
                        GOLD,
                        sf.glow,
                        &title,
                        false,
                    );
                    b.label(
                        24.,
                        y + 34.,
                        242.,
                        11.0,
                        DIM,
                        &format!("{artist}  ·  {fmt}"),
                        false,
                    );
                    b.weight("SST Bold")
                        .text(308., y + 24., 11.5, GOLD, "Send ›");
                    if sf.clicked {
                        send_batch = Some(vec![sid]);
                    }
                    b.hairline_h(22., y + 47., 316., 18);
                    y += 48.;
                }
            }
            1 => {
                // Albums (A-Z)
                let mut albums: std::collections::BTreeMap<String, Vec<usize>> =
                    std::collections::BTreeMap::new();
                for (id, s) in self.lib.songs.iter().enumerate() {
                    if s.path.starts_with(&cache_dir) {
                        continue;
                    }
                    let alb = s.text("album").to_owned();
                    if q.is_empty() || alb.to_lowercase().contains(&q) {
                        albums.entry(alb).or_default().push(id);
                    }
                }
                for (i, (alb, ids)) in albums.into_iter().take(40).enumerate() {
                    let af = b.feel(Id::new(("conn-qs-alb", i)), 14., y, 332., 48., GOLD);
                    b.surface_glow(14., y + 24., 332., 46., af, false, GOLD);
                    b.weight("SST Medium").glow_label(
                        24.,
                        y + 16.,
                        242.,
                        13.5,
                        mix(WHITE, GOLD, af.glow * 0.8),
                        GOLD,
                        af.glow,
                        &alb,
                        false,
                    );
                    b.label(
                        24.,
                        y + 34.,
                        242.,
                        11.2,
                        DIM,
                        &format!("{} track{}", ids.len(), if ids.len() == 1 { "" } else { "s" }),
                        false,
                    );
                    b.weight("SST Bold")
                        .text(308., y + 24., 11.5, GOLD, "Send ›");
                    if af.clicked {
                        send_batch = Some(ids);
                    }
                    b.hairline_h(22., y + 47., 316., 18);
                    y += 48.;
                }
            }
            _ => {
                // Playlists
                let lists = self.shell.lists.clone();
                if lists.is_empty() {
                    b.label(20., y + 18., 320., 12.5, DIM, "No custom playlists yet.", true);
                    y += 44.;
                }
                for (i, (name, _)) in lists.iter().enumerate() {
                    if !q.is_empty() && !name.to_lowercase().contains(&q) {
                        continue;
                    }
                    let ids = self.resolve_playlist_ids(i);
                    let pf = b.feel(Id::new(("conn-qs-pl", i)), 14., y, 332., 48., GOLD);
                    b.surface_glow(14., y + 24., 332., 46., pf, false, GOLD);
                    b.weight("SST Medium").glow_label(
                        24.,
                        y + 16.,
                        242.,
                        13.5,
                        mix(WHITE, GOLD, pf.glow * 0.8),
                        GOLD,
                        pf.glow,
                        name,
                        false,
                    );
                    b.label(
                        24.,
                        y + 34.,
                        242.,
                        11.2,
                        DIM,
                        &format!("{} track{}", ids.len(), if ids.len() == 1 { "" } else { "s" }),
                        false,
                    );
                    b.weight("SST Bold")
                        .text(308., y + 24., 11.5, GOLD, "Send ›");
                    if pf.clicked && !ids.is_empty() {
                        send_batch = Some(ids);
                    }
                    b.hairline_h(22., y + 47., 316., 18);
                    y += 48.;
                }
            }
        }

        if let Some(ids) = send_batch {
            self.send_tracks_to_peer(peer.clone(), &ids);
        }
        y
    }

    /// Single unified 4-digit PIN pairing & consent modal for Walkman Connect.
    fn render_connect_consent_modal(&mut self, c: &Canvas) {
        let Some(req) = self.shell.connect_consent_queue.front().cloned() else {
            return;
        };
        let cw = 322.;
        let ch = 266.;
        let cx = (360. - cw) * 0.5;
        let cy = ((c.h - ch) * 0.5).max(18.);
        let _card = Self::draw_modal_card(c, cx, cy, cw, ch);

        self.draw_connect_icon(c, cx + cw * 0.5, cy + 32., GOLD, 0.5, true);
        c.weight("SST Bold")
            .text(cx + cw * 0.5, cy + 62., 16.5, WHITE, "Walkman Connect");
        c.weight("SST Medium").label(
            cx + 18.,
            cy + 85.,
            cw - 36.,
            13.,
            GOLD,
            &format!("{} ({}) · {}", req.peer_name, req.peer_os, req.peer_ip),
            true,
        );
        c.label(
            cx + 18.,
            cy + 106.,
            cw - 36.,
            12.,
            rgba(204),
            &req.action_summary,
            true,
        );

        // Luminous Gold 4-Digit Verification PIN Box
        c.fill(cx + 84., cy + 124., cw - 168., 44., 12., Color32::from_rgb(13, 14, 18));
        c.p.rect_stroke(
            c.rect(cx + 84., cy + 124., cw - 168., 44.),
            12. * c.s,
            Stroke::new(1.0 * c.s, GOLD.gamma_multiply(0.6)),
            StrokeKind::Inside,
        );
        c.weight("SST Bold")
            .text(cx + cw * 0.5, cy + 146., 22., GOLD, &req.pin);

        // Primary CTA: Allow & Trust
        let trust_f = c.feel(
            Id::new("conn-consent-trust"),
            cx + 18.,
            cy + 180.,
            cw - 36.,
            36.,
            GOLD,
        );
        c.fill(
            cx + 18.,
            cy + 180.,
            cw - 36.,
            36.,
            18.,
            mix(GOLD, WHITE, trust_f.hover * 0.16),
        );
        c.weight("SST Bold").text(
            cx + cw * 0.5,
            cy + 198.,
            13.4,
            Color32::from_rgb(20, 16, 10),
            "Allow & Trust Device",
        );

        // Secondary row: Allow Once | Decline
        let bw = (cw - 48.) * 0.5;
        let once = self.pill(c, cx + 18., cy + 224., bw, 32., "Allow Once");
        let deny = self.pill(c, cx + 30. + bw, cy + 224., bw, 32., "Decline");

        let decision = if trust_f.clicked {
            Some(crate::connect::ConsentDecision::AllowAndTrust)
        } else if once {
            Some(crate::connect::ConsentDecision::AllowOnce)
        } else if deny {
            Some(crate::connect::ConsentDecision::Decline)
        } else {
            None
        };
        if let Some(d) = decision {
            self.shell.connect_consent_queue.pop_front();
            self.shell.connect.respond_consent(req.request_id, d);
            if self.shell.connect_consent_queue.is_empty() {
                self.shell.modal_t = 0.0;
                self.shell.modal_closing = false;
            }
        }
    }
}
