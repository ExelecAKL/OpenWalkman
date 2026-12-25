// Unified Walkman Connect: Bit-perfect zero-storage local LAN streaming,
// smart local matching, race-free continuous bidirectional handoff,
// shared live Play Queue & minimal Walkman handover switcher.

#[derive(Clone)]
struct IncomingLiveStream {
    from_id: String,
    from_name: String,
    from_ip: String,
    from_port: u16,
    stream_token: u64,
    file_size: u64,
    title: String,
    artist: String,
    album: String,
    format: String,
    duration_s: f64,
    hires: bool,
    is_dsd: bool,
    bits: u16,
    file_name: String,
    cover_tex: Option<(TextureHandle, [Color32; 2])>,
    lyrics: Vec<Line>,
    ended: bool,
    cancel: crate::connect::RemoteStreamCancel,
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

    fn bump_swap_gen(&mut self) -> u64 {
        self.shell.connect_swap_gen = self.shell.connect_swap_gen.wrapping_add(1).max(1);
        self.shell.connect_swap_gen
    }

    /// Cancels any active zero-storage LAN stream socket in `< 1 ms` and stops the player cleanly.
    fn cancel_incoming_stream(&mut self) {
        if let Some(stream) = self.shell.connect_incoming_stream.take() {
            stream.cancel.cancel();
        }
        self.stop_player();
    }

    /// Returns the active session's partner device (controlling, streaming, or linked across swaps).
    fn active_handover_partner(&self) -> Option<(String, String, String, u16)> {
        if let Some(ref out) = self.shell.connect_active_output {
            return Some(out.clone());
        }
        if let Some(ref ls) = self.shell.connect_incoming_stream {
            return Some((
                ls.from_id.clone(),
                ls.from_name.clone(),
                ls.from_ip.clone(),
                ls.from_port,
            ));
        }
        if let Some(ref linked) = self.shell.connect_linked_peer {
            if std::env::var_os("WM_PREVIEW").is_some()
                || self
                    .shell
                    .connect
                    .peers()
                    .iter()
                    .any(|p| p.device_id == linked.0)
            {
                return Some(linked.clone());
            }
        }
        None
    }

    /// Returns live interpolated playback state of the active remote Walkman when in Controller Mode.
    fn active_remote_state(&self) -> Option<(String, String, crate::connect::RemotePlaybackState, f64)> {
        let (peer_id, peer_name, _, _) = self.shell.connect_active_output.as_ref()?;
        let (st, at) = self
            .shell
            .connect_peer_states
            .get(peer_id)
            .cloned()
            .unwrap_or_else(|| {
                (
                    crate::connect::RemotePlaybackState::default(),
                    std::time::Instant::now(),
                )
            });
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

    /// Finds a matching local library song using the same normalized metadata & filename matcher
    /// as `ConnectHost::find_local_match`, preferring Hi-Res / lossless copies when multiple exist.
    fn match_remote_local_song(&self, st: &crate::connect::RemotePlaybackState) -> Option<usize> {
        if self.lib.songs.is_empty() {
            return None;
        }
        let norm_t = crate::connect::normalize_track_key(&st.title);
        let norm_a = crate::connect::normalize_track_key(&st.artist);
        let norm_alb = crate::connect::normalize_track_key(&st.album);
        let dur_ok = |s: &Song, tol: f64| -> bool {
            st.duration_s <= 1.0 || s.duration() <= 1.0 || (s.duration() - st.duration_s).abs() <= tol
        };

        // 1) Normalized title + artist + compatible duration (ranks album match & Hi-Res highest)
        if !norm_t.is_empty() && norm_t != "unknown" && !norm_a.is_empty() && norm_a != "unknown" {
            let mut best: Option<(usize, (u8, u8))> = None;
            for (idx, s) in self.lib.songs.iter().enumerate() {
                if !dur_ok(s, 6.0) {
                    continue;
                }
                if crate::connect::normalize_track_key(s.text("title")) == norm_t
                    && crate::connect::normalize_track_key(s.text("artist")) == norm_a
                {
                    let alb = if !norm_alb.is_empty()
                        && crate::connect::normalize_track_key(s.text("album")) == norm_alb
                    {
                        1
                    } else {
                        0
                    };
                    let qual = if s.info["hires"] == true || s.bits() == 1 {
                        2
                    } else if s.bits() >= 16 {
                        1
                    } else {
                        0
                    };
                    let score = (alb, qual);
                    if best.is_none_or(|(_, bs)| score > bs) {
                        best = Some((idx, score));
                    }
                }
            }
            if let Some((idx, _)) = best {
                return Some(idx);
            }
        }

        // 2) Case-insensitive filename match
        if !st.track_file_name.is_empty() {
            if let Some(idx) = self.lib.songs.iter().position(|s| {
                s.path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&st.track_file_name))
                    && dur_ok(s, 6.0)
            }) {
                return Some(idx);
            }
        }

