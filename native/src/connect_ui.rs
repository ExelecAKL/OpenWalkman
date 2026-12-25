// Unified Walkman Connect: Spotify Connect-style live playback sync,
// containerless Sony Walkman UI, simple confirmation modal & Quick Share.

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

    /// Returns live interpolated playback state of the active remote Walkman when connected.
    fn active_remote_state(&self) -> Option<(String, String, crate::connect::RemotePlaybackState, f64)> {
        let (peer_id, peer_name, _, _) = self.shell.connect_active_output.as_ref()?;
        let (st, at) = self
            .shell
            .connect_peer_states
            .get(peer_id)
            .cloned()
            .unwrap_or_else(|| (crate::connect::RemotePlaybackState::default(), std::time::Instant::now()));
        let elapsed = if st.playing {
            at.elapsed().as_secs_f64().clamp(0.0, 2.5)
        } else {
            0.0
        };
        let pos = if st.duration_s > 0.0 {
            (st.position_s + elapsed).clamp(0.0, st.duration_s)
        } else {
            (st.position_s + elapsed).max(0.0)
        };
        Some((peer_id.clone(), peer_name.clone(), st, pos))
    }

    fn effective_playing(&self) -> bool {
        if let Some((_, _, st, _)) = self.active_remote_state() {
            st.playing
        } else {
            self.is_playing()
        }
    }

    fn effective_volume(&self) -> u8 {
        if let Some((_, _, st, _)) = self.active_remote_state() {
            if st.has_session || st.ceiling > 0 {
                return st.volume;
            }
        }
        self.volume()
    }

    /// Finds a matching local library song for a remote track so full-res cover art & lyrics
    /// appear automatically whenever both devices have the track.
    fn match_remote_local_song(&self, st: &crate::connect::RemotePlaybackState) -> Option<usize> {
        if self.lib.songs.is_empty() {
            return None;
        }
        let matches_song = |s: &Song| -> bool {
            if !st.track_file_name.is_empty()
                && s.path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&st.track_file_name))
            {
                return true;
            }
            !st.title.is_empty()
                && s.text("title").eq_ignore_ascii_case(&st.title)
                && (st.artist.is_empty() || s.text("artist").eq_ignore_ascii_case(&st.artist))
        };
        if let Some(cur) = self.lib.songs.get(self.id) {
            if matches_song(cur) {
                return Some(self.id);
            }
        }
        self.lib.songs.iter().position(matches_song)
    }

    /// Applies an instant optimistic mutation to the active remote peer's cached state so UI
    /// controls feel < 16 ms instantaneous while the persistent TCP packet travels (< 5 ms).
    fn optimistic_remote_update(&mut self, f: impl FnOnce(&mut crate::connect::RemotePlaybackState)) {
        if let Some((ref peer_id, _, _, _)) = self.shell.connect_active_output.clone() {
            let entry = self
                .shell
                .connect_peer_states
                .entry(peer_id.clone())
                .or_insert_with(|| {
                    (
                        crate::connect::RemotePlaybackState::default(),
                        std::time::Instant::now(),
                    )
                });
            let elapsed = if entry.0.playing {
                entry.1.elapsed().as_secs_f64().clamp(0.0, 2.5)
            } else {
                0.0
            };
            entry.0.position_s = (entry.0.position_s + elapsed).max(0.0);
            f(&mut entry.0);
            entry.1 = std::time::Instant::now();
        }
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
                    crate::connect::sha256_bytes(s.cover.to_string_lossy().as_bytes())[..16]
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
        self.shell.connect_send_target = None;
        self.goto(Connect);
    }

    fn send_tracks_to_peer(&mut self, peer: crate::connect::DiscoveredPeer, song_ids: &[usize]) {
        let mut files = Vec::new();
        for &sid in song_ids {
            files.extend(self.collect_song_with_lyrics(sid));
        }
        if files.is_empty() {
            self.notice("Could not read selected files");
            return;
        }
        self.notice(format!("Sending to {}…", peer.name));
        self.shell.connect.send_files(peer, files);
    }

    /// Connects to a Walkman device cleanly:
    /// - If THIS device is playing -> hands off our current song at the exact timestamp.
    /// - If the OTHER device is already playing -> adapts our player live to control it without interrupting!
    /// - Otherwise -> hands off selected song (if any) or links for live sync.
    fn connect_or_handoff_to_peer(&mut self, peer: crate::connect::DiscoveredPeer) {
        if self.is_playing() && !self.lib.songs.is_empty() {
            let pos = self.position;
            self.cast_song_to_peer(
                peer,
                self.id,
                pos,
                crate::connect::TransferPurpose::CastPlay,
            );
        } else if peer.playing {
            // Peer is already playing -> adapt our Now Playing immediately without interrupting it!
            self.stop_player();
            self.shell.connect_active_output = Some((
                peer.device_id.clone(),
                peer.name.clone(),
                peer.ip.clone(),
                peer.tcp_port,
            ));
            self.shell.connect_selected_peer = Some(peer.device_id.clone());
            self.shell.connect.set_active_peer(Some(peer));
        } else if !self.idle_session() && !self.lib.songs.is_empty() {
            let pos = self.position;
            self.cast_song_to_peer(
                peer,
                self.id,
                pos,
                crate::connect::TransferPurpose::CastPlay,
            );
        } else {
            self.shell.connect_active_output = Some((
                peer.device_id.clone(),
                peer.name.clone(),
                peer.ip.clone(),
                peer.tcp_port,
            ));
            self.shell.connect_selected_peer = Some(peer.device_id.clone());
            self.shell.connect.set_active_peer(Some(peer));
        }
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
            self.notice("Track file unavailable");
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
            audio_file_name: audio_file_name.clone(),
            audio_file_size,
            lyric_file_name,
        };
        if purpose == crate::connect::TransferPurpose::CastPlay {
            // Pause local output immediately and seed optimistic state so Now Playing never stalls at 00:00!
            self.stop_player();
            self.sync_bg_deck();
            self.sync_os_media(true);
            self.shell.connect_selected_peer = Some(peer.device_id.clone());
            self.shell.connect_precast_sent = None;
            let seeded = crate::connect::RemotePlaybackState {
                has_session: true,
                playing: true,
                title: meta.title.clone(),
                artist: meta.artist.clone(),
                album: meta.album.clone(),
                format: meta.format.clone(),
                position_s: start_pos_s.max(0.0),
                duration_s: meta.duration_s,
                volume: self
                    .shell
                    .connect_peer_states
                    .get(&peer.device_id)
                    .map(|(s, _)| s.volume)
                    .unwrap_or(120),
                ceiling: 120,
                shuffled: self.q["shuffled"] == true,
                repeat: self.q["repeat"].as_u64().unwrap_or(0).min(2) as u8,
                cover_hash: String::new(),
                track_file_name: audio_file_name,
                track_file_size: audio_file_size,
                cast_from_device_id: Some(self.shell.connect.device_id().to_owned()),
                cast_from_name: Some(self.shell.connect.device_name()),
                cast_is_cached_only: false,
                song_count: self.lib.songs.len(),
            };
            self.shell
                .connect_peer_states
                .insert(peer.device_id.clone(), (seeded, std::time::Instant::now()));
        }
        self.shell
            .connect
            .cast_track(peer, audio_path, lyric_path, meta, purpose);
    }

    fn return_cast_to_this_device(&mut self) {
        let Some((peer_id, peer_name, ip, port)) = self.shell.connect_active_output.take() else {
            return;
        };
        let (resume_pos, was_playing, matched_id, remote_has_track) = self
            .shell
            .connect_peer_states
            .get(&peer_id)
            .map(|(st, at)| {
                let elapsed = if st.playing {
                    at.elapsed().as_secs_f64().clamp(0.0, 2.5)
                } else {
                    0.0
                };
                let p = (st.position_s + elapsed).clamp(0.0, st.duration_s.max(0.0));
                (p, st.playing, self.match_remote_local_song(st), st.has_session && !st.title.is_empty())
            })
            .unwrap_or((self.position, true, None, false));

        let peer = self
            .shell
            .connect
            .peers()
            .into_iter()
            .find(|p| p.device_id == peer_id)
            .unwrap_or_else(|| crate::connect::DiscoveredPeer {
                device_id: peer_id,
                name: peer_name,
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

        // If the remote device is playing a song that THIS device does NOT have locally,
        // pull it right over losslessly at its exact timestamp!
        if matched_id.is_none() && remote_has_track {
            self.shell
                .connect
                .send_session_cmd(crate::connect::RemoteCmd::PushCurrentToCaller);
            self.shell.connect.set_active_peer(None);
            self.shell.connect_precast_sent = None;
            return;
        }

        // Otherwise stop remote output and resume the local matching track immediately!
        self.shell
            .connect
            .send_session_cmd(crate::connect::RemoteCmd::StopCast);
        self.shell
            .connect
            .send_remote_cmd(peer, crate::connect::RemoteCmd::StopCast);
        self.shell.connect.set_active_peer(None);
        self.shell.connect_precast_sent = None;

        if let Some(sid) = matched_id {
            if sid != self.id && sid < self.lib.songs.len() {
                self.id = sid;
                self.prev = sid;
                self.lines = self.song().lyrics();
                let all: Vec<usize> = (0..self.lib.songs.len()).collect();
                self.q = self
                    .queue
                    .update(&json!({"op": "load", "id": sid, "items": all}));
            }
        }
        if !self.lib.songs.is_empty() {
            self.has_session = true;
            self.position = resume_pos.clamp(0.0, self.song().duration().max(0.0));
            if was_playing {
                self.start();
            } else {
                self.sync_bg_deck();
                self.sync_os_media(true);
            }
        }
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
            self.notice(format!("Save failed: {e}"));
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
        self.notice("Saved to library");
    }

    fn pump_connect(&mut self, ctx: &Context) {
        if std::env::var_os("WM_PREVIEW").is_some() {
            return;
        }
        if self.shell.connect_last_lib_rev != self.shell.list_rev {
            self.sync_connect_library_index();
        }
        // Keep local snapshot up to date (~0.25 s) so connected controllers see instant truth!
        if self.time - self.shell.connect_last_state_push >= 0.25 {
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

        // Keep smooth 60 FPS progress bar interpolation ticking while remote device is playing
        if let Some((_, _, st, _)) = self.active_remote_state() {
            if st.playing {
                ctx.request_repaint();
            }
        }

        // Auto next-track pre-casting (~10 s before cast track finishes) & seamless queue advance!
        if let Some((ref peer_id, _, _, _)) = self.shell.connect_active_output.clone() {
            if let Some((rstate, _)) = self.shell.connect_peer_states.get(peer_id).cloned() {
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
                        && self
                            .shell
                            .connect_precast_sent
                            .is_some_and(|(cur, _)| cur == self.id)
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
                    // Never duplicate a pending modal for the same peer
                    if !self
                        .shell
                        .connect_consent_queue
                        .iter()
                        .any(|r| r.peer_id == req.peer_id)
                    {
                        self.reset_modal_flags();
                        self.shell.connect_consent_queue.push_back(req);
                        self.shell.modal_closing = false;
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
                ConnectEvent::PeerStateUpdated {
                    peer_id,
                    state,
                    received_at,
                } => {
                    // Keep our local `id` synced if the active remote track matches a local song
                    if self
                        .shell
                        .connect_active_output
                        .as_ref()
                        .is_some_and(|(id, _, _, _)| id == &peer_id)
                    {
                        if let Some(matched) = self.match_remote_local_song(&state) {
                            if matched != self.id {
                                self.id = matched;
                                self.lines = self.song().lyrics();
                            }
                        }
                        self.position = state.position_s;
                    }
                    self.shell
                        .connect_peer_states
                        .insert(peer_id, (state, received_at));
                    ctx.request_repaint();
                }
                ConnectEvent::PeerCoverReceived {
                    peer_id,
                    cover_hash,
                    bytes,
                } => {
                    if let Ok(raw) = image::load_from_memory(&bytes) {
                        let im = crate::library::crop_square_cover(raw);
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
                ConnectEvent::PeerLibraryResults { .. } => {}
                ConnectEvent::SessionDeclined { peer_id, peer_name } => {
                    if self
                        .shell
                        .connect_active_output
                        .as_ref()
                        .is_some_and(|(id, _, _, _)| id == &peer_id)
                    {
                        self.shell.connect_active_output = None;
                    }
                    self.notice(format!("{peer_name} declined connection"));
                }
                ConnectEvent::RemoteCommandReceived {
                    from_id,
                    from_name,
                    cmd,
                } => {
                    match cmd {
                        RemoteCmd::Play => {
                            if !self.is_playing() {
                                self.toggle_local();
                            }
                        }
                        RemoteCmd::Pause => {
                            if self.is_playing() {
                                self.toggle_local();
                            }
                        }
                        RemoteCmd::Toggle => self.toggle_local(),
                        RemoteCmd::Next => self.step_local("next"),
                        RemoteCmd::Prev => self.step_local("prev"),
                        RemoteCmd::Seek { position_s } => self.jump_local(position_s),
                        RemoteCmd::SetVolume { volume } => {
                            self.set_volume_local(volume);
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
                                self.select_local(id, Library, &all);
                            }
                        }
                        RemoteCmd::QueueTrack { id } => {
                            if id < self.lib.songs.len() {
                                self.q = self.queue.update(&json!({"op": "append", "id": id}));
                                self.sync_bg_deck();
                                self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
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
                        }
                        RemoteCmd::SaveCastToLibrary => {
                            self.save_incoming_cast_to_library();
                        }
                        RemoteCmd::PushCurrentToCaller => {
                            if !self.lib.songs.is_empty() && !self.idle_session() {
                                if let Some(caller) = self
                                    .shell
                                    .connect
                                    .peers()
                                    .into_iter()
                                    .find(|p| p.device_id == from_id)
                                {
                                    let pos = self.position;
                                    self.cast_song_to_peer(
                                        caller,
                                        self.id,
                                        pos,
                                        TransferPurpose::CastPlay,
                                    );
                                }
                            }
                            let _ = from_name;
                        }
                        RemoteCmd::QueryLibrary { .. } => {}
                    }
                    // Immediately push refreshed local state so remote UI reflects changes in < 5 ms!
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
                        "Received {} from {from_name}",
                        if imported_songs == 1 {
                            "1 track".to_owned()
                        } else {
                            format!("{imported_songs} tracks")
                        }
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
                        // Stop casting out if we were previously controlling another device
                        if self.shell.connect_active_output.take().is_some() {
                            self.shell.connect.set_active_peer(None);
                        }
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
                        let st = self.build_local_connect_state();
                        let cover = self.song().cover.clone();
                        self.shell
                            .connect
                            .update_local_state(st, cover, self.connect_save_dir());
                    } else {
                        self.notice(format!("Could not play track from {from_name}"));
                    }
                }
                ConnectEvent::CastPreloaded { .. } => {}
                ConnectEvent::CastOutputActive {
                    peer_id,
                    peer_name,
                    peer_ip,
                    peer_port,
                } => {
                    self.shell.connect_active_output = Some((
                        peer_id.clone(),
                        peer_name.clone(),
                        peer_ip.clone(),
                        peer_port,
                    ));
                    self.shell.connect_selected_peer = Some(peer_id.clone());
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
                            ip: peer_ip,
                            tcp_port: peer_port,
                            playing: true,
                            title: String::new(),
                            artist: String::new(),
                            trusted: true,
                            last_seen: std::time::Instant::now(),
                            manual: true,
                        });
                    // Pin persistent TCP control session so playback & transport stay 100% live synced!
                    self.shell.connect.set_active_peer(Some(peer));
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
                        self.notice(message);
                    } else if outgoing && purpose == TransferPurpose::LibrarySave {
                        self.shell.connect_send_picker = None;
                        self.notice(format!(
                            "Sent {} to {peer_name}",
                            if count == 1 {
                                "1 file".to_owned()
                            } else {
                                format!("{count} files")
                            }
                        ));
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
            c.ambient_glow(
                center,
                22. * c.s,
                GOLD,
                0.16 * glow.max(if active { 0.45 } else { 0. }),
            );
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

    /// Whisper-clean slim gold strip on Now Playing when casting to or receiving from another Walkman.
    fn render_cast_banner(&mut self, c: &Canvas, y: f32) -> bool {
        if let Some((_, ref peer_name, _, _)) = self.shell.connect_active_output.clone() {
            let bf = c.feel(Id::new("cast-out-banner"), 20., y, 224., 26., GOLD);
            c.circle(32., y + 13., 3.2, GOLD);
            c.weight("SST Medium").glow_label(
                42.,
                y + 13.,
                198.,
                12.0,
                GOLD,
                GOLD,
                bf.glow.max(0.2),
                &format!("Playing on {peer_name}"),
                false,
            );
            let sf = c.feel(Id::new("cast-switch-back"), 248., y, 92., 26., GOLD);
            c.weight("SST Bold").glow_label(
                248.,
                y + 13.,
                92.,
                11.8,
                mix(rgba(215), GOLD, sf.glow),
                GOLD,
                sf.glow,
                "This device",
                true,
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
                c.circle(32., y + 13., 3.0, GOLD);
                c.weight("SST Medium").label(
                    42.,
                    y + 13.,
                    if ic.from_local_library { 294. } else { 224. },
                    11.8,
                    rgba(195),
                    &format!("From {}", ic.from_name),
                    false,
                );
                if !ic.from_local_library {
                    let svf = c.feel(Id::new("cast-save-lib"), 272., y, 68., 26., GOLD);
                    c.weight("SST Bold").glow_label(
                        272.,
                        y + 13.,
                        68.,
                        11.8,
                        GOLD,
                        GOLD,
                        svf.glow,
                        "Save",
                        true,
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

    /// Minimal, containerless Sony Walkman Connect page (`Page::Connect`):
    /// simply lists This Device + Available Walkman Devices (with optional Quick Share drawer on tap).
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

        // Slim borderless transfer progress strip (only while sending/receiving files)
        if progress.active {
            let frac = if progress.bytes_total > 0 {
                (progress.bytes_done as f32 / progress.bytes_total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let verb = if progress.outgoing { "Sending" } else { "Receiving" };
            b.weight("SST Medium").label(
                22.,
                y + 12.,
                232.,
                12.5,
                WHITE,
                &format!("{verb}  ·  {}", progress.current_file),
                false,
            );
            b.weight("SST Bold").label(
                258.,
                y + 12.,
                80.,
                11.5,
                GOLD,
                &format!("{:.0}%", frac * 100.0),
                true,
            );
            b.fill(22., y + 28., 316., 2.5, 1.25, rgba(36));
            b.fill(22., y + 28., (316. * frac).max(6.), 2.5, 1.25, GOLD);
            y += 42.;
            c.p.ctx().request_repaint();
        }

        // If user tapped "Send" on a specific device, show the focused containerless Quick Share picker
        if let Some(target_id) = self.shell.connect_send_target.clone() {
            if let Some(peer) = peers.iter().find(|p| p.device_id == target_id).cloned() {
                y = self.render_connect_quick_share_view(b, &peer, y);
                self.shell.connect_end = y + 20.;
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
                return;
            } else {
                self.shell.connect_send_target = None;
            }
        }

        // Pending "Send from Song ⋮" subtle prompt
        if let Some((_, ref label)) = self.shell.connect_send_picker.clone() {
            b.weight("SST Medium").label(
                22.,
                y + 14.,
                244.,
                12.8,
                GOLD,
                &format!("Send \"{label}\" — select a device"),
                false,
            );
            let cf = b.feel(Id::new("conn-send-cancel"), 276., y + 2., 64., 24., GOLD);
            b.weight("SST Medium").glow_label(
                276.,
                y + 14.,
                64.,
                12.,
                mix(DIM, WHITE, cf.glow),
                GOLD,
                cf.glow,
                "Cancel",
                true,
            );
            if cf.clicked {
                self.shell.connect_send_picker = None;
            }
            b.hairline_h(22., y + 32., 316., 26);
            y += 42.;
        }

        // Top section header + clean master toggle switch (containerless Walkman style)
        b.weight("SST Bold")
            .label(22., y + 14., 240., 11.2, GOLD, "AVAILABLE DEVICES", false);
        if self.sa_switch(b, Id::new("conn-master-sw"), 296., y + 14., enabled) {
            self.shell.connect_enabled = !enabled;
            self.shell.connect.set_enabled(self.shell.connect_enabled);
            if !self.shell.connect_enabled {
                self.shell.connect_active_output = None;
            }
            self.save();
        }
        y += 34.;

        if !enabled {
            b.label(
                22.,
                y + 20.,
                316.,
                13.,
                DIM,
                "Turn on Connect to see nearby Walkman devices.",
                false,
            );
            self.shell.connect_end = y + 80.;
            self.mini(c);
            return;
        }

        // Row 0: This Device (pure containerless Walkman row, zero subtext)
        let casting_out = self.shell.connect_active_output.is_some();
        let this_active = !casting_out;
        let my_name = self.shell.connect.device_name();
        let row_h = 52.;
        let this_f = b.feel(Id::new("conn-this-device"), 12., y, 336., row_h, GOLD);
        b.surface_glow(12., y + row_h * 0.5, 336., row_h - 2., this_f, this_active, GOLD);
        let this_col = if this_active {
            mix(GOLD, WHITE, this_f.glow * 0.25)
        } else {
            mix(WHITE, GOLD, this_f.glow * 0.8)
        };
        self.icon(
            b,
            "a_mdr_paired_device_icon",
            34.,
            y + row_h * 0.5,
            19.,
            19.,
            this_col,
        );
        b.weight("SST Medium").glow_label(
            56. + this_f.hover * 1.5,
            y + row_h * 0.5,
            246.,
            14.8,
            this_col,
            GOLD,
            this_f.glow.max(if this_active { 0.22 } else { 0. }),
            &my_name,
            false,
        );
        if this_active {
            b.ambient_glow(b.at(328., y + row_h * 0.5), 16. * b.s, GOLD, 0.25);
            b.circle(328., y + row_h * 0.5, 3.8, GOLD);
        }
        if this_f.clicked && casting_out {
            self.return_cast_to_this_device();
        }
        b.hairline_h(22., y + row_h, 316., 22);
        y += row_h + 2.;

        // Nearby Walkman Devices (pure containerless rows, zero subtext, zero clutter!)
        if peers.is_empty() {
            b.label(22., y + 26., 316., 13., DIM, "Searching…", false);
            y += 56.;
        } else {
            for (idx, peer) in peers.iter().enumerate() {
                let is_active = self
                    .shell
                    .connect_active_output
                    .as_ref()
                    .is_some_and(|(id, _, _, _)| id == &peer.device_id);
                let row_f = b.feel(Id::new(("conn-peer-row", idx)), 12., y, 272., row_h, GOLD);
                b.surface_glow(12., y + row_h * 0.5, 336., row_h - 2., row_f, is_active, GOLD);
                let col = if is_active {
                    mix(GOLD, WHITE, row_f.glow * 0.25)
                } else {
                    mix(WHITE, GOLD, row_f.glow * 0.82)
                };
                self.draw_connect_icon(
                    b,
                    34.,
                    y + row_h * 0.5,
                    col,
                    row_f.glow,
                    is_active,
                );
                b.weight("SST Medium").glow_label(
                    56. + row_f.hover * 1.5,
                    y + row_h * 0.5,
                    216.,
                    14.8,
                    col,
                    GOLD,
                    row_f.glow.max(if is_active { 0.24 } else { 0. }),
                    &peer.name,
                    false,
                );

                // Right side: luminous gold dot when active + subtle borderless "Send"
                if is_active {
                    b.ambient_glow(b.at(286., y + row_h * 0.5), 14. * b.s, GOLD, 0.25);
                    b.circle(286., y + row_h * 0.5, 3.6, GOLD);
                }
                let send_f = b.feel(
                    Id::new(("conn-peer-send", idx)),
                    294.,
                    y + 8.,
                    52.,
                    row_h - 16.,
                    GOLD,
                );
                b.weight("SST Medium").glow_label(
                    294.,
                    y + row_h * 0.5,
                    50.,
                    12.2,
                    mix(DIM, GOLD, send_f.glow),
                    GOLD,
                    send_f.glow,
                    "Send",
                    true,
                );

                if send_f.clicked {
                    if let Some((ids, _)) = self.shell.connect_send_picker.clone() {
                        self.send_tracks_to_peer(peer.clone(), &ids);
                    } else {
                        self.shell.connect_send_target = Some(peer.device_id.clone());
                        self.scroll = 0.;
                        self.shell.scroll_main.reset();
                    }
                } else if row_f.clicked {
                    if let Some((ids, _)) = self.shell.connect_send_picker.clone() {
                        self.send_tracks_to_peer(peer.clone(), &ids);
                    } else if !is_active {
                        self.connect_or_handoff_to_peer(peer.clone());
                    }
                }
                b.hairline_h(22., y + row_h, 316., 22);
                y += row_h + 2.;
            }
        }

        // Quiet Manual IP link tucked at the bottom (only reveals IP input when needed)
        y += 12.;
        let man_f = b.feel(Id::new("conn-manual-toggle"), 16., y, 160., 32., GOLD);
        b.weight("SST Medium").glow_label(
            22.,
            y + 16.,
            150.,
            12.4,
            mix(DIM, GOLD, man_f.glow),
            GOLD,
            man_f.glow,
            if self.shell.connect_manual_open {
                "Hide IP"
            } else {
                "Connect by IP"
            },
            false,
        );
        if man_f.clicked {
            self.shell.connect_manual_open = !self.shell.connect_manual_open;
        }
        y += 34.;

        if self.shell.connect_manual_open {
            let local_ip = crate::connect::local_ipv4();
            b.label(
                22.,
                y + 8.,
                316.,
                11.4,
                DIM,
                &format!("This device IP: {local_ip}"),
                false,
            );
            y += 22.;
            let er = b.rect(22., y + 2., 226., 32.);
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
                    .hint_text("192.168.x.x")
                    .font(FontId::proportional(13.5 * b.s))
                    .text_color(WHITE)
                    .frame(false)
                    .vertical_align(Align::Center)
                    .margin(0),
            );
            b.hairline_h(22., y + 35., 226., 42);
            let go_f = b.feel(Id::new("conn-manual-go"), 260., y + 2., 78., 32., GOLD);
            b.weight("SST Bold").glow_label(
                260.,
                y + 18.,
                78.,
                13.0,
                GOLD,
                GOLD,
                go_f.glow,
                "Connect",
                true,
            );
            if go_f.clicked {
                let target = self.shell.connect_manual_ip.clone();
                self.shell.connect.add_manual_peer(target);
            }
            y += 48.;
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

    fn render_connect_quick_share_view(
        &mut self,
        b: &Canvas,
        peer: &crate::connect::DiscoveredPeer,
        mut y: f32,
    ) -> f32 {
        b.weight("SST Bold")
            .label(22., y + 14., 250., 14.5, WHITE, &format!("Send to {}", peer.name), false);
        let done_f = b.feel(Id::new("conn-qs-done"), 280., y, 60., 28., GOLD);
        b.weight("SST Medium").glow_label(
            280.,
            y + 14.,
            58.,
            13.,
            GOLD,
            GOLD,
            done_f.glow,
            "Done",
            true,
        );
        if done_f.clicked {
            self.shell.connect_send_target = None;
            return y + 36.;
        }
        y += 34.;

        // Clean borderless Walkman underline tabs: Songs | Albums | Playlists
        let tab_w = 106.;
        for (mi, lbl) in ["Songs", "Albums", "Playlists"].into_iter().enumerate() {
            let tx = 20. + mi as f32 * tab_w;
            let on = self.shell.connect_quick_share_mode == mi;
            let mf = b.feel(Id::new(("conn-qs-mode", mi)), tx, y, tab_w, 30., GOLD);
            b.weight("SST Medium").glow_text(
                tx + tab_w * 0.5,
                y + 15.,
                12.8,
                if on { GOLD } else { mix(DIM, GOLD, mf.glow * 0.8) },
                GOLD,
                mf.glow.max(if on { 0.3 } else { 0. }),
                lbl,
            );
            if on {
                b.fill(tx + tab_w * 0.5 - 12., y + 28., 24., 1.8, 0.9, GOLD);
            }
            if mf.clicked {
                self.shell.connect_quick_share_mode = mi;
            }
        }
        b.hairline_h(22., y + 31., 316., 24);
        y += 38.;

        // Minimal borderless filter line
        let fr = b.rect(22., y + 2., 316., 28.);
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
                .hint_text("Search")
                .font(FontId::proportional(13. * b.s))
                .text_color(WHITE)
                .frame(false)
                .vertical_align(Align::Center)
                .margin(0),
        );
        b.hairline_h(22., y + 31., 316., 28);
        y += 38.;

        let q = self.shell.connect_quick_share_filter.trim().to_lowercase();
        let cache_dir = self.connect_cast_cache_dir();
        let mut send_batch: Option<Vec<usize>> = None;

        match self.shell.connect_quick_share_mode {
            0 => {
                let mut rows: Vec<(usize, String, String)> = self
                    .lib
                    .songs
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.path.starts_with(&cache_dir))
                    .filter(|(_, s)| {
                        q.is_empty()
                            || s.text("title").to_lowercase().contains(&q)
                            || s.text("artist").to_lowercase().contains(&q)
                    })
                    .map(|(id, s)| (id, s.text("title").to_owned(), s.text("artist").to_owned()))
                    .collect();
                rows.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
                for (i, (sid, title, artist)) in rows.into_iter().take(50).enumerate() {
                    let sf = b.feel(Id::new(("conn-qs-song", i)), 12., y, 336., 48., GOLD);
                    b.surface_glow(12., y + 24., 336., 46., sf, false, GOLD);
                    b.weight("SST Medium").glow_label(
                        22.,
                        y + 16.,
                        260.,
                        13.6,
                        mix(WHITE, GOLD, sf.glow * 0.8),
                        GOLD,
                        sf.glow,
                        &title,
                        false,
                    );
                    b.label(22., y + 34., 260., 11.4, DIM, &artist, false);
                    b.glow_text(326., y + 24., 16., mix(DIM, GOLD, sf.glow), GOLD, sf.glow, "›");
                    if sf.clicked {
                        send_batch = Some(vec![sid]);
                    }
                    b.hairline_h(22., y + 47., 316., 18);
                    y += 48.;
                }
            }
            1 => {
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
                for (i, (alb, ids)) in albums.into_iter().take(50).enumerate() {
                    let af = b.feel(Id::new(("conn-qs-alb", i)), 12., y, 336., 48., GOLD);
                    b.surface_glow(12., y + 24., 336., 46., af, false, GOLD);
                    b.weight("SST Medium").glow_label(
                        22.,
                        y + 16.,
                        260.,
                        13.6,
                        mix(WHITE, GOLD, af.glow * 0.8),
                        GOLD,
                        af.glow,
                        &alb,
                        false,
                    );
                    b.label(
                        22.,
                        y + 34.,
                        260.,
                        11.4,
                        DIM,
                        &format!("{} track{}", ids.len(), if ids.len() == 1 { "" } else { "s" }),
                        false,
                    );
                    b.glow_text(326., y + 24., 16., mix(DIM, GOLD, af.glow), GOLD, af.glow, "›");
                    if af.clicked {
                        send_batch = Some(ids);
                    }
                    b.hairline_h(22., y + 47., 316., 18);
                    y += 48.;
                }
            }
            _ => {
                let lists = self.shell.lists.clone();
                if lists.is_empty() {
                    b.label(22., y + 18., 316., 12.5, DIM, "No playlists yet.", false);
                    y += 44.;
                }
                for (i, (name, _)) in lists.iter().enumerate() {
                    if !q.is_empty() && !name.to_lowercase().contains(&q) {
                        continue;
                    }
                    let ids = self.resolve_playlist_ids(i);
                    let pf = b.feel(Id::new(("conn-qs-pl", i)), 12., y, 336., 48., GOLD);
                    b.surface_glow(12., y + 24., 336., 46., pf, false, GOLD);
                    b.weight("SST Medium").glow_label(
                        22.,
                        y + 16.,
                        260.,
                        13.6,
                        mix(WHITE, GOLD, pf.glow * 0.8),
                        GOLD,
                        pf.glow,
                        name,
                        false,
                    );
                    b.label(
                        22.,
                        y + 34.,
                        260.,
                        11.4,
                        DIM,
                        &format!("{} track{}", ids.len(), if ids.len() == 1 { "" } else { "s" }),
                        false,
                    );
                    b.glow_text(326., y + 24., 16., mix(DIM, GOLD, pf.glow), GOLD, pf.glow, "›");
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

    /// Ultra-simple, zero-subtext connection confirmation modal (matches Quit Walkman? elegance).
    fn render_connect_consent_modal(&mut self, c: &Canvas) {
        let Some(req) = self.shell.connect_consent_queue.front().cloned() else {
            return;
        };
        let cw = 296.;
        let ch = 126.;
        let cx = (360. - cw) * 0.5;
        let cy = ((c.h - ch) * 0.5).max(20.);
        let _card = Self::draw_modal_card(c, cx, cy, cw, ch);

        c.weight("SST Bold").label(
            cx + 18.,
            cy + 36.,
            cw - 36.,
            16.,
            WHITE,
            &format!("Connect {}?", req.peer_name),
            true,
        );

        let btn_y = cy + 68.;
        let half = (cw - 48.) * 0.5;
        let decline = self.pill(c, cx + 18., btn_y, half, 40., "Decline");

        let ax = cx + 30. + half;
        let allow_f = c.feel(Id::new("conn-consent-allow"), ax, btn_y, half, 40., GOLD);
        c.fill(
            ax,
            btn_y,
            half,
            40.,
            20.,
            mix(GOLD, WHITE, 0.16 * allow_f.hover + 0.14 * allow_f.impact),
        );
        c.weight("SST Bold").text(
            ax + half * 0.5,
            btn_y + 20.,
            13.8,
            Color32::from_rgb(24, 19, 10),
            "Allow",
        );

        let enter_ok = !self.shell.modal_closing && c.p.ctx().input(|i| i.key_pressed(Key::Enter));
        let decision = if allow_f.clicked || enter_ok {
            Some(crate::connect::ConsentDecision::AllowAndTrust)
        } else if decline {
            Some(crate::connect::ConsentDecision::Decline)
        } else {
            None
        };
        if let Some(d) = decision {
            self.shell.connect_consent_queue.pop_front();
            self.shell.connect.respond_consent(req.request_id, d);
            if self.shell.connect_consent_queue.is_empty() {
                self.shell.modal_closing = false;
                self.shell.modal_t = 0.0;
            }
        }
    }
}