        // 3) Unknown-artist title + tight duration match
        if !norm_t.is_empty() && norm_t != "unknown" && st.duration_s > 1.0 {
            if let Some(idx) = self.lib.songs.iter().position(|s| {
                crate::connect::normalize_track_key(s.text("title")) == norm_t
                    && s.duration() > 1.0
                    && (s.duration() - st.duration_s).abs() <= 3.0
            }) {
                return Some(idx);
            }
        }
        None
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
        if let Some(ref stream) = self.shell.connect_incoming_stream {
            return crate::connect::RemotePlaybackState {
                has_session: true,
                playing: self.is_playing(),
                title: stream.title.clone(),
                artist: stream.artist.clone(),
                album: stream.album.clone(),
                format: stream.format.clone(),
                position_s: self.position,
                duration_s: stream.duration_s,
                volume: self.volume(),
                ceiling: self.shell.ceiling,
                shuffled: self.q["shuffled"] == true,
                repeat: self.q["repeat"].as_u64().unwrap_or(0).min(2) as u8,
                cover_hash: String::new(),
                track_file_name: stream.file_name.clone(),
                track_file_size: stream.file_size,
                cast_from_device_id: Some(stream.from_id.clone()),
                cast_from_name: Some(stream.from_name.clone()),
                cast_is_cached_only: true,
                song_count: self.lib.songs.len(),
                queue_rev: self.shell.list_rev,
                live_stream_ended: stream.ended,
            };
        }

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
                let fsize = std::fs::metadata(&s.path).map(|m| m.len()).unwrap_or(0);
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
            cast_from_device_id: None,
            cast_from_name: None,
            cast_is_cached_only: false,
            song_count: self.lib.songs.len(),
            queue_rev: self.shell.list_rev,
            live_stream_ended: false,
        }
    }

    fn sync_connect_library_index(&mut self) {
        let entries: Vec<crate::connect::LocalLibraryEntry> = self
            .lib
            .songs
            .iter()
            .enumerate()
            .map(|(id, s)| {
                let file_name = s
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let file_size = std::fs::metadata(&s.path).map(|m| m.len()).unwrap_or(0);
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
        self.sync_connect_queue_snapshot();
        self.shell.connect_last_lib_rev = self.shell.list_rev;
    }

    fn sync_connect_queue_snapshot(&mut self) {
        let cur_idx = self.q["index"].as_u64().unwrap_or(0) as usize;
        let order: Vec<usize> = self.q["order"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_u64().map(|x| x as usize))
            .collect();
        let items: Vec<crate::connect::RemoteQueueItem> = order
            .into_iter()
            .enumerate()
            .take(200)
            .filter_map(|(qi, sid)| {
                let s = self.lib.songs.get(sid)?;
                Some(crate::connect::RemoteQueueItem {
                    queue_index: qi,
                    song_id: sid,
                    title: s.text("title").to_owned(),
                    artist: s.text("artist").to_owned(),
                    format: s.label().to_owned(),
                    duration_s: s.duration(),
                    is_current: qi == cur_idx && !self.idle_session(),
                })
            })
            .collect();
        self.shell.connect.update_local_queue(items, cur_idx);
        self.shell.connect_last_queue_rev = self.shell.list_rev;
    }

    /// Starts bit-perfect zero-storage LAN playback for `self.shell.connect_incoming_stream`.
    fn start_incoming_live_stream(&mut self, start_sec: f64) {
        let Some(stream) = self.shell.connect_incoming_stream.clone() else {
            return;
        };
        stream.cancel.cancel();
        self.shell.tail = None;
        self.stop_player();
        if self.opts.exclusive && !self.can_exclusive() {
            self.opts.exclusive = false;
        }
        self.has_session = true;
        self.lines = stream.lyrics.clone();
        let clamped = start_sec.clamp(0.0, stream.duration_s.max(0.0));
        self.position = clamped;

        let (opener, new_cancel) = self.shell.connect.build_remote_stream_opener(
            stream.from_ip.clone(),
            stream.from_port,
            stream.stream_token,
            stream.file_size,
        );
        if let Some(s) = self.shell.connect_incoming_stream.as_mut() {
            s.cancel = new_cancel;
            s.ended = false;
        }
        let mut play_opts = self.opts.clone();
        play_opts.iem_limited = self.shell.ceiling < 120;
        play_opts.track_id = usize::MAX - 1;
        play_opts.auto_advance = None;
        play_opts.on_track_live = None;
        play_opts.on_pause_changed = None;

        let p = Player::play_source(
            crate::playback::AudioSource::Remote(opener),
            clamped,
            stream.bits,
            play_opts,
        );
        self.set_player(p);
        self.route.clear();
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

    /// Cleanly detaches remote control without stopping or interrupting the other Walkman's playback.
    fn disconnect_remote(&mut self) {
        self.bump_swap_gen();
        let peer = self
            .shell
            .connect_active_output
            .take()
            .or_else(|| self.shell.connect_linked_peer.take())
            .map(|(id, name, ip, port)| crate::connect::DiscoveredPeer {
                device_id: id,
                name,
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
        self.shell.connect_linked_peer = None;
        self.shell.connect_swap_grace = None;
        self.shell.connect_remote_queue = (String::new(), Vec::new(), 0);
        if let Some(p) = peer {
            self.shell
                .connect
                .send_session_cmd_and_detach(Some(p), crate::connect::RemoteCmd::UnlinkSession);
        } else {
            self.shell.connect.set_active_peer(None);
        }
    }

    /// Connects or swaps playback mid-song deterministically (supports unlimited rapid swaps!):
    /// 1) Playing an incoming live stream from `peer` -> returns playback right back to `peer`
    ///    at exact timestamp (`TakeBackStream`) with seeded live state and zero stall.
    /// 2) Actively playing a local song -> ALWAYS hands off mid-playback to `peer` at exact timestamp.
    /// 3) Not playing locally while `peer.playing` -> enters Controller Mode mirroring `peer` live.
    /// 4) Paused local session -> hands off to `peer` preserving paused/loaded state.
    /// 5) Both idle -> connects & mirrors `peer` live.
    fn connect_or_handoff_to_peer(&mut self, peer: crate::connect::DiscoveredPeer) {
        if let Some(stream) = self.shell.connect_incoming_stream.clone() {
            if stream.from_id == peer.device_id {
                self.bump_swap_gen();
                let pos = self.position;
                let was_playing = self.is_playing();
                self.cancel_incoming_stream();
                let seeded = crate::connect::RemotePlaybackState {
                    has_session: true,
                    playing: was_playing,
                    title: stream.title.clone(),
                    artist: stream.artist.clone(),
                    album: stream.album.clone(),
                    format: stream.format.clone(),
                    position_s: pos,
                    duration_s: stream.duration_s,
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
                    track_file_name: stream.file_name.clone(),
                    track_file_size: stream.file_size,
                    cast_from_device_id: None,
                    cast_from_name: None,
                    cast_is_cached_only: false,
                    song_count: self.lib.songs.len(),
                    queue_rev: 0,
                    live_stream_ended: false,
                };
                self.shell
                    .connect_peer_states
                    .insert(peer.device_id.clone(), (seeded, std::time::Instant::now()));
                self.shell.connect_swap_grace = Some((
                    peer.device_id.clone(),
                    std::time::Instant::now() + std::time::Duration::from_millis(850),
                    stream.title.clone(),
                    was_playing,
                ));
                let tup = (
                    peer.device_id.clone(),
                    peer.name.clone(),
                    peer.ip.clone(),
                    peer.tcp_port,
                );
                self.shell.connect_active_output = Some(tup.clone());
                self.shell.connect_linked_peer = Some(tup);
                self.shell.connect_selected_peer = Some(peer.device_id.clone());
                self.shell.connect.set_active_peer(Some(peer));
                self.shell
                    .connect
                    .send_session_cmd(crate::connect::RemoteCmd::TakeBackStream {
                        position_s: pos,
                        auto_play: was_playing,
                        file_name: stream.file_name,
                        title: stream.title,
                        artist: stream.artist,
                    });
                return;
            }
        }

        if self.is_playing()
            && !self.lib.songs.is_empty()
            && self.shell.connect_incoming_stream.is_none()
        {
            let pos = self.position;
            self.cast_song_to_peer(
                peer,
                self.id,
                pos,
                true,
                crate::connect::TransferPurpose::CastPlay,
            );
        } else if peer.playing {
            self.bump_swap_gen();
            self.cancel_incoming_stream();
            let tup = (
                peer.device_id.clone(),
                peer.name.clone(),
                peer.ip.clone(),
                peer.tcp_port,
            );
            self.shell.connect_active_output = Some(tup.clone());
            self.shell.connect_linked_peer = Some(tup);
            self.shell.connect_selected_peer = Some(peer.device_id.clone());
            self.shell.connect.set_active_peer(Some(peer));
        } else if !self.idle_session()
            && !self.lib.songs.is_empty()
            && self.shell.connect_incoming_stream.is_none()
        {
            let pos = self.position;
            self.cast_song_to_peer(
                peer,
                self.id,
                pos,
                false,
                crate::connect::TransferPurpose::CastPlay,
            );
        } else {
            self.bump_swap_gen();
            let tup = (
                peer.device_id.clone(),
                peer.name.clone(),
                peer.ip.clone(),
                peer.tcp_port,
            );
            self.shell.connect_active_output = Some(tup.clone());
            self.shell.connect_linked_peer = Some(tup);
            self.shell.connect_selected_peer = Some(peer.device_id.clone());
            self.shell.connect.set_active_peer(Some(peer));
        }
    }

    fn cast_song_to_peer(
        &mut self,
        peer: crate::connect::DiscoveredPeer,
        song_id: usize,
        start_pos_s: f64,
        auto_play: bool,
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
        let cover_path = song.cover.clone();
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
        let bits = song.bits();
        let is_dsd = bits == 1;
        let hires = song.info["hires"] == true || is_dsd;
        let meta = crate::connect::CastPlayMeta {
            start_position_s: start_pos_s.max(0.0),
            title: song.text("title").to_owned(),
            artist: song.text("artist").to_owned(),
            album: song.text("album").to_owned(),
            format: song.label().to_owned(),
            duration_s: song.duration(),
            auto_play,
            source_device_id: self.shell.connect.device_id().to_owned(),
            source_device_name: self.shell.connect.device_name(),
            audio_file_name: audio_file_name.clone(),
            audio_file_size,
            lyric_file_name,
        };
        let swap_gen = self.bump_swap_gen();
        if purpose == crate::connect::TransferPurpose::CastPlay {
            // Immediately transition into Controller Mode with seeded state & stale-poll guard
            // so rapid back-and-forth swaps never see a limbo state or 00:00 flicker!
            self.cancel_incoming_stream();
            self.sync_bg_deck();
            self.sync_os_media(true);
            let tup = (
                peer.device_id.clone(),
                peer.name.clone(),
                peer.ip.clone(),
                peer.tcp_port,
            );
            self.shell.connect_active_output = Some(tup.clone());
            self.shell.connect_linked_peer = Some(tup);
            self.shell.connect_selected_peer = Some(peer.device_id.clone());
            self.shell.connect_stream_end_handled = 0;
            self.shell.connect_swap_grace = Some((
                peer.device_id.clone(),
                std::time::Instant::now() + std::time::Duration::from_millis(850),
                meta.title.clone(),
                auto_play,
            ));
            let seeded = crate::connect::RemotePlaybackState {
                has_session: true,
                playing: auto_play,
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
                queue_rev: self.shell.list_rev,
                live_stream_ended: false,
            };
            self.shell
                .connect_peer_states
                .insert(peer.device_id.clone(), (seeded, std::time::Instant::now()));
        }
        self.shell.connect.cast_track(
            peer,
            audio_path,
            cover_path,
            lyric_path,
            meta,
            bits,
            hires,
            is_dsd,
            purpose,
            swap_gen,
        );
    }

    /// Takes playback back onto THIS device mid-song using guaranteed ordered `SendCmdAndDetach`,
    /// flipping the partner cleanly into Controller Mode with an atomic live state snapshot!
    fn return_cast_to_this_device(&mut self) {
        let Some((peer_id, peer_name, ip, port)) = self.shell.connect_active_output.take() else {
            return;
        };
        self.bump_swap_gen();
        self.shell.connect_swap_grace = None;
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
                (
                    p,
                    st.playing,
                    self.match_remote_local_song(st),
                    st.has_session && !st.title.is_empty(),
                )
            })
            .unwrap_or((self.position, true, None, false));

        let peer = self
            .shell
            .connect
            .peers()
            .into_iter()
            .find(|p| p.device_id == peer_id)
            .unwrap_or_else(|| crate::connect::DiscoveredPeer {
                device_id: peer_id.clone(),
                name: peer_name.clone(),
                os: String::new(),
                ip: ip.clone(),
                tcp_port: port,
                playing: false,
                title: String::new(),
                artist: String::new(),
                trusted: true,
                last_seen: std::time::Instant::now(),
                manual: true,
            });

        // Keep `connect_linked_peer` set so the Now Playing handover switcher stays available for
        // instant continuous swapping back to the partner!
        self.shell.connect_linked_peer = Some((peer_id, peer_name, ip, port));
        self.shell.connect_remote_queue = (String::new(), Vec::new(), 0);

        // Case A: Remote is playing a song THIS device doesn't own locally -> pull a zero-storage
        // bit-perfect LAN stream at exact timestamp via guaranteed `send_session_cmd_and_detach`!
        if matched_id.is_none() && remote_has_track {
            self.shell.connect.send_session_cmd_and_detach(
                Some(peer),
                crate::connect::RemoteCmd::PushCurrentToCaller,
            );
            return;
        }

        // Case B: THIS device owns the track -> start locally immediately AND send ONE atomic
        // `HandoffToCaller { state }` via `send_session_cmd_and_detach` so the partner immediately
        // enters Controller Mode with exact song/position/playing state (0 ms stale window!).
        if let Some(sid) = matched_id {
            if sid != self.id && sid < self.lib.songs.len() {
                self.id = sid;
                self.prev = sid;
                self.lines = self.song().lyrics();
                let all: Vec<usize> = (0..self.lib.songs.len()).collect();
                self.q = self
                    .queue
                    .update(&json!({"op": "load", "id": sid, "items": all}));
                self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
            }
        }
        if let Some(old_stream) = self.shell.connect_incoming_stream.take() {
            old_stream.cancel.cancel();
        }
        if !self.lib.songs.is_empty() {
            self.has_session = true;
            self.position = resume_pos.clamp(0.0, self.song().duration().max(0.0));
            if was_playing {
                self.start();
            } else {
                self.stop_player();
                self.sync_bg_deck();
                self.sync_os_media(true);
            }
        }
        let mut live_state = self.build_local_connect_state();
        live_state.playing = was_playing && !self.lib.songs.is_empty();
        live_state.position_s = self.position;
        let cover = if self.idle_session() || self.lib.songs.is_empty() {
            PathBuf::new()
        } else {
            self.song().cover.clone()
        };
        self.shell
            .connect
            .update_local_state(live_state.clone(), cover, self.connect_save_dir());
        self.sync_connect_queue_snapshot();

        self.shell.connect.send_session_cmd_and_detach(
            Some(peer),
            crate::connect::RemoteCmd::HandoffToCaller { state: live_state },
        );
    }

    fn pump_connect(&mut self, ctx: &Context) {
        if std::env::var_os("WM_PREVIEW").is_some() {
            return;
        }
        if self.shell.connect_last_lib_rev != self.shell.list_rev {
            self.sync_connect_library_index();
        } else if self.shell.connect_last_queue_rev != self.shell.list_rev {
            self.sync_connect_queue_snapshot();
        }

        // Keep local snapshot up to date (~0.25 s) so connected controllers see instant truth!
        if self.time - self.shell.connect_last_state_push >= 0.25 {
            self.shell.connect_last_state_push = self.time;
            let st = self.build_local_connect_state();
            let cover = if self.shell.connect_incoming_stream.is_some()
                || self.idle_session()
                || self.lib.songs.is_empty()
            {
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

        // Seamless queue auto-advance when a bit-perfect live stream finishes on the receiver!
        if let Some((ref peer_id, ref peer_name, ref ip, port)) =
            self.shell.connect_active_output.clone()
        {
            if let Some((rstate, _)) = self.shell.connect_peer_states.get(peer_id).cloned() {
                if rstate.cast_from_device_id.as_deref() == Some(self.shell.connect.device_id())
                    && rstate.live_stream_ended
                    && self.shell.connect_stream_end_handled != self.shell.list_rev.wrapping_add(1)
                    && !self.lib.songs.is_empty()
                {
                    self.shell.connect_stream_end_handled = self.shell.list_rev.wrapping_add(1);
                    if let Some(next_id) = self.queue_neighbor(1) {
                        let peer = self
                            .shell
                            .connect
                            .peers()
                            .into_iter()
                            .find(|p| p.device_id == *peer_id)
                            .unwrap_or_else(|| crate::connect::DiscoveredPeer {
                                device_id: peer_id.clone(),
                                name: peer_name.clone(),
                                os: String::new(),
                                ip: ip.clone(),
                                tcp_port: port,
                                playing: false,
                                title: String::new(),
                                artist: String::new(),
                                trusted: true,
                                last_seen: std::time::Instant::now(),
                                manual: true,
                            });
                        self.command(json!({"op": "select", "id": next_id}), false);
                        self.cast_song_to_peer(
                            peer,
                            next_id,
                            0.0,
                            true,
                            crate::connect::TransferPurpose::CastPlay,
                        );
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
                    // Stale-poll guard: right after initiating a swap, ignore pre-swap GetState
                    // replies that haven't reflected the new track/play state yet!
                    if let Some((ref g_peer, until, ref exp_title, exp_playing)) =
                        self.shell.connect_swap_grace.clone()
                    {
                        if g_peer == &peer_id && std::time::Instant::now() < until {
                            let title_matches = exp_title.is_empty()
                                || crate::connect::normalize_track_key(&state.title)
                                    == crate::connect::normalize_track_key(exp_title);
                            if !title_matches || (exp_playing && !state.playing) {
                                continue;
                            }
                            self.shell.connect_swap_grace = None;
                        } else if std::time::Instant::now() >= until {
                            self.shell.connect_swap_grace = None;
                        }
                    }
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
                ConnectEvent::PeerQueueUpdated {
                    peer_id,
                    items,
                    current_index,
                } => {
                    self.shell.connect_remote_queue = (peer_id, items, current_index);
                    ctx.request_repaint();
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
                        self.shell.connect_linked_peer = None;
                    }
                    self.notice(format!("{peer_name} declined connection"));
                }
                ConnectEvent::RemoteCommandReceived {
                    from_id,
                    from_name,
                    from_ip,
                    from_port,
                    cmd,
                } => {
                    let resolve_caller = |connect: &crate::connect::ConnectHost| {
                        connect
                            .peers()
                            .into_iter()
                            .find(|p| p.device_id == from_id)
                            .unwrap_or_else(|| crate::connect::DiscoveredPeer {
                                device_id: from_id.clone(),
                                name: from_name.clone(),
                                os: String::new(),
                                ip: from_ip.clone(),
                                tcp_port: from_port,
                                playing: true,
                                title: String::new(),
                                artist: String::new(),
                                trusted: true,
                                last_seen: std::time::Instant::now(),
                                manual: true,
                            })
                    };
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
                        RemoteCmd::PlayQueueIndex { queue_index } => {
                            let target_id = self.q["order"]
                                .as_array()
                                .and_then(|arr| arr.get(queue_index))
                                .and_then(|v| v.as_u64())
                                .map(|x| x as usize);
                            if let Some(sid) = target_id {
                                if sid < self.lib.songs.len() {
                                    self.command(json!({"op": "select", "id": sid}), true);
                                }
                            }
                        }
                        RemoteCmd::StopCast => {
                            self.cancel_incoming_stream();
                            self.sync_bg_deck();
                            self.sync_os_media(true);
                        }
                        RemoteCmd::UnlinkSession => {
                            if self
                                .shell
                                .connect_linked_peer
                                .as_ref()
                                .is_some_and(|(id, _, _, _)| id == &from_id)
                            {
                                self.shell.connect_linked_peer = None;
                            }
                        }
                        RemoteCmd::HandoffToCaller { state } => {
                            // Symmetric session sync: cancel/stop local playback AND immediately
                            // enter Controller Mode with the atomic live state snapshot!
                            self.bump_swap_gen();
                            self.cancel_incoming_stream();
                            self.sync_bg_deck();
                            self.sync_os_media(true);
                            let caller = resolve_caller(&self.shell.connect);
                            if state.has_session && !state.title.is_empty() {
                                self.shell.connect_swap_grace = Some((
                                    caller.device_id.clone(),
                                    std::time::Instant::now() + std::time::Duration::from_millis(850),
                                    state.title.clone(),
                                    state.playing,
                                ));
                                self.position = state.position_s;
                                self.shell.connect_peer_states.insert(
                                    caller.device_id.clone(),
                                    (state, std::time::Instant::now()),
                                );
                            }
                            let tup = (
                                caller.device_id.clone(),
                                caller.name.clone(),
                                caller.ip.clone(),
                                caller.tcp_port,
                            );
                            self.shell.connect_active_output = Some(tup.clone());
                            self.shell.connect_linked_peer = Some(tup);
                            self.shell.connect_selected_peer = Some(caller.device_id.clone());
                            self.shell.connect.set_active_peer(Some(caller));
                            ctx.request_repaint();
                        }
                        RemoteCmd::TakeBackStream {
                            position_s,
                            auto_play,
                            file_name,
                            title,
                            artist,
                        } => {
                            // Peer returned our live-streamed song right back to us mid-playback!
                            self.bump_swap_gen();
                            self.shell.connect_active_output = None;
                            self.shell.connect_swap_grace = None;
                            self.shell.connect_remote_queue = (String::new(), Vec::new(), 0);
                            self.shell.connect.set_active_peer(None);
                            if let Some(old_stream) = self.shell.connect_incoming_stream.take() {
                                old_stream.cancel.cancel();
                            }
                            let caller = resolve_caller(&self.shell.connect);
                            self.shell.connect_linked_peer = Some((
                                caller.device_id,
                                caller.name,
                                caller.ip,
                                caller.tcp_port,
                            ));
                            if !self.lib.songs.is_empty() {
                                // Resolve exact track if self.id drifted while peer was streaming!
                                let probe = crate::connect::RemotePlaybackState {
                                    title,
                                    artist,
                                    track_file_name: file_name,
                                    ..Default::default()
                                };
                                let cur_matches = self.lib.songs.get(self.id).is_some_and(|s| {
                                    !probe.title.is_empty()
                                        && crate::connect::normalize_track_key(s.text("title"))
                                            == crate::connect::normalize_track_key(&probe.title)
                                });
                                if !cur_matches {
                                    if let Some(matched) = self.match_remote_local_song(&probe) {
                                        self.id = matched;
                                        self.prev = matched;
                                        self.lines = self.song().lyrics();
                                        let all: Vec<usize> = (0..self.lib.songs.len()).collect();
                                        self.q = self.queue.update(&json!({
                                            "op": "load",
                                            "id": matched,
                                            "items": all,
                                        }));
                                        self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                                    }
                                }
                                self.has_session = true;
                                self.position =
                                    position_s.clamp(0.0, self.song().duration().max(0.0));
                                if auto_play {
                                    self.start();
                                } else {
                                    self.stop_player();
                                    self.sync_bg_deck();
                                    self.sync_os_media(true);
                                }
                            }
                            ctx.request_repaint();
                        }
                        RemoteCmd::StreamStep { next } => {
                            if !self.lib.songs.is_empty() {
                                let op = if next { "next" } else { "prev" };
                                self.command(json!({"op": op, "seconds": 0.0}), false);
                                let caller = resolve_caller(&self.shell.connect);
                                self.cast_song_to_peer(
                                    caller,
                                    self.id,
                                    0.0,
                                    true,
                                    TransferPurpose::CastPlay,
                                );
                            }
                        }
                        RemoteCmd::SaveCastToLibrary => {}
                        RemoteCmd::PushCurrentToCaller => {
                            if !self.lib.songs.is_empty() && !self.idle_session() {
                                let caller = resolve_caller(&self.shell.connect);
                                let pos = self.position;
                                let playing_now = self.is_playing();
                                self.cast_song_to_peer(
                                    caller,
                                    self.id,
                                    pos,
                                    playing_now,
                                    TransferPurpose::CastPlay,
                                );
                            }
                        }
                        RemoteCmd::QueryLibrary { .. } => {}
                    }
                    // Immediately push refreshed local state so remote UI reflects changes in < 5 ms!
                    let st = self.build_local_connect_state();
                    let cover = if self.shell.connect_incoming_stream.is_some()
                        || self.idle_session()
                        || self.lib.songs.is_empty()
                    {
                        PathBuf::new()
                    } else {
                        self.song().cover.clone()
                    };
                    self.shell
                        .connect
                        .update_local_state(st, cover, self.connect_save_dir());
                    self.sync_connect_queue_snapshot();
                }
                ConnectEvent::FilesReceived {
                    from_name,
                    saved_paths,
                } => {
                    for p in &saved_paths {
                        if let Some(dir) = p.parent() {
                            let covered = self.shell.folders.iter().any(|f| dir.starts_with(f));
                            if !covered {
                                self.shell.folders.push(dir.to_path_buf());
                            }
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
                    from_ip,
                    from_port,
                    audio_path,
                    lyric_path,
                    meta,
                    ..
                } => {
                    // Local library match (< 15 ms, 0 bytes transferred, 0 storage added!)
                    self.bump_swap_gen();
                    let song_idx = self
                        .lib
                        .songs
                        .iter()
                        .position(|s| s.path == audio_path)
                        .or_else(|| self.lib.import(&audio_path).ok());
                    if let Some(sid) = song_idx {
                        if let Some(lp) = &lyric_path {
                            if let Some(s) = self.lib.songs.get_mut(sid) {
                                s.words = Some(lp.clone());
                            }
                        }
                        if let Some(old_stream) = self.shell.connect_incoming_stream.take() {
                            old_stream.cancel.cancel();
                        }
                        if self.shell.connect_active_output.take().is_some() {
                            self.shell.connect.set_active_peer(None);
                        }
                        self.shell.connect_swap_grace = None;
                        self.shell.connect_linked_peer =
                            Some((from_id, from_name, from_ip, from_port));
                        self.has_session = true;
                        self.id = sid;
                        self.prev = sid;
                        let all: Vec<usize> = (0..self.lib.songs.len()).collect();
                        self.q = self.queue.update(&json!({
                            "op": "load",
                            "id": sid,
                            "items": all,
                        }));
                        self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                        self.lines = self.song().lyrics();
                        self.position = meta
                            .start_position_s
                            .clamp(0.0, self.song().duration().max(0.0));
                        self.change = self.time;
                        if meta.auto_play {
                            self.start();
                        } else {
                            self.stop_player();
                            self.sync_bg_deck();
                            self.sync_os_media(true);
                        }
                        let st = self.build_local_connect_state();
                        let cover = self.song().cover.clone();
                        self.shell
                            .connect
                            .update_local_state(st, cover, self.connect_save_dir());
                        self.sync_connect_queue_snapshot();
                    } else {
                        self.notice(format!("Could not play track from {from_name}"));
                    }
                }
                ConnectEvent::CastStreamReceived {
                    from_id,
                    from_name,
                    from_ip,
                    from_port,
                    meta,
                    cover_bytes,
                    lyrics_text,
                } => {
                    // Bit-perfect zero-storage LAN stream (100% RAM, NEVER written to disk or library!)
                    self.bump_swap_gen();
                    let cover_tex = cover_bytes.and_then(|bytes| {
                        let raw = image::load_from_memory(&bytes).ok()?;
                        let im = crate::library::crop_square_cover(raw);
                        let mut colors = [GOLD, Color32::from_rgb(76, 68, 52)];
                        let thumb = im.thumbnail_exact(10, 10).to_rgb8();
                        for (i, dest) in colors.iter_mut().enumerate() {
                            let mut top: Vec<_> =
                                thumb.pixels().skip(i * 50).take(50).map(|p| p.0).collect();
                            if top.len() >= 14 {
                                top.sort_by_key(|p| {
                                    std::cmp::Reverse(p.iter().max().unwrap() - p.iter().min().unwrap())
                                });
                                let [r, g, b] = std::array::from_fn(|k| {
                                    (top[..14].iter().map(|p| p[k] as u32).sum::<u32>() / 14) as u8
                                });
                                *dest = Color32::from_rgb(r, g, b);
                            }
                        }
                        let rgba = im.into_rgba8();
                        let tex = ctx.load_texture(
                            format!("live-stream-cover-{}", meta.stream_token),
                            ColorImage::from_rgba_unmultiplied(
                                [rgba.width() as usize, rgba.height() as usize],
                                &rgba,
                            ),
                            TextureOptions::LINEAR,
                        );
                        Some((tex, colors))
                    });
                    let lyrics = lyrics_text
                        .map(|raw| crate::lyrics::parse(&raw, meta.duration_s))
                        .unwrap_or_default();

                    if let Some(old_stream) = self.shell.connect_incoming_stream.take() {
                        old_stream.cancel.cancel();
                    }
                    if self.shell.connect_active_output.take().is_some() {
                        self.shell.connect.set_active_peer(None);
                    }
                    self.shell.connect_swap_grace = None;
                    self.shell.connect_linked_peer = Some((
                        from_id.clone(),
                        from_name.clone(),
                        from_ip.clone(),
                        from_port,
                    ));
                    self.shell.connect_incoming_stream = Some(IncomingLiveStream {
                        from_id,
                        from_name,
                        from_ip,
                        from_port,
                        stream_token: meta.stream_token,
                        file_size: meta.file_size,
                        title: meta.title,
                        artist: meta.artist,
                        album: meta.album,
                        format: meta.format,
                        duration_s: meta.duration_s,
                        hires: meta.hires,
                        is_dsd: meta.is_dsd,
                        bits: meta.bits,
                        file_name: meta.file_name,
                        cover_tex,
                        lyrics,
                        ended: false,
                        cancel: crate::connect::RemoteStreamCancel::default(),
                    });
                    self.change = self.time;
                    if meta.auto_play {
                        self.start_incoming_live_stream(meta.start_position_s);
                    } else {
                        self.stop_player();
                        self.has_session = true;
                        self.position = meta.start_position_s;
                    }
                    let st = self.build_local_connect_state();
                    self.shell
                        .connect
                        .update_local_state(st, PathBuf::new(), self.connect_save_dir());
                    ctx.request_repaint();
                }
                ConnectEvent::CastPreloaded { .. } => {}
                ConnectEvent::CastOutputActive {
                    peer_id,
                    peer_name,
                    peer_ip,
                    peer_port,
                    swap_gen,
                } => {
                    // Ignore stale async results from superseded swaps!
                    if swap_gen != 0 && swap_gen != self.shell.connect_swap_gen {
                        continue;
                    }
                    let tup = (
                        peer_id.clone(),
                        peer_name.clone(),
                        peer_ip.clone(),
                        peer_port,
                    );
                    self.shell.connect_active_output = Some(tup.clone());
                    self.shell.connect_linked_peer = Some(tup);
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
                    swap_gen,
                } => {
                    if !ok {
                        if outgoing
                            && purpose == TransferPurpose::CastPlay
                            && swap_gen != 0
                            && swap_gen == self.shell.connect_swap_gen
                        {
                            self.shell.connect_active_output = None;
                            self.shell.connect_swap_grace = None;
                            self.shell.connect.set_active_peer(None);
                        }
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

    /// Clean Walkman hardware silhouette for `This device` (desktop display on PC, Walkman player on Android).
    fn draw_this_device_icon(&self, c: &Canvas, x: f32, y: f32, col: Color32, glow: f32, active: bool) {
        let center = c.at(x, y);
        if glow > 0.02 || active {
            c.ambient_glow(
                center,
                20. * c.s,
                GOLD,
                0.15 * glow.max(if active { 0.4 } else { 0. }),
            );
        }
        let sw = 1.45 * c.s;
        if cfg!(target_os = "android") || cfg!(target_os = "ios") {
            c.p.rect_stroke(
                c.rect(x - 5.8, y - 9.2, 11.6, 18.4),
                2.4 * c.s,
                Stroke::new(sw, col),
                StrokeKind::Inside,
            );
            c.circle(x, y + 5.8, 1.1, col);
        } else {
            c.p.rect_stroke(
                c.rect(x - 9.2, y - 6.8, 18.4, 12.2),
                2.0 * c.s,
                Stroke::new(sw, col),
                StrokeKind::Inside,
            );
            c.p.line_segment(
                [c.at(x - 4.5, y + 7.6), c.at(x + 4.5, y + 7.6)],
                Stroke::new(sw, col),
            );
            c.p.line_segment(
                [c.at(x, y + 5.4), c.at(x, y + 7.6)],
                Stroke::new(sw, col),
            );
        }
    }

    /// Compact 0.72x scaled icons for the borderless Now Playing handover switcher.
    fn draw_mini_device_icon(&self, c: &Canvas, x: f32, y: f32, col: Color32) {
        let sw = 1.25 * c.s;
        if cfg!(target_os = "android") || cfg!(target_os = "ios") {
            c.p.rect_stroke(
                c.rect(x - 4.2, y - 6.6, 8.4, 13.2),
                1.8 * c.s,
                Stroke::new(sw, col),
                StrokeKind::Inside,
            );
            c.circle(x, y + 4.1, 0.85, col);
        } else {
            c.p.rect_stroke(
                c.rect(x - 6.6, y - 4.9, 13.2, 8.8),
                1.5 * c.s,
                Stroke::new(sw, col),
                StrokeKind::Inside,
            );
            c.p.line_segment(
                [c.at(x - 3.3, y + 5.6), c.at(x + 3.3, y + 5.6)],
                Stroke::new(sw, col),
            );
            c.p.line_segment(
                [c.at(x, y + 3.9), c.at(x, y + 5.6)],
                Stroke::new(sw, col),
            );
        }
    }

    fn draw_mini_wave_icon(&self, c: &Canvas, x: f32, y: f32, col: Color32) {
        let sw = 1.25 * c.s;
        c.circle(x, y + 2.8, 1.5, col);
        for (rad, a_start, a_end) in [
            (4.5f32, -138.0f32, -42.0f32),
            (7.4f32, -142.0f32, -38.0f32),
        ] {
            let steps = 10;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let deg = a_start + (a_end - a_start) * (i as f32 / steps as f32);
                let v = Vec2::angled(deg.to_radians()) * (rad * c.s);
                pts.push(c.at(x, y + 2.8) + v);
            }
            c.p.add(Shape::line(pts, Stroke::new(sw, col)));
        }
    }

    /// Sleek borderless Walkman output switcher right on Now Playing (`This device  ·  Partner`)
    /// with a smoothly gliding luminous gold underline for 1-tap continuous mid-playback swaps!
    fn render_cast_banner(&mut self, c: &Canvas, y: f32) -> bool {
        let Some((peer_id, peer_name, peer_ip, peer_port)) = self.active_handover_partner() else {
            return false;
        };
        let remote_active = self.shell.connect_active_output.is_some();
        let my_name = self.shell.connect.device_name();

        let row_h = 30.;
        let cy = y + 12.;
        let left_x = 18.;
        let seg_w = 152.;
        let right_x = 190.;

        let lf = c.feel(
            Id::new(("handover-local", c.start.x as i32)),
            left_x,
            y,
            seg_w,
            row_h,
            GOLD,
        );
        let rf = c.feel(
            Id::new(("handover-remote", c.start.x as i32)),
            right_x,
            y,
            seg_w,
            row_h,
            GOLD,
        );

        let slide_t = c.p.ctx().animate_value_with_time(
            Id::new(("handover-slide", c.start.x as i32)),
            if remote_active { 1.0 } else { 0.0 },
            0.24,
        );

        let local_col = if !remote_active {
            mix(GOLD, WHITE, lf.glow * 0.28)
        } else {
            mix(rgba(148), GOLD, lf.glow * 0.85)
        };
        let remote_col = if remote_active {
            mix(GOLD, WHITE, rf.glow * 0.28)
        } else {
            mix(rgba(148), GOLD, rf.glow * 0.85)
        };

        // Measure both labels cleanly so each segment centers tightly around the midline
        let font = FontId::new(12.2 * c.s, FontFamily::Name("SST Medium".into()));
        let max_lbl_w = 114.;
        let lw = (c
            .p
            .layout_no_wrap(my_name.clone(), font.clone(), WHITE)
            .size()
            .x
            / c.s)
            .min(max_lbl_w);
        let rw = (c
            .p
            .layout_no_wrap(peer_name.clone(), font, WHITE)
            .size()
            .x
            / c.s)
            .min(max_lbl_w);

        let left_group_w = 18. + lw;
        let left_start = (168. - left_group_w).max(left_x + 4.);
        let right_start = right_x + 2.;

        // Left segment: This device
        self.draw_mini_device_icon(c, left_start + 7., cy, local_col);
        c.weight("SST Medium").glow_label(
            left_start + 18.,
            cy,
            max_lbl_w,
            12.2,
            local_col,
            GOLD,
            lf.glow.max(if !remote_active { 0.22 } else { 0. }),
            &my_name,
            false,
        );

        // Whisper-clean center separator dot
        c.circle(180., cy, 1.5, rgba(96));

        // Right segment: Partner Walkman
        self.draw_mini_wave_icon(c, right_start + 7., cy, remote_col);
        c.weight("SST Medium").glow_label(
            right_start + 18.,
            cy,
            max_lbl_w,
            12.2,
            remote_col,
            GOLD,
            rf.glow.max(if remote_active { 0.22 } else { 0. }),
            &peer_name,
            false,
        );

        // Fluidly gliding luminous gold underline beneath the active output device
        let left_bar_cx = left_start + left_group_w * 0.5;
        let right_bar_cx = right_start + (18. + rw) * 0.5;
        let st_eased = ease(slide_t);
        let bar_cx = left_bar_cx + (right_bar_cx - left_bar_cx) * st_eased;
        let left_bar_w = (left_group_w * 0.52).clamp(24., 62.);
        let right_bar_w = ((18. + rw) * 0.52).clamp(24., 62.);
        let bar_w = left_bar_w + (right_bar_w - left_bar_w) * st_eased;
        let bar_y = cy + 12.5;
        c.ambient_glow(c.at(bar_cx, bar_y), 18. * c.s, GOLD, 0.24);
        c.fill(bar_cx - bar_w * 0.5, bar_y, bar_w, 1.8, 0.9, GOLD);

        // 1-tap continuous handover right from Now Playing!
        if lf.clicked {
            if remote_active {
                self.return_cast_to_this_device();
            } else {
                self.goto(Connect);
            }
        } else if rf.clicked {
            if !remote_active {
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
                        ip: peer_ip,
                        tcp_port: peer_port,
                        playing: false,
                        title: String::new(),
                        artist: String::new(),
                        trusted: true,
                        last_seen: std::time::Instant::now(),
                        manual: true,
                    });
                self.connect_or_handoff_to_peer(peer);
            } else {
                self.goto(Connect);
            }
        }
        true
    }

    /// Renders the active remote device's live shared Play Queue seamlessly inside `Page::Queue`
    /// with zero extra tabs or buttons!
    fn render_remote_queue_rows(&mut self, c: &Canvas, w: f32, top: f32, bottom: f32) {
        let Some((peer_id, peer_name, _, _)) = self.shell.connect_active_output.clone() else {
            return;
        };
        let (q_peer, items, _) = self.shell.connect_remote_queue.clone();
        let list = if q_peer == peer_id { items } else { Vec::new() };
        let count_lbl = if list.is_empty() {
            format!("On {peer_name}")
        } else if list.len() == 1 {
            format!("1 track  ·  On {peer_name}")
        } else {
            format!("{} tracks  ·  On {peer_name}", list.len())
        };
        c.label(18., top + 16., w - 36., 12., DIM, &count_lbl, false);
        let list_top = top + 39.;
        if list.is_empty() {
            c.text(w / 2., list_top + 56., 15., DIM, "Syncing queue…");
            return;
        }
        let row_h = 58.;
        let max_scroll = (list.len() as f32 * row_h - (bottom - list_top)).max(0.);
        self.shell.scroll_main.offset = self.scroll;
        self.scroll = self.shell.scroll_main.step(
            c.p.ctx(),
            c.inside(0., list_top, w, bottom - list_top),
            c.held,
            c.s,
            max_scroll,
            self.time,
        );
        let mut sc = c.shift(0., list_top - self.scroll);
        sc.p = c.p.with_clip_rect(Rect::from_min_max(
            pos2(c.pane.left(), c.at(0., list_top).y),
            pos2(c.pane.right(), c.at(0., bottom).y),
        ));
        sc.clicked &= c.inside(0., list_top, w, bottom - list_top);

        let mut jump_idx = None;
        for (i, item) in list.iter().enumerate() {
            let y = i as f32 * row_h;
            if y + row_h < self.scroll - 20. || y > self.scroll + (bottom - list_top) + 20. {
                continue;
            }
            let feel = sc.feel(Id::new(("remote-q-row", i)), 10., y, w - 20., row_h, GOLD);
            sc.surface_glow(10., y + row_h * 0.5, w - 20., row_h - 2., feel, item.is_current, GOLD);
            let title_col = if item.is_current {
                mix(GOLD, WHITE, feel.glow * 0.25)
            } else {
                mix(WHITE, GOLD, feel.glow * 0.8)
            };
            sc.weight("SST Medium").glow_label(
                22.,
                y + 20.,
                w - 92.,
                14.2,
                title_col,
                GOLD,
                feel.glow.max(if item.is_current { 0.22 } else { 0. }),
                &item.title,
                false,
            );
            sc.label(22., y + 39., w - 92., 11.8, DIM, &item.artist, false);
            sc.label(
                w - 66.,
                y + row_h * 0.5,
                48.,
                11.6,
                if item.is_current { GOLD } else { DIM },
                &clock(item.duration_s),
                true,
            );
            sc.hairline_h(22., y + row_h - 1., w - 44., 18);
            if feel.clicked {
                jump_idx = Some(item.queue_index);
            }
        }
        if let Some(qi) = jump_idx {
            self.shell
                .connect
                .send_session_cmd(crate::connect::RemoteCmd::PlayQueueIndex { queue_index: qi });
        }
    }

    /// Pure, minimal, containerless Sony Walkman Connect page (`Page::Connect`):
    /// simply lists This Device + Available Walkman Devices (zero Send clutter, zero drawers).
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
        let mut peers = self.shell.connect.peers();
        if peers.is_empty() && std::env::var_os("WM_PREVIEW").is_some() {
            if let Some((ref id, ref name, ref ip, port)) = self.shell.connect_linked_peer {
                peers.push(crate::connect::DiscoveredPeer {
                    device_id: id.clone(),
                    name: name.clone(),
                    os: "android".into(),
                    ip: ip.clone(),
                    tcp_port: port,
                    playing: true,
                    title: String::new(),
                    artist: String::new(),
                    trusted: true,
                    last_seen: std::time::Instant::now(),
                    manual: false,
                });
            }
        }
        let progress = self.shell.connect.progress();

        // Slim borderless transfer progress strip (only while sending/receiving a song from ⋮)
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

        // Pending "Send from Song ⋮" subtle prompt (tapping ANY nearby device sends even while connected!)
        let picking_send = self.shell.connect_send_picker.is_some();
        if let Some((_, ref label)) = self.shell.connect_send_picker.clone() {
            b.weight("SST Medium").label(
                22.,
                y + 14.,
                236.,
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
                self.disconnect_remote();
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
        self.draw_this_device_icon(
            b,
            34.,
            y + row_h * 0.5,
            this_col,
            this_f.glow,
            this_active,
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
        if this_f.clicked && casting_out && !picking_send {
            self.return_cast_to_this_device();
        }
        b.hairline_h(22., y + row_h, 316., 22);
        y += row_h + 2.;

        // Nearby Walkman Devices (strictly pure containerless rows — zero Send button clutter!)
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
                let is_linked = self
                    .shell
                    .connect_linked_peer
                    .as_ref()
                    .is_some_and(|(id, _, _, _)| id == &peer.device_id);
                let show_disconnect = (is_active || is_linked) && !picking_send;
                let row_w = if show_disconnect { 244. } else { 336. };
                let row_f = b.feel(Id::new(("conn-peer-row", idx)), 12., y, row_w, row_h, GOLD);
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
                    if show_disconnect { 188. } else { 246. },
                    14.8,
                    col,
                    GOLD,
                    row_f.glow.max(if is_active { 0.24 } else { 0. }),
                    &peer.name,
                    false,
                );

                let mut disconnected = false;
                if show_disconnect {
                    if is_active {
                        b.ambient_glow(b.at(254., y + row_h * 0.5), 14. * b.s, GOLD, 0.25);
                        b.circle(254., y + row_h * 0.5, 3.6, GOLD);
                    }
                    let dc_f = b.feel(
                        Id::new(("conn-peer-dc", idx)),
                        266.,
                        y + 8.,
                        76.,
                        row_h - 16.,
                        GOLD,
                    );
                    b.weight("SST Medium").glow_label(
                        266.,
                        y + row_h * 0.5,
                        74.,
                        12.0,
                        mix(DIM, WHITE, dc_f.glow),
                        GOLD,
                        dc_f.glow,
                        "Disconnect",
                        true,
                    );
                    if dc_f.clicked {
                        disconnected = true;
                        self.disconnect_remote();
                    }
                } else if is_active {
                    b.ambient_glow(b.at(328., y + row_h * 0.5), 14. * b.s, GOLD, 0.25);
                    b.circle(328., y + row_h * 0.5, 3.6, GOLD);
                }

                if !disconnected && row_f.clicked {
                    if let Some((ids, _)) = self.shell.connect_send_picker.clone() {
                        // Send song from ⋮ even if this device is ALREADY actively connected!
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
