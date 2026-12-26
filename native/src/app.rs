use super::{
    draw::*,
    library::{Library, Song},
    lyrics::Line,
    playback::{Options, Player, HZ},
};
use eframe::egui::*;
use serde_json::{json, Value};
use std::{collections::HashMap, path::PathBuf, time::Duration};
use wm_player::queue::Queue as PlayOrder;
#[path = "views.rs"]
mod views;
include!("shell.rs");
include!("browse.rs");
include!("home.rs");
include!("panels.rs");
include!("control.rs");
include!("pulse.rs");
include!("tape.rs");
include!("connect_ui.rs");
#[derive(PartialEq, Clone, Copy, Debug)]
enum Page {
    Now,
    Home,
    Welcome,
    Volume,
    Devices,
    Headphones,
    Settings,
    Effects,
    Folder,
    Spectrum,
    Albums,
    Artists,
    Genres,
    Playlists,
    Transfers,
    Directories,
    Collection,
    Disc,
    Library,
    Queue,
    Favorites,
    Sound,
    Lyrics,
    Info,
    Menu,
    Tape,
    HiRes,
    Output,
    Connect,
}
use Page::*;

#[cfg(target_os = "android")]
struct AndroidAudioHost {
    player: std::sync::Arc<std::sync::Mutex<Option<Player>>>,
    bg_deck: std::sync::Arc<std::sync::Mutex<BackgroundDeck>>,
    media_wake: std::sync::Arc<(std::sync::Mutex<u64>, std::sync::Condvar)>,
    ui_ctx: std::sync::Arc<std::sync::Mutex<Option<Context>>>,
    connect: std::sync::Mutex<Option<std::sync::Arc<crate::connect::ConnectHost>>>,
    tape_active: std::sync::atomic::AtomicBool,
    supervisor_started: std::sync::Once,
}

#[cfg(target_os = "android")]
fn android_audio_host() -> &'static AndroidAudioHost {
    static HOST: std::sync::OnceLock<AndroidAudioHost> = std::sync::OnceLock::new();
    HOST.get_or_init(|| {
        let wake = std::sync::Arc::new((
            std::sync::Mutex::new(0u64),
            std::sync::Condvar::new(),
        ));
        crate::android_bt::register_media_wake(wake.clone());
        AndroidAudioHost {
            player: std::sync::Arc::new(std::sync::Mutex::new(None)),
            bg_deck: std::sync::Arc::new(std::sync::Mutex::new(BackgroundDeck::default())),
            media_wake: wake,
            ui_ctx: std::sync::Arc::new(std::sync::Mutex::new(None)),
            connect: std::sync::Mutex::new(None),
            tape_active: std::sync::atomic::AtomicBool::new(false),
            supervisor_started: std::sync::Once::new(),
        }
    })
}

#[cfg(target_os = "android")]
pub fn clear_android_ui_ctx() {
    if let Ok(mut g) = android_audio_host().ui_ctx.lock() {
        *g = None;
    }
}

pub struct App {
    lib: Library,
    queue: PlayOrder,
    q: Value,
    id: usize,
    has_session: bool,
    opts: Options,
    allow_session: bool,
    player: std::sync::Arc<std::sync::Mutex<Option<Player>>>,
    position: f64,
    route: String,
    codec: String,
    lines: Vec<Line>,
    icons: HashMap<String, TextureHandle>,
    icon_blurs: HashMap<String, BlurredTexture>,
    page: Page,
    from_page: Page,
    shell: Shell,
    scroll: f32,

    time: f64,
    change: f64,
    navigated: f64,
    prev: usize,
    dir: f32,
    pulse: f64,
    message: String,
    notice_at: f64,
    until: f64,
    down: Option<Pos2>,
    seek: Option<f64>,
    drag_scroll: bool,
    test_frame: usize,
    motion_preview: bool,
    capturing: bool,
    lyric_scroll: f32,
    manual_until: f64,
}
/// Zero-panic SFNT / TrueType Collection (TTC/OTC) header check so probing OS fonts
/// can never panic inside `epaint`/`ab_glyph` on exotic Android OEM ROMs.
fn valid_sfnt_face(bytes: &[u8], index: u32) -> bool {
    let valid_tag = |tag: &[u8]| {
        matches!(
            tag,
            [0x00, 0x01, 0x00, 0x00] | b"OTTO" | b"true" | b"typ1"
        )
    };
    if bytes.len() < 12 {
        return false;
    }
    if &bytes[0..4] == b"ttcf" {
        let num = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        if index >= num {
            return false;
        }
        let off_pos = 12 + (index as usize) * 4;
        if off_pos + 4 > bytes.len() {
            return false;
        }
        let face_off = u32::from_be_bytes([
            bytes[off_pos],
            bytes[off_pos + 1],
            bytes[off_pos + 2],
            bytes[off_pos + 3],
        ]) as usize;
        face_off + 4 <= bytes.len() && valid_tag(&bytes[face_off..face_off + 4])
    } else {
        index == 0 && valid_tag(&bytes[0..4])
    }
}

fn build_fonts(include_system_fallbacks: bool) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "Roboto".into(),
        FontData::from_static(include_bytes!("../assets/Roboto.ttf")).into(),
    );
    fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .unwrap()
        .insert(0, "Roboto".into());

    if include_system_fallbacks {
        // Platform fallback chains: Japanese (Nihongo) first, then Korean/Chinese & global scripts.
        let candidates: &[(&str, &str, u32)] = if cfg!(target_os = "android") {
            &[
                ("CJK-JP", "/system/fonts/NotoSansCJK-Regular.ttc", 0),
                ("CJK-JP-OTF", "/system/fonts/NotoSansJP-Regular.otf", 0),
                ("CJK-JP-ALT", "/system/fonts/NotoSansCJKjp-Regular.otf", 0),
                ("CJK-KR", "/system/fonts/NotoSansKR-Regular.otf", 0),
                ("CJK-SC", "/system/fonts/NotoSansSC-Regular.otf", 0),
                ("CJK-FB", "/system/fonts/DroidSansFallback.ttf", 0),
                ("Arabic", "/system/fonts/NotoSansArabic-Regular.ttf", 0),
                ("Thai", "/system/fonts/NotoSansThai-Regular.ttf", 0),
                ("Deva", "/system/fonts/NotoSansDevanagari-Regular.ttf", 0),
                ("Hebrew", "/system/fonts/NotoSansHebrew-Regular.ttf", 0),
                ("Sym1", "/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf", 0),
                ("Sym2", "/system/fonts/NotoSansSymbols-Regular-Subsetted2.ttf", 0),
            ]
        } else if cfg!(windows) {
            &[
                ("CJK-JP", "C:/Windows/Fonts/meiryo.ttc", 0),
                ("CJK-JP-YU", "C:/Windows/Fonts/YuGothR.ttc", 0),
                ("CJK-KR", "C:/Windows/Fonts/malgun.ttf", 0),
                ("CJK-SC", "C:/Windows/Fonts/msyh.ttc", 0),
                ("Sym", "C:/Windows/Fonts/seguisym.ttf", 0),
            ]
        } else if cfg!(any(target_os = "macos", target_os = "ios")) {
            &[
                ("CJK-JP", "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc", 0),
                ("CJK-JP-2", "/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
            ]
        } else {
            &[
                ("CJK-JP", "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 0),
                ("CJK-JP-2", "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 0),
                ("CJK-JP-3", "/usr/share/fonts/opentype/noto/NotoSansJP-Regular.otf", 0),
                ("Sym", "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf", 0),
            ]
        };

        let mut loaded_cjk_ttc = false;
        let prop = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
        for &(key, path, idx) in candidates {
            if loaded_cjk_ttc && key.starts_with("CJK-") {
                continue;
            }
            if let Ok(data) = std::fs::read(path) {
                if valid_sfnt_face(&data, idx) {
                    let mut fd = FontData::from_owned(data);
                    fd.index = idx;
                    fonts.font_data.insert(key.into(), fd.into());
                    prop.push(key.into());
                    if key == "CJK-JP" && path.ends_with("NotoSansCJK-Regular.ttc") {
                        loaded_cjk_ttc = true;
                    }
                }
            }
        }
    }

    // Embed Sony SST weights statically so Android/iOS/desktop never miss primary typography;
    // every weight inherits the full Proportional + CJK/Nihongo/Unicode fallback chain.
    for (name, bytes) in [
        ("SST", include_bytes!("../assets/fonts/SSTRg.TTF").as_slice()),
        ("SST Light", include_bytes!("../assets/fonts/SSTLight.TTF").as_slice()),
        ("SST Medium", include_bytes!("../assets/fonts/SSTMedium.TTF").as_slice()),
        ("SST Bold", include_bytes!("../assets/fonts/SSTBold.TTF").as_slice()),
    ] {
        let mut family = fonts.families[&FontFamily::Proportional].clone();
        fonts
            .font_data
            .insert(name.into(), FontData::from_static(bytes).into());
        family.insert(0, name.into());
        let key = if name == "SST" {
            FontFamily::Proportional
        } else {
            FontFamily::Name(name.into())
        };
        fonts.families.insert(key, family);
    }
    fonts
}

/// Resolves persisted `last_played` progress from `settings.json` against the loaded library.
/// Matches by canonical track `path` first (falling back to `id` only when `path` is absent),
/// clamps `position` to `[0, duration]` (resetting to `0.0` within 0.5 s of track end),
/// and returns `None` on fresh launches so nothing is falsely queued or playing.
fn parse_last_played(settings: &Value, songs: &[Song]) -> Option<(usize, f64, bool, u8)> {
    let lp = settings.get("last_played")?.as_object()?;
    if songs.is_empty() {
        return None;
    }
    let path_str = lp.get("path").and_then(|v| v.as_str()).unwrap_or("").trim();
    let saved_id = lp.get("id").and_then(|v| v.as_u64()).map(|v| v as usize);
    let idx = if !path_str.is_empty() {
        let target = std::path::Path::new(path_str);
        songs
            .iter()
            .position(|s| s.path == target)
            .or_else(|| {
                let fname = target.file_name()?;
                saved_id.filter(|&i| {
                    songs
                        .get(i)
                        .and_then(|s| s.path.file_name())
                        == Some(fname)
                })
            })?
    } else {
        saved_id.filter(|&i| i < songs.len())?
    };
    let dur = songs[idx].duration();
    let raw_pos = lp.get("position").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let pos = if !raw_pos.is_finite() || raw_pos < 0.0 {
        0.0
    } else if dur > 1.0 && raw_pos >= dur - 0.5 {
        0.0
    } else if dur > 0.0 {
        raw_pos.min(dur)
    } else {
        raw_pos
    };
    let shuffled = lp.get("shuffled").and_then(|v| v.as_bool()).unwrap_or(false);
    let repeat = lp
        .get("repeat")
        .and_then(|v| v.as_u64())
        .or_else(|| settings.get("repeat").and_then(|v| v.as_u64()))
        .unwrap_or(0)
        .min(2) as u8;
    Some((idx, pos, shuffled, repeat))
}

/// Encodes the current playback session for `settings.json`, returning `Value::Null`
/// whenever the user has not started a playback session yet.
fn encode_last_played(
    has_session: bool,
    songs: &[Song],
    id: usize,
    position: f64,
    shuffled: bool,
    repeat: u8,
) -> Value {
    if !has_session || id >= songs.len() {
        return Value::Null;
    }
    let song = &songs[id];
    let dur = song.duration();
    let pos = if !position.is_finite() || position < 0.0 {
        0.0
    } else if dur > 1.0 && position >= dur - 0.5 {
        0.0
    } else if dur > 0.0 {
        position.min(dur)
    } else {
        position
    };
    let rounded = (pos * 100.0).round() / 100.0;
    json!({
        "path": song.path.to_string_lossy(),
        "id": id,
        "position": rounded,
        "shuffled": shuffled,
        "repeat": repeat.min(2),
    })
}

impl App {
    pub fn new(
        ctx: &Context,
        assets: PathBuf,
        folder: PathBuf,
        #[cfg(windows)] hwnd: Option<windows::Win32::Foundation::HWND>,
    ) -> Self {
        let preview_mode = std::env::var_os("WM_PREVIEW").is_some();
        // Preview/screenshot runs load system CJK synchronously; interactive runs load asynchronously
        // during the 1.2s black startup beat so cold start has zero UI thread I/O stall.
        ctx.set_fonts(build_fonts(preview_mode));
        let font_rx = if preview_mode {
            None
        } else {
            Some(job(|| build_fonts(true)))
        };
        let folder = if std::env::var_os("WM_PREVIEW").is_some() {
            std::env::temp_dir().join("wm-render-check")
        } else {
            folder
        };
        let lib = Library::load(assets, folder);
        let mut queue = PlayOrder::default();
        let mut opts = Options {
            strict: lib.settings["strict"] != false,
            equalize: lib.settings["eq"] == true,
            ..Default::default()
        };
        if let Some(v) = lib.settings["bands"].as_array() {
            for (n, level) in opts.bands.iter_mut().zip(v) {
                *n = level.as_f64().unwrap_or_default() as f32;
            }
        }
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos();
        let restored = if preview_mode {
            None
        } else {
            parse_last_played(&lib.settings, &lib.songs)
        };
        let (id, position, has_session, restored_shuffled, restored_repeat) =
            if let Some((rid, rpos, rshuf, rrep)) = restored {
                (rid, rpos, true, rshuf, Value::from(rrep))
            } else if preview_mode {
                let pid = lib.settings["id"].as_u64().unwrap_or(0) as usize;
                let pid = if pid < lib.songs.len() { pid } else { 0 };
                (
                    pid,
                    0.0,
                    !lib.songs.is_empty(),
                    false,
                    lib.settings["repeat"].clone(),
                )
            } else {
                (0, 0.0, false, false, lib.settings["repeat"].clone())
            };
        let q = queue.update(&json!({
            "op": "restore",
            "items": (0..lib.songs.len()).collect::<Vec<_>>(),
            "id": id,
            "seed": seed,
            "repeat": restored_repeat,
            "shuffled": restored_shuffled,
        }));
        let lines = if has_session {
            lib.songs.get(id).map(Song::lyrics).unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut shell = Shell::new(ctx, &lib, &mut opts);
        shell.font_rx = font_rx;
        let initial = if shell.ready { Home } else { Welcome };
        #[cfg(target_os = "android")]
        let player_slot = {
            let host = android_audio_host();
            if let Ok(mut g) = host.ui_ctx.lock() {
                *g = Some(ctx.clone());
            }
            host.player.clone()
        };
        #[cfg(not(target_os = "android"))]
        let player_slot = std::sync::Arc::new(std::sync::Mutex::new(None));

        let mut app = Self {
            lib,
            queue,
            opts,
            allow_session: false,
            q,
            id,
            has_session,
            player: player_slot,
            position,
            route: String::new(),
            codec: String::new(),
            lines,
            icons: HashMap::new(),
            icon_blurs: HashMap::new(),
            page: initial,
            from_page: initial,
            shell,
            scroll: 0.,

            time: 0.,
            change: -2.,
            navigated: -2.,
            prev: id,
            dir: 1.,
            pulse: -1.,
            message: String::new(),
            notice_at: -1.,
            until: -1.,
            down: None,
            seek: None,
            drag_scroll: false,
            test_frame: 0,
            motion_preview: matches!(
                std::env::var("WM_PREVIEW").as_deref(),
                Ok("motion" | "wide-startup")
            ),
            capturing: false,
            lyric_scroll: 0.,
            manual_until: 0.,
        };
        if let Ok(target) = std::env::var("WM_PREVIEW") {
            match target.as_str() {
                "control" | "wide-control" | "xm-demo" | "nc-opt" => app.shell.sound_tab = 2,
                "fx" | "fx-bottom" | "fx-direct" | "fx-presets" => app.shell.sound_tab = 1,
                _ => {}
            }
            match target.as_str() {
                "sound" => {
                    app.opts.equalize = true;
                    app.opts.strict = false;
                    app.opts.fx.eq_on = true;
                    app.shell.eq_preset = crate::dsp::EqPreset::Bright;
                    app.opts.bands = crate::dsp::EqPreset::Bright.factory_bands().unwrap();
                    app.shell.eq_selected_band = 6;
                }
                "fx" | "fx-bottom" => {
                    app.opts.equalize = true;
                    app.opts.strict = false;
                    app.opts.fx.eq_on = true;
                    app.opts.fx.dsee_ultimate = true;
                    app.opts.fx.dc_phase_on = true;
                    app.opts.fx.dc_phase_type = crate::dsp::DcPhaseType::BStandard;
                    app.opts.fx.vinyl_on = true;
                    app.opts.fx.vinyl_mode = crate::dsp::VinylMode::Standard;
                    if target == "fx-bottom" {
                        app.scroll = 640.;
                        app.shell.scroll_main.offset = 640.;
                    }
                }
                "fx-direct" => {
                    app.opts.equalize = false;
                }
                "fx-presets" => {
                    app.opts.equalize = true;
                    app.opts.strict = false;
                    app.opts.fx.dsee_ultimate = true;
                    app.shell.preset_modal = true;
                    app.shell.saved_presets[0] = Some(SavedSoundSetting {
                        name: "Late Night Warmth".into(),
                        eq_on: true,
                        eq_preset: crate::dsp::EqPreset::Relaxed.index(),
                        bands: crate::dsp::EqPreset::Relaxed.factory_bands().unwrap(),
                        dsee_ultimate: true,
                        dc_phase_on: true,
                        dc_phase_type: crate::dsp::DcPhaseType::ALow.index(),
                        normalize: false,
                        vinyl_on: true,
                        vinyl_mode: crate::dsp::VinylMode::Standard.index(),
                    });
                    app.shell.saved_presets[1] = Some(SavedSoundSetting {
                        name: "IEM Studio Reference".into(),
                        eq_on: true,
                        eq_preset: crate::dsp::EqPreset::Vocal.index(),
                        bands: crate::dsp::EqPreset::Vocal.factory_bands().unwrap(),
                        dsee_ultimate: true,
                        dc_phase_on: true,
                        dc_phase_type: crate::dsp::DcPhaseType::BStandard.index(),
                        normalize: true,
                        vinyl_on: false,
                        vinyl_mode: 0,
                    });
                }
                "song-menu" => {
                    if !app.lib.songs.is_empty() {
                        app.shell.song_menu = Some((0, None));
                        app.shell.modal_t = 1.0;
                    }
                }
                "update-modal" | "update-pulse" => {
                    let info = crate::updater::ReleaseInfo {
                        tag: "v1.5.2d".into(),
                        notes: "What's New in Walkman v1.5.2d\n\nTPS-L2 Cassette Player\n• Real-world analog Cue & Review FF/REW scrubbing: holding FF or REW now plays live pitched forward/reverse tape audio through a magnetic head filter when playing, or authentic DC transport motor whirr when stopped, complete with mechanical latch/release/end-stop clicks, progressive 3.5x–18x motor torque acceleration, and tactile Android reel haptics.\n\nEnhanced Lyrics (.elrc)\n• Smart case-insensitive sidecar discovery across track folders, sibling Lyrics/ subfolders, double extensions (.flac.elrc), and track-number-stripped fuzzy title/artist matching, with live automatic re-detection.\n• Added UTF-16 LE/BE & BOM decoding, embedded synced lyric tag extraction, colon centisecond timestamps (<00:12:34>), inline [mm:ss.xx] word sync, [bg:...] backing vocals, and non-timestamp <...> tag resilience.\n\nWindows PC Fixes\n• Fixed pitch-black fullscreen screen blink when Windows Volume or Brightness overlays appear/disappear (eliminates OpenGL WGL DirectFlip mode switching while keeping edge-to-edge borderless fullscreen).\n• Added graceful auto-retry and readable notice for Windows WASAPI 0x8889000A (device in exclusive use by another app).".into(),
                        asset_name: if cfg!(target_os = "android") {
                            "Walkman-Android-arm64.apk".into()
                        } else {
                            "Walkman-Setup.exe".into()
                        },
                        download_url: "https://github.com/ExelecAKL/OpenWalkman/releases/latest".into(),
                        asset_size: 16_800_000,
                    };
                    app.shell.update_info = Some(info.clone());
                    app.shell.update_status = if target == "update-pulse" {
                        app.shell.update_pulse_t = 0.72;
                        crate::updater::UpdateState::Downloading {
                            downloaded: 10_400_000,
                            total: 16_800_000,
                        }
                    } else {
                        crate::updater::UpdateState::Available(info)
                    };
                    app.shell.update_modal = true;
                    app.shell.modal_t = 1.0;
                }
                "sort-modal" => {
                    app.shell.sort_modal = Some(Library);
                    app.shell.audio_filter = AudioFilter::HiRes;
                    app.shell.modal_t = 1.0;
                }
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                "quit-modal" => {
                    app.shell.quit_modal = true;
                    app.shell.modal_t = 1.0;
                }
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                "quit-outro" => {
                    app.shell.quit_outro = Some(0.46);
                }
                "tape" | "wide-tape" => {
                    app.position = 82.0;
                    app.shell.tape_skin = TapeSkin::Ahf;
                    app.shell.tape_play_t = 1.0;
                }
                "tape-open" => {
                    app.position = 82.0;
                    app.shell.tape_skin = TapeSkin::UcxS;
                    app.shell.tape_door_open = true;
                    app.shell.tape_door_t = 1.0;
                    app.shell.tape_carousel_x = 6.0;
                    app.shell.tape_carousel_target = 6.0;
                }
                "settings-bottom" => {
                    app.scroll = 640.;
                }
                "now-peek" => {
                    app.shell.album_drag_x = -96.;
                    app.shell.album_swipe_lock = true;
                }
                #[cfg(any(windows, target_os = "android"))]
                "xm-demo" => {
                    app.scroll = 140.;
                    app.shell.scroll_main.offset = 140.;
                }
                #[cfg(any(windows, target_os = "android"))]
                "nc-opt" => {
                    let mut h = crate::xm::demo();
                    if let Some(opt) = h.optimizer.as_mut() {
                        opt.status = crate::xm::OptimizerStatus::InProgressBarometric;
                    }
                    app.shell.headset = Some(h);
                    app.codec = "LDAC".into();
                    app.shell.nc_opt_modal = true;
                    app.shell.nc_opt_running = true;
                    app.shell.nc_opt_done = false;
                    app.shell.nc_opt_phase =
                        Some(crate::xm::OptimizerStatus::InProgressBarometric);
                    app.shell.modal_t = 1.0;
                }
                "details" => {
                    app.route = "Shared PCM · 48000 Hz · DSD64 Remastering · Kaiser FIR".into();
                    app.codec = "LDAC".into();
                }
                "lyrics-plain" => {
                    let sample_lrc = concat!(
                        "[00:00.00]Golden light across the midnight wire\n",
                        "[00:02.20]Every syllable stays bright and clear\n",
                        "[00:05.10]Holding every whisper in a velvet haze\n",
                        "[00:08.00]Streaming pure and quiet through the dark\n"
                    );
                    app.lines = crate::lyrics::parse(sample_lrc, 12.0);
                    app.has_session = true;
                    app.position = 2.25;
                }
                "lyrics" | "wide-lyrics" => {
                    let sample_elrc = concat!(
                        "[00:00.00]<00:00.00>Golden <00:00.42>light <00:00.82>across <00:01.20>the <00:01.40>midnight <00:01.95>wire\n",
                        "[00:02.20]<00:02.20>Every <00:02.55>syllable <00:03.05>is <00:03.28>drifting <00:03.78>smooth <00:04.20>and <00:04.45>warm\n",
                        "[00:05.10]<00:05.10>Holding <00:05.55>every <00:05.95>whisper <00:06.45>in <00:06.68>a <00:06.85>velvet <00:07.35>haze\n",
                        "[00:08.00]<00:08.00>Streaming <00:08.50>pure <00:08.90>and <00:09.15>quiet <00:09.65>through <00:10.05>the <00:10.25>dark\n"
                    );
                    app.lines = crate::lyrics::parse(sample_elrc, 12.0);
                    app.has_session = true;
                    app.position = 3.56;
                }
                "wide-connect-remote" | "connect-remote" => {
                    let partner_id = "wm-preview-partner".to_owned();
                    let partner_name = "itel S666LN".to_owned();
                    let (title, artist, album, format, dur) = if !app.lib.songs.is_empty() {
                        let s = &app.lib.songs[app.id];
                        (
                            s.text("title").to_owned(),
                            s.text("artist").to_owned(),
                            s.text("album").to_owned(),
                            s.label().to_owned(),
                            s.duration().max(210.0),
                        )
                    } else {
                        (
                            "Back In Black".into(),
                            "AC/DC".into(),
                            "Back In Black".into(),
                            "FLAC 96 kHz / 24 bit".into(),
                            256.0,
                        )
                    };
                    let peer_tuple = (
                        partner_id.clone(),
                        partner_name.clone(),
                        "192.168.18.4".to_owned(),
                        41721u16,
                    );
                    app.shell.connect_active_output = Some(peer_tuple.clone());
                    app.shell.connect_linked_peer = Some(peer_tuple);
                    app.shell.connect_peer_states.insert(
                        partner_id,
                        (
                            crate::connect::RemotePlaybackState {
                                has_session: true,
                                playing: true,
                                title,
                                artist,
                                album,
                                format,
                                position_s: 84.0,
                                duration_s: dur,
                                volume: 96,
                                ceiling: 120,
                                shuffled: false,
                                repeat: 1,
                                ..Default::default()
                            },
                            std::time::Instant::now(),
                        ),
                    );
                    app.has_session = true;
                }
                #[cfg(windows)]
                "wide-gamepad" => {
                    app.shell.gamepad_mode = true;
                    app.shell.gamepad_snap = crate::win_gamepad::GamepadSnapshot {
                        connected: true,
                        model: Some(crate::win_gamepad::ControllerModel::DualSense),
                        transport: Some(crate::win_gamepad::TransportKind::Bluetooth),
                        battery_pct: Some(84),
                        charging: false,
                        ..Default::default()
                    };
                    app.has_session = true;
                    app.position = 68.0;
                }
                _ => {}
            }
            app.page = match target.as_str() {
                "lyrics" | "lyrics-plain" => Lyrics,
                "settings" | "settings-bottom" => Settings,
                "wide-control" => Sound,
                "idle" | "now-peek" | "connect-remote" => Now,
                "wide-connect-remote" => Connect,
                "wide-gamepad" => Home,
                "wide-settings" => Settings,
                "sound" => Sound,
                "queue" => Queue,
                "tape" | "tape-open" | "wide-tape" => Tape,
                "home" | "wide-home" | "tablet" | "update-modal" | "update-pulse" | "quit-modal" | "quit-outro" => Home,
                "welcome" | "wide-welcome" | "wide-startup" => Welcome,
                "wide-library" | "library" | "song-menu" | "sort-modal" => Library,
                "wide-lyrics" => Lyrics,
                "control" | "xm-demo" | "nc-opt" => Sound,
                "genres" => Genres,
                "lists" | "playlists" => Playlists,
                "folders" => Directories,
                "transfers" => Transfers,
                "volume" => Volume,
                "fx" | "fx-bottom" | "fx-direct" | "fx-presets" => Sound,
                "devices" => Devices,
                "spectrum" => Spectrum,
                "disc" => Disc,
                "album" => Albums,
                "timing" => Menu,
                "details" => Info,
                "output" => Output,
                _ => Now,
            };
        }
        if std::env::var_os("WM_PREVIEW").is_none() {
            #[cfg(target_os = "android")]
            {
                // If WmActivity is reattaching to a live background process session after a Recents
                // swipe-close, restore live playback & queue seamlessly and skip the cold-start splash!
                let live_state = app.shell.bg_deck.lock().ok().and_then(|d| {
                    if d.order.is_empty() {
                        return None;
                    }
                    let cur_id = d.live_id.or_else(|| d.current_id())?;
                    Some((
                        cur_id,
                        d.order.clone(),
                        d.original.clone(),
                        d.index,
                        d.shuffled,
                        d.repeat,
                        d.saved_position,
                    ))
                });
                let live_player_info = app.player.lock().ok().and_then(|g| {
                    g.as_ref().and_then(|p| {
                        let m = p.meter.lock().ok()?;
                        Some((!m.paused, m.seconds, m.path.clone()))
                    })
                });
                if let Some((cur_id, order, original, _index, shuffled, repeat, saved_pos)) =
                    live_state
                {
                    if cur_id < app.lib.songs.len()
                        && order.iter().all(|&i| i < app.lib.songs.len())
                        && original.iter().all(|&i| i < app.lib.songs.len())
                    {
                        app.shell.ambience.defer(app.time);
                        app.id = cur_id;
                        app.has_session = true;
                        app.lines = app.lib.songs[cur_id].lyrics();
                        app.q = app.queue.update(&json!({
                            "op": "restore",
                            "items": original,
                            "order": order,
                            "id": cur_id,
                            "seed": seed,
                            "repeat": repeat,
                            "shuffled": shuffled
                        }));
                        let was_in_tape = android_audio_host()
                            .tape_active
                            .load(std::sync::atomic::Ordering::Relaxed);
                        if let Some((playing_now, sec, route)) = live_player_info {
                            app.position = sec;
                            app.route = route;
                            app.shell.intro = None;
                            if was_in_tape {
                                app.page = Tape;
                                app.from_page = Now;
                            } else if playing_now {
                                app.page = Now;
                                app.from_page = Home;
                            }
                        } else {
                            app.position = saved_pos;
                            app.shell.intro = None;
                            if was_in_tape {
                                app.page = Tape;
                                app.from_page = Now;
                            }
                        }
                        if app.page == Tape && app.shell.tape_vol_keys {
                            crate::android_bt::set_tape_volume_transport(true);
                            app.shell.tape_vol_capture_synced = true;
                        }
                    } else {
                        app.sync_bg_deck();
                    }
                } else {
                    app.sync_bg_deck();
                }
                // Reattach to an active Walkman Connect remote session seamlessly if WmActivity
                // was swiped/recreated while controlling PC in the background!
                let mirror = app.shell.connect.remote_mirror_snapshot();
                if let Some(peer) = mirror.active_peer {
                    let tup = (
                        peer.device_id.clone(),
                        peer.name.clone(),
                        peer.ip.clone(),
                        peer.tcp_port,
                    );
                    app.shell.connect_active_output = Some(tup.clone());
                    app.shell.connect_linked_peer = Some(tup);
                    app.shell.connect_selected_peer = Some(peer.device_id.clone());
                    if mirror.state.has_session && !mirror.state.title.is_empty() {
                        app.shell
                            .connect_peer_states
                            .insert(peer.device_id.clone(), (mirror.state, mirror.received_at));
                    }
                    app.has_session = true;
                    app.shell.intro = None;
                    app.page = Now;
                    app.from_page = Home;
                    app.shell.connect.fetch_peer_library(peer);
                }
                let host = android_audio_host();
                host.supervisor_started.call_once(|| {
                    app.spawn_media_supervisor(ctx.clone());
                });
                crate::android_bt::set_native_ready(true);
            }
            #[cfg(not(target_os = "android"))]
            {
                #[cfg(windows)]
                if let (Some(bridge), Some(hwnd)) = (app.shell.win_media.as_mut(), hwnd) {
                    bridge.attach_taskbar(hwnd);
                }
                app.sync_bg_deck();
                app.spawn_media_supervisor(ctx.clone());
            }
            app.scan(false);
        } else {
            app.shell.ready = true;
            app.shell.menu = Lyrics;
            app.entered();
        }
        let args: Vec<_> = std::env::args_os()
            .skip(1)
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .collect();
        if !args.is_empty() {
            app.import(args);
        }
        app
    }
    fn save(&mut self) {
        if std::env::var_os("WM_PREVIEW").is_some() {
            return;
        }
        // Always capture the live hardware playback position before writing settings.json.
        if let Ok(guard) = self.player.lock() {
            if let Some(p) = guard.as_ref() {
                if let Ok(m) = p.meter.lock() {
                    if !m.ended && m.error.is_none() && m.seconds.is_finite() {
                        self.position = m.seconds;
                    }
                }
            }
        }
        let shuffled = self.q["shuffled"] == true;
        let repeat = self.q["repeat"].as_u64().unwrap_or(0).min(2) as u8;
        self.lib.settings = json!({"id":self.id,"eq":self.opts.equalize,"strict":self.opts.strict || self.allow_session,"bands":self.opts.bands,"repeat":repeat});
        self.lib.settings["last_played"] = encode_last_played(
            self.has_session && self.shell.connect_incoming_stream.is_none(),
            &self.lib.songs,
            self.id,
            self.position,
            shuffled,
            repeat,
        );
        self.lib.settings["lists"] = json!(self.shell.lists);
        self.lib.settings["crossfade"] = self.shell.fade_secs.into();
        self.lib.settings["ambience"] = self.shell.ambience.enabled.into();
        self.shell.sfx.save(&mut self.lib.settings);
        self.lib.settings["setup"] = self.shell.ready.into();
        self.lib.settings["catalog"] = json!(self.shell.catalog);
        self.lib.settings["folders"] = json!(self.shell.folders);
        self.lib.settings["folder"] = Value::Null;
        self.lib.settings["volume"] = self.volume().into();
        self.lib.settings["ceiling"] = self.shell.ceiling.into();
        self.lib.settings["device"] = self.opts.device.clone().into();
        let legacy_phase = if self.opts.fx.dc_phase_on {
            match self.opts.fx.dc_phase_type {
                crate::dsp::DcPhaseType::ALow | crate::dsp::DcPhaseType::BLow => 1usize,
                crate::dsp::DcPhaseType::AStandard | crate::dsp::DcPhaseType::BStandard => 2,
                crate::dsp::DcPhaseType::AHigh | crate::dsp::DcPhaseType::BHigh => 3,
            }
        } else {
            0
        };
        let legacy_vinyl = if self.opts.fx.vinyl_on {
            self.opts.fx.vinyl_mode.index() + 1
        } else {
            0
        };
        self.lib.settings["fx"] = json!([
            legacy_phase,
            legacy_vinyl,
            self.opts.fx.normalize,
            self.opts.fx.listening
        ]);
        let presets_json: Vec<Value> = self
            .shell
            .saved_presets
            .iter()
            .map(|p| match p {
                Some(s) => s.to_json(),
                None => Value::Null,
            })
            .collect();
        self.lib.settings["sound_adjustment"] = json!({
            "eq_on": self.opts.fx.eq_on,
            "eq_preset": self.shell.eq_preset.index(),
            "custom1": self.shell.eq_custom1,
            "custom2": self.shell.eq_custom2,
            "dsee_ultimate": self.opts.fx.dsee_ultimate,
            "dc_phase_on": self.opts.fx.dc_phase_on,
            "dc_phase_type": self.opts.fx.dc_phase_type.index(),
            "normalize": self.opts.fx.normalize,
            "vinyl_on": self.opts.fx.vinyl_on,
            "vinyl_mode": self.opts.fx.vinyl_mode.index(),
            "clear_audio_plus": self.opts.fx.clear_audio_plus,
            "dsd_remastering": self.opts.fx.dsd_remastering,
            "listening": self.opts.fx.listening,
            "saved_presets": presets_json,
        });
        self.lib.settings["tape_skin"] = self.shell.tape_skin.as_key().into();
        self.lib.settings["tape_vol_keys"] = self.shell.tape_vol_keys.into();
        self.lib.settings["connect_enabled"] = self.shell.connect_enabled.into();
        self.lib.settings["connect_device_id"] = self.shell.connect_device_id.clone().into();
        self.lib.settings["connect_device_name"] = self.shell.connect_device_name.clone().into();
        self.lib.settings["connect_trusted"] = Value::Array(
            self.shell
                .connect_trusted
                .iter()
                .map(crate::connect::TrustedPeer::to_json)
                .collect(),
        );
        #[cfg(windows)]
        {
            self.lib.settings["gamepad_lightbar_sync"] = self.shell.gamepad_lightbar_sync.into();
            self.lib.settings["gamepad_haptics"] = self.shell.gamepad_haptics.into();
        }
        self.lib.save();
    }
    fn empty_song() -> &'static Song {
        static EMPTY: std::sync::OnceLock<Song> = std::sync::OnceLock::new();
        EMPTY.get_or_init(Song::placeholder)
    }
    fn idle_session(&self) -> bool {
        !self.has_session
            && !self.is_playing()
            && self.shell.connect_incoming_stream.is_none()
            && std::env::var_os("WM_PREVIEW").is_none()
    }
    fn song(&self) -> &Song {
        match self.lib.songs.get(self.id) {
            Some(song) => song,
            None => Self::empty_song(),
        }
    }
    fn notice(&mut self, text: impl Into<String>) {
        self.message = text.into();
        self.notice_at = self.time;
        self.until = self.time + 3.0;
    }
    fn goto(&mut self, page: Page) {
        if page == Headphones {
            self.open_sound(2);
            return;
        }
        if page == Effects {
            self.open_sound(1);
            return;
        }
        if page != Info {
            self.shell.info_song = None;
        }
        if page == self.page || (page == Disc && !PC) {
            return;
        }
        if page == Menu {
            self.shell.menu = self.page;
        }
        let tabs = |p| matches!(p, Library | Albums | Artists | Favorites | HiRes);
        if page == Home {
            self.shell.history.clear()
        } else if self.shell.history.last() == Some(&page) {
            self.back();
            return;
        } else if !matches!(self.page, Welcome | Menu | Output) && !(tabs(page) && tabs(self.page))
        {
            self.shell.history.push(self.page);
            if self.shell.history.len() > 24 {
                self.shell.history.remove(0);
            }
        }
        self.change_page(page, false);
    }
    fn load_icon_rgba(&self, name: &str) -> image::RgbaImage {
        let bytes = std::fs::read(self.lib.root.join("ui").join(format!("{name}.png")))
            .unwrap_or_default();
        let mut im = image::load_from_memory(&bytes)
            .unwrap_or_default()
            .into_rgba8();
        // Use Sony's monochrome silhouettes as template icons on the dark surface.
        if name == "a_asc_location_type_icon_home"
            || name == "a_mdr_setup_func_icon_nc_optimizer"
            || name.starts_with("a_sca_shortcut_")
            || name.starts_with("a_sca_eq_preset_")
            || name == "party_mode_toolbar_arrow_back"
        {
            for pixel in im.pixels_mut() {
                pixel.0[..3].fill(255);
            }
        }
        im
    }
    fn icon_tex(&mut self, ctx: &Context, name: &str) -> TextureHandle {
        if let Some(tex) = self.icons.get(name) {
            return tex.clone();
        }
        let im = self.load_icon_rgba(name);
        let tex = ctx.load_texture(
            name,
            ColorImage::from_rgba_unmultiplied(
                [im.width() as usize, im.height() as usize],
                &im,
            ),
            Default::default(),
        );
        self.icons.insert(name.into(), tex.clone());
        tex
    }
    fn icon_blur_tex(&mut self, ctx: &Context, name: &str) -> BlurredTexture {
        if let Some(blur) = self.icon_blurs.get(name) {
            return blur.clone();
        }
        let im = self.load_icon_rgba(name);
        let blur = build_blurred_texture(
            ctx,
            name,
            &im,
            im.width() as usize,
            im.height() as usize,
            0.135,
        );
        self.icon_blurs.insert(name.into(), blur.clone());
        blur
    }
    fn icon(&mut self, c: &Canvas, name: &str, x: f32, y: f32, w: f32, h: f32, col: Color32) {
        let tex = self.icon_tex(c.p.ctx(), name);
        c.sprite(&tex, x, y, w, h, col);
    }
    fn glow_icon(
        &mut self,
        c: &Canvas,
        name: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        col: Color32,
        glow_col: Color32,
        glow: f32,
    ) {
        let tex = self.icon_tex(c.p.ctx(), name);
        if glow > 0.015 {
            let blur = self.icon_blur_tex(c.p.ctx(), name);
            c.glow_sprite_blurred(&tex, &blur, x, y, w, h, col, glow_col, glow);
        } else {
            c.sprite(&tex, x, y, w, h, col);
        }
    }
    fn play_glyph(&mut self, c: &Canvas, x: f32, y: f32, t: f32, k: f32) {
        let p = ease(t) * 18.;
        let frame = p.floor() as usize + 1;
        let mut center = c.clone();
        center.p =
            c.p.with_clip_rect(c.rect(x - 19. * k, y - 15. * k, 38. * k, 30. * k));
        for (idx, alpha) in [(frame, 1. - p.fract()), (frame + 1, p.fract())] {
            if alpha > 0. {
                self.icon(
                    &center,
                    &format!("btn_audio_play_pause_normal_{idx:02}"),
                    x,
                    y,
                    70. * k,
                    70. * k,
                    Color32::from_black_alpha((237. * alpha.sqrt()) as u8),
                );
            }
        }
    }
    fn is_playing(&self) -> bool {
        self.player
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|p| !p.is_paused()))
            .unwrap_or(false)
    }
    fn has_player(&self) -> bool {
        self.player.lock().ok().is_some_and(|g| g.is_some())
    }
    fn stop_player(&mut self) {
        let old = self.player.lock().ok().and_then(|mut g| g.take());
        drop(old);
    }
    fn set_player(&mut self, p: Player) {
        let old = self.player.lock().ok().and_then(|mut g| g.replace(p));
        drop(old);
    }
    fn take_player(&mut self) -> Option<Player> {
        self.player.lock().ok().and_then(|mut g| g.take())
    }
    fn sync_bg_deck(&self) {
        if let Ok(mut deck) = self.shell.bg_deck.lock() {
            if self.shell.connect_incoming_stream.is_none() && self.idle_session() {
                deck.order.clear();
                deck.original.clear();
                deck.tracks.clear();
                deck.live_stream = None;
                deck.saved_position = 0.0;
                deck.live_id = None;
                deck.live_index = None;
                deck.queue_dirty = false;
                return;
            }
            deck.live_stream = self.shell.connect_incoming_stream.as_ref().map(|ls| BgLiveStream {
                track_id: usize::MAX - 1,
                title: ls.title.clone(),
                artist: ls.artist.clone(),
                album: ls.album.clone(),
                format: ls.format.clone(),
                duration: ls.duration_s,
                cover_bytes: ls.cover_bytes.clone(),
                cover_hash: ls.cover_hash.clone(),
                file_name: ls.file_name.clone(),
                file_size: ls.file_size,
                from_id: ls.from_id.clone(),
                from_name: ls.from_name.clone(),
            });
            let order: Vec<usize> = self.q["order"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_u64().map(|x| x as usize))
                .collect();
            let original: Vec<usize> = self.q["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_u64().map(|x| x as usize))
                .collect();
            deck.index = self.q["index"].as_u64().unwrap_or(0) as usize;
            deck.preload_index = deck.index;
            if let Some(ref sq) = self.shell.connect_shared_queue {
                deck.repeat = sq.repeat;
                deck.shuffled = sq.shuffled;
            } else {
                deck.repeat = self.q["repeat"].as_u64().unwrap_or(0) as u8;
                deck.shuffled = self.q["shuffled"] == true;
            }
            deck.saved_position = self.position;
            let mut opts = self.opts.clone();
            opts.iem_limited = self.shell.ceiling < 120;
            deck.saved_opts = opts;
            deck.live_id = None;
            deck.live_index = None;
            deck.queue_dirty = false;
            deck.tracks.clear();
            for &tid in order.iter().chain(original.iter()) {
                if deck.tracks.contains_key(&tid) {
                    continue;
                }
                if let Some(s) = self.lib.songs.get(tid) {
                    deck.tracks.insert(
                        tid,
                        BgTrackInfo {
                            id: tid,
                            path: s.path.clone(),
                            bits: s.bits(),
                            title: s.text("title").to_owned(),
                            artist: s.text("artist").to_owned(),
                            album: s.text("album").to_owned(),
                            format: s.label().to_owned(),
                            duration: s.duration(),
                            cover_path: s.cover.clone(),
                        },
                    );
                }
            }
            deck.order = order;
            deck.original = original;
        }
    }
    #[allow(clippy::too_many_arguments, unused_variables)]
    fn push_os_media_info(
        info: &BgTrackInfo,
        playing: bool,
        pos_s: f64,
        shuffled: bool,
        repeat: u8,
        is_remote: bool,
        connect_keep_alive: bool,
        #[cfg(target_os = "android")] new_cover: bool,
        #[cfg(target_os = "android")] art_override: Option<&[u8]>,
        #[cfg(windows)] win_tx: Option<&crate::win_media::MediaSender>,
    ) {
        #[cfg(windows)]
        if let Some(tx) = win_tx {
            tx.send(crate::win_media::MediaMeta {
                title: info.title.clone(),
                artist: info.artist.clone(),
                album: info.album.clone(),
                playing,
                position_s: pos_s,
                duration_s: info.duration,
                art_path: info.cover_path.clone(),
                shuffled,
                repeat,
            });
        }
        #[cfg(target_os = "android")]
        {
            // A missing cover on a new song clears the cache. A position-only update
            // leaves it alone and never copies a bitmap across JNI.
            let disk_art = (new_cover && art_override.is_none() && !info.cover_path.as_os_str().is_empty())
                .then(|| std::fs::read(&info.cover_path).ok())
                .flatten();
            let final_art = if new_cover {
                art_override.or(disk_art.as_deref())
            } else {
                None
            };
            crate::android_bt::update_media_notification(
                info.id as i64,
                &info.title,
                &info.artist,
                &info.album,
                &info.format,
                playing,
                (pos_s * 1000.0).round() as i64,
                (info.duration * 1000.0).round() as i64,
                final_art,
                new_cover,
                shuffled,
                repeat,
                is_remote,
                connect_keep_alive,
            );
        }
        #[cfg(not(any(windows, target_os = "android")))]
        let _ = (info, playing, pos_s, shuffled, repeat, is_remote, connect_keep_alive);
    }

    fn build_player_from_deck(
        info: &BgTrackInfo,
        start_sec: f64,
        mut play_opts: Options,
        deck: std::sync::Arc<std::sync::Mutex<BackgroundDeck>>,
        #[cfg(windows)] win_tx: Option<crate::win_media::MediaSender>,
    ) -> Player {
        play_opts.track_id = info.id;
        let my_gen = deck.lock().map(|mut d| d.bump_generation()).unwrap_or(1);
        let deck_adv = deck.clone();
        play_opts.auto_advance = Some(std::sync::Arc::new(move || {
            let mut d = deck_adv.lock().ok()?;
            let next = d.preload_next_for_gen(my_gen)?;
            Some(crate::playback::NextTrack::file(next.id, next.path, next.bits))
        }));
        // The supervisor is the sole OS publisher. Decoder callbacks only commit
        // their generation's state and wake it, never do artwork I/O or call JNI.
        let notify = move || {
            #[cfg(windows)]
            if let Some(tx) = &win_tx {
                tx.wake();
            }
            #[cfg(target_os = "android")]
            {
                let wake = &android_audio_host().media_wake;
                if let Ok(mut seq) = wake.0.lock() {
                    *seq = seq.wrapping_add(1);
                    wake.1.notify_one();
                }
            }
        };
        let deck_live = deck.clone();
        let live_notify = notify.clone();
        play_opts.on_track_live = Some(std::sync::Arc::new(move |new_id| {
            let committed = deck_live.lock().ok()
                .and_then(|mut d| d.commit_track_live_for_gen(my_gen, new_id));
            if committed.is_some() {
                live_notify();
            }
        }));
        play_opts.on_pause_changed = Some(std::sync::Arc::new(move |_, cur_sec| {
            {
                let Ok(mut d) = deck.lock() else { return };
                if d.active_gen != my_gen {
                    return;
                }
                d.saved_position = cur_sec;
            }
            notify();
        }));
        Player::play(info.path.clone(), start_sec, info.bits, play_opts)
    }
}

// Transport decisions are independent of the audio backend. Reduce an entire
// burst in order, then touch the output device only once for its final target.
mod media_transport {
    use super::BackgroundDeck;

    #[derive(Clone, Copy, Debug)]
    #[allow(dead_code)]
    pub(super) enum BgCmd {
        Play, Pause, Toggle, Next, Prev, SeekMs(i64),
        ToggleShuffle, SetShuffle(bool), CycleRepeat, SetRepeat(u8),
    }

    #[derive(Debug)]
    pub(super) struct Target {
        pub playing: bool,
        pub seconds: f64,
        pub reposition: bool,
    }

    pub(super) fn resolve(
        d: &mut BackgroundDeck,
        playing: bool,
        seconds: f64,
        commands: &[BgCmd],
    ) -> Target {
        use BgCmd::*;
        let mut target = Target { playing, seconds, reposition: false };
        for &cmd in commands {
            match cmd {
                Play => target.playing = true,
                Pause => target.playing = false,
                Toggle => target.playing = !target.playing,
                Next | Prev => {
                    let changed = match cmd {
                        Next => d.step_next(false).is_some(),
                        _ => d.step_prev(target.seconds).is_some(),
                    };
                    if changed {
                        target.seconds = 0.0;
                        target.reposition = true;
                    }
                }
                SeekMs(ms) => {
                    if let Some(track) = d.current_id().and_then(|id| d.tracks.get(&id)) {
                        target.seconds = (ms as f64 / 1000.0).clamp(0.0, track.duration.max(0.0));
                        target.reposition = true;
                        d.queue_dirty = true;
                    }
                }
                ToggleShuffle => d.toggle_shuffle(),
                SetShuffle(v) => d.set_shuffle(v),
                CycleRepeat => d.cycle_repeat(),
                SetRepeat(m) => d.set_repeat(m),
            }
        }
        d.saved_position = target.seconds;
        target
    }

    #[cfg(test)]
    mod tests {
        use super::{resolve, BackgroundDeck, BgCmd::*};
        use crate::app::BgTrackInfo;

        fn deck() -> BackgroundDeck {
            let mut deck = BackgroundDeck::default();
            deck.order = vec![0, 1, 2];
            deck.original = deck.order.clone();
            for id in 0..3 {
                deck.tracks.insert(id, BgTrackInfo {
                    id, path: format!("{id}.flac").into(), bits: 24,
                    title: id.to_string(), artist: String::new(), album: String::new(),
                    format: "FLAC".into(), duration: 120.0, cover_path: Default::default(),
                });
            }
            deck
        }

        #[test]
        fn paused_seek_survives_resume_and_clamps() {
            let mut d = deck();
            let seek = resolve(&mut d, false, 20.0, &[SeekMs(90_000)]);
            assert!(!seek.playing && seek.reposition && d.queue_dirty);
            let saved = d.saved_position;
            let resume = resolve(&mut d, false, saved, &[Play]);
            assert!(resume.playing && !resume.reposition);
            assert_eq!(resume.seconds, 90.0);
            assert_eq!(resolve(&mut d, false, 0.0, &[SeekMs(-1)]).seconds, 0.0);
            assert_eq!(resolve(&mut d, false, 0.0, &[SeekMs(i64::MAX)]).seconds, 120.0);
        }

        #[test]
        fn paused_skips_and_previous_threshold() {
            let mut d = deck();
            let next = resolve(&mut d, false, 41.0, &[Next]);
            assert!(!next.playing && next.reposition);
            assert_eq!(d.current_id(), Some(1));
            assert!(!resolve(&mut d, false, 3.01, &[Prev]).playing);
            assert_eq!(d.current_id(), Some(1));
            assert!(!resolve(&mut d, false, 3.0, &[Prev]).playing);
            assert_eq!(d.current_id(), Some(0));
        }

        #[test]
        fn rapid_commands_use_the_preceding_target_and_preserve_modes() {
            let mut d = deck();
            let old_gen = d.bump_generation();
            let t = resolve(&mut d, true, 50.0, &[
                Pause, Next, Next, Prev, SeekMs(12500), ToggleShuffle, CycleRepeat,
                Toggle, Toggle, SetRepeat(2), Pause,
            ]);
            assert_eq!((d.current_id(), d.shuffled, d.repeat), (Some(1), true, 2));
            assert_eq!(t.seconds, 12.5);
            assert!(!t.playing && t.reposition);
            d.bump_generation();
            assert!(d.commit_track_live_for_gen(old_gen, 2).is_none());
            assert_eq!(d.saved_position, 12.5);
            let warm = resolve(&mut d, true, 7.0, &[Pause, Play, Toggle, Toggle]);
            assert!(warm.playing && !warm.reposition);
        }
    }
}

impl App {
    fn spawn_media_supervisor(&self, ctx: Context) {
        use media_transport::BgCmd;
        use std::time::Instant;
        let wake = self.shell.media_wake.clone();
        let deck = self.shell.bg_deck.clone();
        let player_slot = self.player.clone();
        let connect = self.shell.connect.clone();
        #[cfg(target_os = "android")]
        let ui_ctx = android_audio_host().ui_ctx.clone();
        #[cfg(target_os = "android")]
        let _ = ctx;
        #[cfg(windows)]
        let win_rx = self.shell.win_media.as_ref().map(|b| b.clone_receiver());
        #[cfg(windows)]
        let win_tx = self.shell.win_media.as_ref().map(|b| b.clone_sender());

        let _ = std::thread::Builder::new()
            .name("wm-media-supervisor".into())
            .spawn(move || {
                let mut seen_seq = None;
                let mut last: Option<(BgTrackInfo, bool, f64, bool, u8, bool, bool, String, Instant)> =
                    None;
                let mut last_bg_connect_push = Instant::now() - Duration::from_secs(1);
                loop {
                    let signaled = {
                        let Ok(guard) = wake.0.lock() else { break };
                        let (g, _) = wake.1.wait_timeout_while(
                            guard, Duration::from_millis(250), |seq| Some(*seq) == seen_seq,
                        ).unwrap_or_else(|e| e.into_inner());
                        let changed = seen_seq != Some(*g);
                        seen_seq = Some(*g);
                        changed
                    };
                    #[cfg(target_os = "android")]
                    let ui_bg = crate::android_bt::ui_is_backgrounded();
                    #[cfg(not(target_os = "android"))]
                    let ui_bg = false;
                    connect.set_ui_backgrounded(ui_bg);

                    let mut batch: Vec<BgCmd> = Vec::new();
                    #[cfg(windows)]
                    if let Some(rx_arc) = &win_rx {
                        if let Ok(rx) = rx_arc.lock() {
                            while let Ok(c) = rx.try_recv() {
                                batch.push(match c {
                                    crate::win_media::MediaCommand::Play => BgCmd::Play,
                                    crate::win_media::MediaCommand::Pause
                                    | crate::win_media::MediaCommand::Stop => BgCmd::Pause,
                                    crate::win_media::MediaCommand::Toggle => BgCmd::Toggle,
                                    crate::win_media::MediaCommand::Next => BgCmd::Next,
                                    crate::win_media::MediaCommand::Prev => BgCmd::Prev,
                                    crate::win_media::MediaCommand::SetShuffle(v) => {
                                        BgCmd::SetShuffle(v)
                                    }
                                    crate::win_media::MediaCommand::SetRepeat(m) => {
                                        BgCmd::SetRepeat(m)
                                    }
                                    crate::win_media::MediaCommand::SeekMs(ms) => {
                                        BgCmd::SeekMs(ms)
                                    }
                                });
                            }
                        }
                    }
                    #[cfg(target_os = "android")]
                    while let Some(raw) = crate::android_bt::poll_media_command() {
                        match raw.as_str() {
                            "play" => batch.push(BgCmd::Play),
                            "pause" | "stop" => batch.push(BgCmd::Pause),
                            "toggle" => batch.push(BgCmd::Toggle),
                            "next" => batch.push(BgCmd::Next),
                            "prev" => batch.push(BgCmd::Prev),
                            "shuffle" => batch.push(BgCmd::ToggleShuffle),
                            "repeat" => batch.push(BgCmd::CycleRepeat),
                            other => {
                                if let Some(ms_str) = other.strip_prefix("seek:") {
                                    if let Ok(ms) = ms_str.parse::<i64>() {
                                        batch.push(BgCmd::SeekMs(ms));
                                    }
                                }
                            }
                        }
                    }

                    // 1) Drain incoming background Connect commands when UI is withdrawn/locked!
                    let mut bg_jump_track: Option<BgTrackInfo> = None;
                    let mut bg_handoff_to: Option<(crate::connect::DiscoveredPeer, crate::connect::RemotePlaybackState)> = None;
                    let mut bg_stop_local = false;
                    let bg_cmds = connect.drain_bg_remote_cmds();
                    for incoming in bg_cmds {
                        use crate::connect::RemoteCmd;
                        match incoming.cmd {
                            RemoteCmd::Play => batch.push(BgCmd::Play),
                            RemoteCmd::Pause => batch.push(BgCmd::Pause),
                            RemoteCmd::Toggle => batch.push(BgCmd::Toggle),
                            RemoteCmd::Next => batch.push(BgCmd::Next),
                            RemoteCmd::Prev => batch.push(BgCmd::Prev),
                            RemoteCmd::Seek { position_s } => {
                                batch.push(BgCmd::SeekMs((position_s.max(0.0) * 1000.0).round() as i64));
                            }
                            RemoteCmd::ToggleShuffle => batch.push(BgCmd::ToggleShuffle),
                            RemoteCmd::CycleRepeat => batch.push(BgCmd::CycleRepeat),
                            RemoteCmd::SetVolume { volume } => {
                                if let Ok(mut d) = deck.lock() {
                                    let cap = d.saved_opts.volume.as_ref().map(|_| 120u8).unwrap_or(120);
                                    let clamped = volume.min(cap);
                                    if let Some(ref vol) = d.saved_opts.volume {
                                        vol.store(clamped, Ordering::Relaxed);
                                    }
                                    d.bg_volume_dirty = Some(clamped);
                                }
                            }
                            RemoteCmd::PlayTrack { id } => {
                                if let Ok(mut d) = deck.lock() {
                                    bg_jump_track = d.select_track_id(id);
                                }
                            }
                            RemoteCmd::PlayQueueIndex { queue_index } => {
                                if let Ok(mut d) = deck.lock() {
                                    bg_jump_track = d.select_queue_index(queue_index);
                                }
                            }
                            RemoteCmd::StopCast => {
                                bg_stop_local = true;
                            }
                            RemoteCmd::HandoffToCaller { state } => {
                                bg_stop_local = true;
                                bg_handoff_to = Some((
                                    crate::connect::DiscoveredPeer {
                                        device_id: incoming.from_id,
                                        name: incoming.from_name,
                                        os: String::new(),
                                        app_version: connect.app_version().to_owned(),
                                        ip: incoming.from_ip,
                                        tcp_port: incoming.from_port,
                                        playing: state.playing,
                                        title: state.title.clone(),
                                        artist: state.artist.clone(),
                                        trusted: true,
                                        last_seen: Instant::now(),
                                        manual: true,
                                    },
                                    state,
                                ));
                            }
                            _ => {}
                        }
                    }

                    if bg_stop_local {
                        let retired = {
                            let Ok(mut slot) = player_slot.lock() else { break };
                            if let Ok(mut d) = deck.lock() {
                                d.bump_generation();
                            }
                            slot.take()
                        };
                        drop(retired);
                        if let Some((caller, state)) = bg_handoff_to {
                            connect.set_remote_mirror_state(Some(caller.clone()), Some(state));
                            connect.set_active_peer(Some(caller));
                        }
                    } else if let Some(jump_info) = bg_jump_track {
                        let (retired, opts, generation) = {
                            let Ok(mut slot) = player_slot.lock() else { break };
                            let Ok(mut d) = deck.lock() else { break };
                            let gen = d.bump_generation();
                            let mut opts = d.saved_opts.clone();
                            opts.fade_from = None;
                            (slot.take(), opts, gen)
                        };
                        drop(retired);
                        let Ok(mut slot) = player_slot.lock() else { break };
                        let still_cur = deck.lock().is_ok_and(|d| d.active_gen == generation);
                        if slot.is_none() && still_cur {
                            *slot = Some(Self::build_player_from_deck(
                                &jump_info, 0.0, opts, deck.clone(),
                                #[cfg(windows)]
                                win_tx.clone(),
                            ));
                        }
                    }

                    // 2) Check if we are in Remote Controller Mode (active remote Walkman peer)!
                    let mirror = connect.remote_mirror_snapshot();
                    if let Some(ref peer) = mirror.active_peer {
                        // Route ALL Windows Taskbar/SMTC and Android Notification commands straight
                        // to the remote Walkman with instant optimistic feedback!
                        if !batch.is_empty() {
                            use crate::connect::RemoteCmd;
                            let mut cur_shuf = mirror.state.shuffled;
                            let mut cur_rep = mirror.state.repeat;
                            let mut cur_playing = mirror.state.playing;
                            let dur = mirror.state.duration_s.max(0.0);
                            for cmd in &batch {
                                match *cmd {
                                    BgCmd::Play => {
                                        cur_playing = true;
                                        connect.apply_optimistic_remote_mirror(|s| s.playing = true);
                                        connect.send_session_cmd(RemoteCmd::Play);
                                    }
                                    BgCmd::Pause => {
                                        cur_playing = false;
                                        connect.apply_optimistic_remote_mirror(|s| s.playing = false);
                                        connect.send_session_cmd(RemoteCmd::Pause);
                                    }
                                    BgCmd::Toggle => {
                                        cur_playing = !cur_playing;
                                        let next = cur_playing;
                                        connect.apply_optimistic_remote_mirror(|s| s.playing = next);
                                        connect.send_session_cmd(RemoteCmd::Toggle);
                                    }
                                    BgCmd::Next => {
                                        connect.send_session_cmd(RemoteCmd::Next);
                                    }
                                    BgCmd::Prev => {
                                        connect.send_session_cmd(RemoteCmd::Prev);
                                    }
                                    BgCmd::SeekMs(ms) => {
                                        let pos_s = (ms.max(0) as f64 / 1000.0).clamp(0.0, dur);
                                        connect.apply_optimistic_remote_mirror(|s| s.position_s = pos_s);
                                        connect.send_session_cmd(RemoteCmd::Seek { position_s: pos_s });
                                    }
                                    BgCmd::ToggleShuffle => {
                                        cur_shuf = !cur_shuf;
                                        let v = cur_shuf;
                                        connect.apply_optimistic_remote_mirror(|s| s.shuffled = v);
                                        connect.send_session_cmd(RemoteCmd::ToggleShuffle);
                                    }
                                    BgCmd::SetShuffle(want) => {
                                        if cur_shuf != want {
                                            cur_shuf = want;
                                            connect.apply_optimistic_remote_mirror(|s| s.shuffled = want);
                                            connect.send_session_cmd(RemoteCmd::ToggleShuffle);
                                        }
                                    }
                                    BgCmd::CycleRepeat => {
                                        cur_rep = (cur_rep + 1) % 3;
                                        let r = cur_rep;
                                        connect.apply_optimistic_remote_mirror(|s| s.repeat = r);
                                        connect.send_session_cmd(RemoteCmd::CycleRepeat);
                                    }
                                    BgCmd::SetRepeat(want) => {
                                        let w = want.min(2);
                                        while cur_rep != w {
                                            cur_rep = (cur_rep + 1) % 3;
                                            connect.send_session_cmd(RemoteCmd::CycleRepeat);
                                        }
                                        connect.apply_optimistic_remote_mirror(|s| s.repeat = w);
                                    }
                                }
                            }
                        }

                        // Publish active remote Walkman's live metadata, cover, & timeline to BOTH
                        // Windows SMTC/Taskbar and Android MediaSession/Notification/Widgets!
                        let m = connect.remote_mirror_snapshot();
                        let st = &m.state;
                        if !st.title.is_empty() || m.linked {
                            let elapsed = if st.playing {
                                m.received_at.elapsed().as_secs_f64().clamp(0.0, 2.5)
                            } else {
                                0.0
                            };
                            let pos = if st.duration_s > 0.0 {
                                (st.position_s + elapsed).clamp(0.0, st.duration_s)
                            } else {
                                (st.position_s + elapsed).max(0.0)
                            };
                            let fmt = if st.format.is_empty() {
                                format!("On {}", peer.name)
                            } else {
                                format!("On {}  ·  {}", peer.name, st.format)
                            };
                            let remote_info = BgTrackInfo {
                                id: 0x7FFF_0000usize.wrapping_add(
                                    st.title.bytes().fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize))
                                        ^ st.artist.bytes().fold(0usize, |a, b| a.wrapping_mul(17).wrapping_add(b as usize)),
                                ),
                                path: PathBuf::new(),
                                bits: 24,
                                title: if st.title.is_empty() {
                                    peer.name.clone()
                                } else {
                                    st.title.clone()
                                },
                                artist: st.artist.clone(),
                                album: st.album.clone(),
                                format: fmt,
                                duration: st.duration_s,
                                cover_path: if m.cover_cache_path.is_file() && !m.cover_hash.is_empty() {
                                    m.cover_cache_path.clone()
                                } else {
                                    PathBuf::new()
                                },
                            };
                            let now = Instant::now();
                            let new_cover = last.as_ref().is_none_or(|(old, _, _, _, _, was_rem, _, old_hash, _)| {
                                !*was_rem || old.id != remote_info.id || *old_hash != m.cover_hash
                            });
                            let changed = new_cover
                                || last.as_ref().is_none_or(|(old, was, _, shuf, rep, was_rem, was_ka, _, _)| {
                                    !*was_rem
                                        || !*was_ka
                                        || *was != st.playing
                                        || *shuf != st.shuffled
                                        || *rep != st.repeat
                                        || old.title != remote_info.title
                                        || old.artist != remote_info.artist
                                        || old.format != remote_info.format
                                        || (old.duration - remote_info.duration).abs() > 0.5
                                });
                            let refresh = last.as_ref().is_some_and(|(_, _, sec, _, _, _, _, _, at)| {
                                let age = now.duration_since(*at).as_secs_f64();
                                if st.playing {
                                    age >= 5.0 || (pos - sec - age).abs() > 0.6
                                } else {
                                    (pos - sec).abs() >= 0.05
                                }
                            });
                            if signaled || !batch.is_empty() || changed || refresh {
                                Self::push_os_media_info(
                                    &remote_info,
                                    st.playing,
                                    pos,
                                    st.shuffled,
                                    st.repeat,
                                    true,
                                    true,
                                    #[cfg(target_os = "android")]
                                    new_cover,
                                    #[cfg(target_os = "android")]
                                    m.cover_bytes.as_deref(),
                                    #[cfg(windows)]
                                    win_tx.as_ref(),
                                );
                                last = Some((
                                    remote_info,
                                    st.playing,
                                    pos,
                                    st.shuffled,
                                    st.repeat,
                                    true,
                                    true,
                                    m.cover_hash,
                                    now,
                                ));
                            }
                        }
                        if !batch.is_empty() {
                            #[cfg(target_os = "android")]
                            if let Ok(g) = ui_ctx.lock() {
                                if let Some(c) = g.as_ref() {
                                    c.request_repaint();
                                }
                            }
                            #[cfg(not(target_os = "android"))]
                            ctx.request_repaint();
                        }
                        continue;
                    }

                    // 3) Local playback path — check active zero-storage LAN stream FIRST so
                    //    notifications & background Connect sync NEVER revert to a stale local track!
                    let live_stream_snap = deck.lock().ok().and_then(|d| d.live_stream.clone());
                    if let Some(ls) = live_stream_snap {
                        if !batch.is_empty() {
                            if let Ok(slot) = player_slot.lock() {
                                if let Some(p) = slot.as_ref() {
                                    for cmd in &batch {
                                        match *cmd {
                                            BgCmd::Play => p.set_paused(false),
                                            BgCmd::Pause => p.set_paused(true),
                                            BgCmd::Toggle => p.set_paused(!p.is_paused()),
                                            BgCmd::SeekMs(ms) => {
                                                let s = (ms.max(0) as f64 / 1000.0)
                                                    .clamp(0.0, ls.duration.max(0.0));
                                                p.seek_in_place(s);
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                            }
                        }
                        let (playing, pos, terminal, shuffled, repeat, vol_now) = {
                            let Ok(slot) = player_slot.lock() else { break };
                            let Ok(d) = deck.lock() else { break };
                            let (playing, pos, terminal) = slot
                                .as_ref()
                                .and_then(|p| p.meter.lock().ok())
                                .map(|m| {
                                    let done = m.ended || m.error.is_some();
                                    let sec = if m.track_id == Some(ls.track_id) {
                                        m.seconds
                                    } else {
                                        d.saved_position
                                    };
                                    (!done && !m.paused, sec, done)
                                })
                                .unwrap_or((false, d.saved_position, false));
                            let vol = d
                                .saved_opts
                                .volume
                                .as_ref()
                                .map(|v| v.load(Ordering::Relaxed))
                                .unwrap_or(120);
                            (playing, pos, terminal, d.shuffled, d.repeat, vol)
                        };
                        let pos = pos.clamp(0.0, ls.duration.max(0.0));
                        let now = Instant::now();
                        let keep_alive = mirror.linked || true;

                        if ui_bg
                            && (last_bg_connect_push.elapsed() >= Duration::from_millis(240)
                                || !batch.is_empty())
                        {
                            last_bg_connect_push = now;
                            let st = crate::connect::RemotePlaybackState {
                                has_session: true,
                                playing,
                                title: ls.title.clone(),
                                artist: ls.artist.clone(),
                                album: ls.album.clone(),
                                format: ls.format.clone(),
                                position_s: pos,
                                duration_s: ls.duration,
                                volume: vol_now,
                                ceiling: 120,
                                shuffled,
                                repeat,
                                cover_hash: ls.cover_hash.clone(),
                                track_file_name: ls.file_name.clone(),
                                track_file_size: ls.file_size,
                                cast_from_device_id: Some(ls.from_id.clone()),
                                cast_from_name: Some(ls.from_name.clone()),
                                cast_is_cached_only: true,
                                queue_rev: connect.local_queue_rev(),
                                library_rev: connect.local_library_rev(),
                                ..Default::default()
                            };
                            connect.update_local_state(st, PathBuf::new(), PathBuf::new());
                        }

                        #[cfg(windows)]
                        let win_art_path = {
                            if let Some(ref bytes) = ls.cover_bytes {
                                if !mirror.cover_cache_path.as_os_str().is_empty()
                                    && last.as_ref().is_none_or(|(_, _, _, _, _, _, _, h, _)| *h != ls.cover_hash)
                                {
                                    if let Some(parent) = mirror.cover_cache_path.parent() {
                                        let _ = std::fs::create_dir_all(parent);
                                    }
                                    let _ = std::fs::write(&mirror.cover_cache_path, bytes);
                                }
                                mirror.cover_cache_path.clone()
                            } else {
                                PathBuf::new()
                            }
                        };
                        #[cfg(not(windows))]
                        let win_art_path = PathBuf::new();

                        let stream_info = BgTrackInfo {
                            id: ls.track_id,
                            path: PathBuf::new(),
                            bits: 24,
                            title: ls.title.clone(),
                            artist: ls.artist.clone(),
                            album: ls.album.clone(),
                            format: ls.format.clone(),
                            duration: ls.duration,
                            cover_path: win_art_path,
                        };
                        let new_cover = last.as_ref().is_none_or(|(old, _, _, _, _, was_rem, _, old_hash, _)| {
                            *was_rem || old.id != stream_info.id || old.title != stream_info.title || *old_hash != ls.cover_hash
                        });
                        let changed = new_cover
                            || last.as_ref().is_none_or(|(old, was, _, shuf, rep, was_rem, was_ka, _, _)| {
                                *was_rem
                                    || *was_ka != keep_alive
                                    || *was != playing
                                    || *shuf != shuffled
                                    || *rep != repeat
                                    || old.title != stream_info.title
                                    || old.artist != stream_info.artist
                                    || old.format != stream_info.format
                                    || (old.duration - stream_info.duration).abs() > 0.5
                            });
                        let refresh = last.as_ref().is_some_and(|(_, _, sec, _, _, _, _, _, at)| {
                            let age = now.duration_since(*at).as_secs_f64();
                            if playing {
                                age >= 5.0 || (pos - sec - age).abs() > 0.4
                            } else {
                                (pos - sec).abs() >= 0.001
                            }
                        });
                        if signaled || !batch.is_empty() || changed || refresh {
                            Self::push_os_media_info(
                                &stream_info,
                                playing,
                                pos,
                                shuffled,
                                repeat,
                                false,
                                keep_alive,
                                #[cfg(target_os = "android")]
                                new_cover,
                                #[cfg(target_os = "android")]
                                ls.cover_bytes.as_deref(),
                                #[cfg(windows)]
                                win_tx.as_ref(),
                            );
                            last = Some((
                                stream_info,
                                playing,
                                pos,
                                shuffled,
                                repeat,
                                false,
                                keep_alive,
                                ls.cover_hash,
                                now,
                            ));
                        }
                        if !batch.is_empty() || changed || (terminal && refresh) {
                            #[cfg(target_os = "android")]
                            if let Ok(g) = ui_ctx.lock() {
                                if let Some(c) = g.as_ref() {
                                    c.request_repaint();
                                }
                            }
                            #[cfg(not(target_os = "android"))]
                            ctx.request_repaint();
                        }
                        continue;
                    }

                    // 4) Local file playback path (foreground or backgrounded/locked)
                    if !batch.is_empty() {
                        let (retired, restart) = {
                            let Ok(mut slot) = player_slot.lock() else { break };
                            let Ok(mut d) = deck.lock() else { break };
                            if d.current_id().is_none() {
                                continue;
                            }
                            let (playing, pos, finished) = slot.as_ref()
                                .and_then(|p| p.meter.lock().ok())
                                .map(|m| {
                                    let done = m.ended || m.error.is_some();
                                    (!done && !m.paused, if done { 0.0 } else { m.seconds }, done)
                                })
                                .unwrap_or((false, d.saved_position, false));
                            let target = media_transport::resolve(&mut d, playing, pos, &batch);
                            // Jump unpauses all audio backends. Retire the old decoder for
                            // a new target, even if it is still warm, and invalidate any
                            // outstanding preload. A plain pause/resume keeps the decoder.
                            let retired = if target.reposition || finished {
                                d.bump_generation();
                                slot.take()
                            } else {
                                None
                            };
                            let restart = if let Some(p) = slot.as_ref() {
                                if target.playing != playing {
                                    p.set_paused(!target.playing);
                                }
                                None
                            } else if target.playing {
                                d.current_info().map(|info| {
                                    let mut opts = d.saved_opts.clone();
                                    opts.fade_from = None;
                                    (info, target.seconds, opts, d.active_gen)
                                })
                            } else {
                                None
                            };
                            (retired, restart)
                        };
                        // Drop joins a worker which may itself be waiting for the deck.
                        drop(retired);
                        if let Some((info, pos, opts, generation)) = restart {
                            let Ok(mut slot) = player_slot.lock() else { break };
                            let still_current = deck.lock().is_ok_and(|d| {
                                d.active_gen == generation && d.current_id() == Some(info.id)
                            });
                            if slot.is_none() && still_current {
                                *slot = Some(Self::build_player_from_deck(
                                    &info, pos.clamp(0.0, info.duration.max(0.0)), opts, deck.clone(),
                                    #[cfg(windows)]
                                    win_tx.clone(),
                                ));
                            }
                        }
                    }

                    // A late UI frame must never overwrite a background seek with
                    // its previous position. Sample the shared deck and actual meter
                    // together, then release both before calling platform code.
                    let (info, playing, pos, shuffled, repeat, terminal, vol_now) = {
                        let Ok(slot) = player_slot.lock() else { break };
                        let Ok(d) = deck.lock() else { break };
                        let Some(info) = d.current_info() else { continue };
                        let (playing, pos, terminal) = slot.as_ref()
                            .and_then(|p| p.meter.lock().ok())
                            .map(|m| {
                                let done = m.ended || m.error.is_some();
                                let sec = if m.track_id == Some(info.id) { m.seconds } else { d.saved_position };
                                (!done && !m.paused, sec, done)
                            })
                            .unwrap_or((false, d.saved_position, false));
                        let vol = d
                            .saved_opts
                            .volume
                            .as_ref()
                            .map(|v| v.load(Ordering::Relaxed))
                            .unwrap_or(120);
                        (info, playing, pos, d.shuffled, d.repeat, terminal, vol)
                    };
                    let pos = pos.clamp(0.0, info.duration.max(0.0));
                    let now = Instant::now();
                    let keep_alive = mirror.linked;

                    // While Android UI is backgrounded/locked, keep ConnectHost's local playback
                    // snapshot fresh (~250 ms) so PC stays 100% live-synced even with screen off!
                    if ui_bg && (last_bg_connect_push.elapsed() >= Duration::from_millis(240) || !batch.is_empty()) {
                        last_bg_connect_push = now;
                        let fname = info
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let chash = if info.cover_path.is_file() {
                            format!(
                                "{}-{}",
                                info.id,
                                info.cover_path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
                            )
                        } else {
                            String::new()
                        };
                        let st = crate::connect::RemotePlaybackState {
                            has_session: true,
                            playing,
                            title: info.title.clone(),
                            artist: info.artist.clone(),
                            album: info.album.clone(),
                            format: info.format.clone(),
                            position_s: pos,
                            duration_s: info.duration,
                            volume: vol_now,
                            ceiling: 120,
                            shuffled,
                            repeat,
                            cover_hash: chash,
                            track_file_name: fname,
                            track_file_size: std::fs::metadata(&info.path).map(|m| m.len()).unwrap_or(0),
                            queue_rev: connect.local_queue_rev(),
                            library_rev: connect.local_library_rev(),
                            ..Default::default()
                        };
                        connect.update_local_state(st, info.cover_path.clone(), PathBuf::new());
                    }

                    let new_cover = last.as_ref().is_none_or(|(old, _, _, _, _, was_rem, ..)| {
                        *was_rem || old.id != info.id || old.path != info.path || old.cover_path != info.cover_path
                    });
                    let changed = new_cover || last.as_ref().is_none_or(|(old, was, _, shuf, rep, was_rem, was_ka, ..)| {
                        *was_rem || *was_ka != keep_alive || *was != playing || *shuf != shuffled || *rep != repeat ||
                        old.title != info.title || old.artist != info.artist ||
                        old.album != info.album || old.duration != info.duration || old.format != info.format
                    });
                    let refresh = last.as_ref().is_some_and(|(_, _, sec, _, _, _, _, _, at)| {
                        let age = now.duration_since(*at).as_secs_f64();
                        if playing {
                            age >= 5.0 || (pos - sec - age).abs() > 0.4
                        } else {
                            (pos - sec).abs() >= 0.001
                        }
                    });
                    // Even a sub-second UI seek or a repeat of the same song
                    // must reset the OS clock immediately.
                    if signaled || !batch.is_empty() || changed || refresh {
                        Self::push_os_media_info(
                            &info, playing, pos, shuffled, repeat,
                            false,
                            keep_alive,
                            #[cfg(target_os = "android")]
                            new_cover,
                            #[cfg(target_os = "android")]
                            None,
                            #[cfg(windows)]
                            win_tx.as_ref(),
                        );
                        last = Some((info, playing, pos, shuffled, repeat, false, keep_alive, String::new(), now));
                    }
                    if !batch.is_empty() || changed || (terminal && refresh) {
                        #[cfg(target_os = "android")]
                        if let Ok(g) = ui_ctx.lock() {
                            if let Some(c) = g.as_ref() {
                                c.request_repaint();
                            }
                        }
                        #[cfg(not(target_os = "android"))]
                        ctx.request_repaint();
                    }
                }
            });
    }

    fn sync_os_media(&mut self, force: bool) {
        if std::env::var_os("WM_PREVIEW").is_some()
            || (self.shell.connect_incoming_stream.is_none() && self.idle_session())
        {
            return;
        }
        let playing = self.is_playing();
        let (shuffled, repeat) = if let Some(ref sq) = self.shell.connect_shared_queue {
            (sq.shuffled, sq.repeat)
        } else {
            (
                self.q["shuffled"] == true,
                self.q["repeat"].as_u64().unwrap_or(0) as u8,
            )
        };
        let track_key = self
            .shell
            .connect_incoming_stream
            .as_ref()
            .map(|ls| usize::MAX.wrapping_sub(ls.stream_token as usize))
            .unwrap_or(self.id);
        let key = (track_key, playing, self.lib.songs.len(), shuffled, repeat);
        if !force && self.shell.media_sync_key == key {
            return;
        }
        self.shell.media_sync_key = key;
        // The sleep timer and an output error can remove a player directly.
        // Do not move a just-seeked background deck back to an older UI frame.
        if force && !self.has_player() {
            if let Ok(mut d) = self.shell.bg_deck.lock() {
                if !d.queue_dirty && d.current_id() == Some(self.id) {
                    d.saved_position = self.position;
                }
            }
        }
        let wake = &self.shell.media_wake;
        if let Ok(mut seq) = wake.0.lock() {
            *seq = seq.wrapping_add(1);
            wake.1.notify_one();
        }
    }
    fn start(&mut self) {
        self.shell.tail = None;
        self.stop_player();
        if self.lib.songs.is_empty() {
            return;
        }
        if self.opts.exclusive && !self.can_exclusive() {
            self.opts.exclusive = false;
            self.notice("Exclusive mode requires unity volume and no IEM limit");
            return;
        }
        self.has_session = true;
        if self.lines.is_empty() {
            self.lines = self.song().lyrics();
        }
        self.sync_bg_deck();
        let mut play_opts = self.opts.clone();
        play_opts.iem_limited = self.shell.ceiling < 120;
        let s = self.song();
        let info = BgTrackInfo {
            id: self.id,
            path: s.path.clone(),
            bits: s.bits(),
            title: s.text("title").to_owned(),
            artist: s.text("artist").to_owned(),
            album: s.text("album").to_owned(),
            format: s.label().to_owned(),
            duration: s.duration(),
            cover_path: s.cover.clone(),
        };
        #[cfg(windows)]
        let win_tx = self.shell.win_media.as_ref().map(|b| b.clone_sender());
        let p = Self::build_player_from_deck(
            &info,
            self.position,
            play_opts,
            self.shell.bg_deck.clone(),
            #[cfg(windows)]
            win_tx,
        );
        self.set_player(p);
        self.route.clear();
        self.shell.last_autosave_at = self.time;
        self.shell.last_autosave_pos = self.position;
        self.save();
        self.sync_os_media(true);
    }
    fn toggle(&mut self) {
        if self.shell.connect_active_output.is_some() {
            self.pulse = self.time;
            self.optimistic_remote_update(|s| s.playing = !s.playing);
            self.shell
                .connect
                .send_session_cmd(crate::connect::RemoteCmd::Toggle);
            return;
        }
        self.toggle_local();
    }
    fn toggle_local(&mut self) {
        self.shell.tail = None;
        self.pulse = self.time;
        if self.shell.connect_incoming_stream.is_some() {
            if self.is_playing() {
                if let Ok(g) = self.player.lock() {
                    if let Some(p) = g.as_ref() {
                        p.set_paused(true);
                    }
                }
            } else if self.has_player() {
                if let Ok(g) = self.player.lock() {
                    if let Some(p) = g.as_ref() {
                        p.set_paused(false);
                    }
                }
            } else {
                self.start_incoming_live_stream(self.position);
            }
            return;
        }
        if self.lib.songs.is_empty() {
            self.choose_folder();
            return;
        }
        if self.is_playing() {
            // Instant (< 5 ms), click-free in-place pause keeping decoder & hardware warm.
            if self.opts.exclusive {
                self.stop_player();
                if let Ok(mut d) = self.shell.bg_deck.lock() {
                    d.saved_position = self.position;
                }
                self.sync_bg_deck();
            } else {
                if let Ok(g) = self.player.lock() {
                    if let Some(p) = g.as_ref() {
                        p.set_paused(true);
                    }
                }
                if let Ok(mut d) = self.shell.bg_deck.lock() {
                    d.saved_position = self.position;
                }
            }
            self.save();
            self.sync_os_media(true);
        } else if self.has_player() {
            // Instant (< 5 ms) resume directly from exact paused sample!
            self.has_session = true;
            if let Ok(g) = self.player.lock() {
                if let Some(p) = g.as_ref() {
                    p.set_paused(false);
                }
            }
            self.sync_os_media(true);
        } else {
            if !self.has_session {
                self.id = self.id.min(self.lib.songs.len() - 1);
                self.position = 0.0;
            }
            self.start();
        }
    }
    fn jump(&mut self, seconds: f64) {
        if let Some((_, _, rst, _)) = self.active_remote_state() {
            let clamped = seconds.clamp(0.0, rst.duration_s.max(0.0));
            self.optimistic_remote_update(|s| s.position_s = clamped);
            self.shell
                .connect
                .send_session_cmd(crate::connect::RemoteCmd::Seek {
                    position_s: clamped,
                });
            return;
        }
        self.jump_local(seconds);
    }
    fn jump_local(&mut self, seconds: f64) {
        if let Some(ref stream) = self.shell.connect_incoming_stream {
            let clamped = seconds.clamp(0.0, stream.duration_s.max(0.0));
            self.has_session = true;
            self.position = clamped;
            if self.has_player() {
                if let Ok(g) = self.player.lock() {
                    if let Some(p) = g.as_ref() {
                        p.seek_in_place(clamped);
                    }
                }
            }
            self.manual_until = 0.;
            return;
        }
        if self.lib.songs.is_empty() {
            return;
        }
        self.has_session = true;
        self.position = seconds.clamp(0., self.song().duration());
        if self.is_playing() {
            self.start();
        } else {
            self.stop_player();
            self.sync_bg_deck();
            self.save();
            self.sync_os_media(true);
        }
        self.manual_until = 0.;
    }
    fn command(&mut self, msg: Value, play: bool) {
        if let Some(old_stream) = self.shell.connect_incoming_stream.take() {
            old_stream.cancel.cancel();
        }
        if self.lib.songs.is_empty() {
            return;
        }
        self.has_session = true;
        self.shell.tail = None;
        self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
        self.q = self.queue.update(&msg);
        let id = self.q["id"].as_u64().unwrap_or(0) as usize;
        self.stop_player();
        if self.id != id && id < self.lib.songs.len() {
            self.shell.graph = None;
            self.shell.analysis = None;
            self.prev = self.id;
            self.id = id;
            self.change = self.time;
            self.dir = if msg["op"] == "prev" { -1. } else { 1. };
            self.lines = self.song().lyrics();
            self.manual_until = 0.;
        }
        self.route.clear();
        self.position = 0.;
        if play && self.q["stop"] != true {
            self.start();
        } else {
            self.sync_bg_deck();
            self.save();
            self.sync_os_media(true);
        }
    }
    fn step(&mut self, op: &str) {
        if self.shell.connect_active_output.is_some() {
            // Single-authority unified shared queue: partner ALWAYS handles Next/Prev cleanly!
            let cmd = if op == "prev" {
                crate::connect::RemoteCmd::Prev
            } else {
                crate::connect::RemoteCmd::Next
            };
            self.shell.connect.send_session_cmd(cmd);
            return;
        }
        self.step_local(op);
    }
    fn step_local(&mut self, op: &str) {
        if self.shell.connect_shared_queue.is_some() {
            if op == "prev" {
                self.prev_shared_queue_local();
            } else {
                self.advance_shared_queue_local(op == "end");
            }
            return;
        }
        if let Some(stream) = self.shell.connect_incoming_stream.clone() {
            if op != "end" {
                let peer = crate::connect::DiscoveredPeer {
                    device_id: stream.from_id,
                    name: stream.from_name,
                    os: String::new(),
                    app_version: self.shell.connect.app_version().to_owned(),
                    ip: stream.from_ip,
                    tcp_port: stream.from_port,
                    playing: false,
                    title: String::new(),
                    artist: String::new(),
                    trusted: true,
                    last_seen: std::time::Instant::now(),
                    manual: true,
                };
                self.shell.connect.send_remote_cmd(
                    peer,
                    crate::connect::RemoteCmd::StreamStep {
                        next: op != "prev",
                    },
                );
            }
            return;
        }
        self.command(
            json!({"op":op,"seconds":self.position}),
            self.is_playing() || op == "end",
        );
    }
    fn select(&mut self, id: usize, page: Page, items: &[usize]) {
        if let Some((peer_id, peer_name, ip, port)) = self.shell.connect_active_output.clone() {
            if page == Queue {
                self.command(json!({"op":"select","id":id}), false);
            } else {
                self.command(json!({"op":"load","id":id,"items":items}), false);
            }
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
                    app_version: self.shell.connect.app_version().to_owned(),
                    ip,
                    tcp_port: port,
                    playing: true,
                    title: String::new(),
                    artist: String::new(),
                    trusted: true,
                    last_seen: std::time::Instant::now(),
                    manual: true,
                });
            self.cast_song_to_peer(
                peer,
                id,
                0.0,
                true,
                crate::connect::TransferPurpose::CastPlay,
            );
            self.goto(Now);
            return;
        }
        self.select_local(id, page, items);
    }
    fn select_local(&mut self, id: usize, page: Page, items: &[usize]) {
        if page == Queue {
            self.command(json!({"op":"select","id":id}), true);
        } else {
            self.command(json!({"op":"load","id":id,"items":items}), true);
        }
        self.goto(Now);
    }
    fn import(&mut self, paths: Vec<PathBuf>) {
        let mut added = vec![];
        let mut lyrics = vec![];
        for path in paths {
            if crate::lyrics::is_lyric_file(&path) {
                lyrics.push(path);
                continue;
            }
            match self.lib.import(&path) {
                Ok(id) => {
                    if !added.contains(&id) {
                        added.push(id)
                    }
                }
                Err(err) => self.notice(err),
            }
        }
        if let Some(&first) = added.first() {
            self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
            self.shell.ready = true;
            self.command(json!({"op":"load","items":added,"id":first}), false);
            self.goto(Now);
        }
        for path in lyrics {
            let lyric_key = path
                .file_stem()
                .map(|s| crate::lyrics::normalize_match_key(&s.to_string_lossy()))
                .unwrap_or_default();
            let index = self
                .lib
                .songs
                .iter()
                .position(|s| s.path.file_stem() == path.file_stem())
                .or_else(|| {
                    (!lyric_key.is_empty()).then(|| {
                        self.lib.songs.iter().position(|s| {
                            s.path.file_stem().is_some_and(|st| {
                                crate::lyrics::normalize_match_key(&st.to_string_lossy())
                                    == lyric_key
                            }) || crate::lyrics::normalize_match_key(s.text("title")) == lyric_key
                        })
                    })?
                })
                .unwrap_or(self.id);
            if let Some(song) = self.lib.songs.get_mut(index) {
                song.words = Some(path);
            }
            if index == self.id {
                self.lines = self.song().lyrics();
                if added.is_empty() {
                    self.goto(Lyrics);
                }
            }
        }
        self.save();
    }
    fn pick(&mut self) {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let files = crate::library::pick();
        #[cfg(target_os = "android")]
        {
            if self.page == Lyrics && !self.lib.songs.is_empty() {
                let (path, title, artist) = {
                    let s = self.song();
                    (
                        s.path.clone(),
                        s.text("title").to_owned(),
                        s.text("artist").to_owned(),
                    )
                };
                if let Some(found) = crate::lyrics::sidecar_for_song(&path, &title, &artist) {
                    self.lib.songs[self.id].words = Some(found.clone());
                    self.lines = self.song().lyrics();
                    self.save();
                    let name = found
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "lyrics".into());
                    self.notice(format!("Loaded {name}"));
                } else {
                    self.notice("Place matching .elrc, .lrc, or .ttml beside track or in Lyrics/");
                }
                return;
            }
            self.choose_folder();
            return;
        }
        #[cfg(target_os = "ios")]
        let files: Vec<PathBuf> = {
            let folder = self.lib.folder.join("Music");
            let _ = std::fs::create_dir_all(&folder);
            let paths: Vec<_> = std::fs::read_dir(&folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| f.path())
                .filter(|p| p.is_file())
                .collect();
            if paths.is_empty() {
                self.notice(format!("Copy songs to {}", folder.display()));
            }
            paths
        };
        #[cfg(not(target_os = "android"))]
        if !files.is_empty() {
            self.import(files);
        }
    }
    fn tick(&mut self) {
        #[cfg(target_os = "linux")]
        if matches!(self.page, Info | Devices | Headphones)
            && self.opts.device.is_empty()
            && self.codec.is_empty()
        {
            self.codec = super::output_codec().unwrap_or_else(|| "Not reported".into());
        }
        #[cfg(target_os = "android")]
        crate::android_bt::note_ui_frame();
        // Reconcile any background/lock-screen Shuffle, Repeat, Seek, Volume, or Track switches!
        let bg_vol = self
            .shell
            .bg_deck
            .lock()
            .ok()
            .and_then(|mut d| d.bg_volume_dirty.take());
        if let Some(v) = bg_vol {
            self.set_volume_local(v);
            self.save();
        }
        // Reconcile if a background handoff flipped us into Remote Controller Mode while locked!
        if self.shell.connect_active_output.is_none() {
            let mirror = self.shell.connect.remote_mirror_snapshot();
            if let Some(peer) = mirror.active_peer {
                let tup = (
                    peer.device_id.clone(),
                    peer.name.clone(),
                    peer.ip.clone(),
                    peer.tcp_port,
                );
                self.shell.connect_active_output = Some(tup.clone());
                self.shell.connect_linked_peer = Some(tup);
                self.shell.connect_selected_peer = Some(peer.device_id.clone());
                if mirror.state.has_session && !mirror.state.title.is_empty() {
                    self.shell
                        .connect_peer_states
                        .insert(peer.device_id.clone(), (mirror.state, mirror.received_at));
                }
            }
        }
        let bg_sync = self.shell.bg_deck.lock().ok().and_then(|mut d| {
            let dirty = d.queue_dirty;
            let live_id = d.live_id.take();
            if dirty || live_id.is_some() {
                d.queue_dirty = false;
                Some((
                    dirty,
                    live_id.or_else(|| d.current_id()),
                    d.order.clone(),
                    d.original.clone(),
                    d.shuffled,
                    d.repeat,
                    d.seed,
                    d.saved_position,
                ))
            } else {
                None
            }
        });
        if let Some((dirty, new_id_opt, order, original, shuffled, repeat, seed, saved_pos)) =
            bg_sync
        {
            if dirty && !original.is_empty() {
                let target_id = new_id_opt
                    .filter(|&x| x < self.lib.songs.len())
                    .unwrap_or(self.id);
                self.q = self.queue.update(&json!({
                    "op": "restore",
                    "items": original,
                    "order": order,
                    "id": target_id,
                    "seed": seed,
                    "repeat": repeat,
                    "shuffled": shuffled,
                }));
                self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                if !self.has_player() {
                    self.position = saved_pos;
                }
            }
            if let Some(new_id) = new_id_opt {
                if new_id < self.lib.songs.len() && new_id != self.id {
                    self.has_session = true;
                    self.prev = self.id;
                    self.id = new_id;
                    if !dirty {
                        self.q = self.queue.update(&json!({"op": "select", "id": new_id}));
                    }
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.shell.graph = None;
                    self.shell.analysis = None;
                    self.change = self.time;
                    self.dir = 1.;
                    self.lines = self.song().lyrics();
                    self.manual_until = 0.;
                }
            }
            self.save();
            self.sync_os_media(false);
        }
        let mut ended = false;
        let mut error = None;
        if let Ok(guard) = self.player.lock() {
            if let Some(player) = guard.as_ref() {
                let mut m = player.meter.lock().unwrap();
                self.position = m.seconds;
                self.route = m.path.clone();
                if self.volume() != 120
                    && !self.opts.exclusive
                    && !self.route.starts_with("Native DSD")
                {
                    self.route = self.route.replace("Direct", "Volume");
                }
                ended = m.ended;
                error = m.error.take();
            }
        }
        if let Some(err) = error {
            let is_output_mismatch = err.starts_with("Output format mismatch")
                || err.starts_with("Exclusive output unavailable")
                || err.starts_with("This source requires conversion")
                || err.starts_with("Exclusive output requires");
            if !is_output_mismatch && self.shell.connect_incoming_stream.is_some() {
                self.handle_live_stream_disconnect_autoswitch();
                return;
            }
            self.stop_player();
            self.sync_os_media(true);
            if is_output_mismatch {
                self.goto(Output);
                self.route = err;
            } else {
                self.notice(err);
            }
        }
        if !self.is_playing() {
            self.shell.tail = None;
        }
        if ended {
            if self.shell.connect_shared_queue.is_some() {
                self.advance_shared_queue_local(true);
                return;
            }
            if let Some(ref mut stream) = self.shell.connect_incoming_stream {
                stream.ended = true;
                self.position = stream.duration_s;
                self.stop_player();
                return;
            }
            self.step("end");
            return;
        }
        // Periodic background autosave (every 15s when playback has moved >= 5s)
        // so unexpected Android/OS process termination still preserves exact progress.
        if self.has_session
            && self.is_playing()
            && self.time - self.shell.last_autosave_at >= 15.0
            && (self.position - self.shell.last_autosave_pos).abs() >= 5.0
        {
            self.shell.last_autosave_at = self.time;
            self.shell.last_autosave_pos = self.position;
            self.save();
        }
        if let Some((old, duration)) = &self.shell.tail {
            if self.position >= *duration || old.meter.lock().unwrap().ended {
                self.shell.tail = None;
            }
            if self.route.contains("Direct") {
                self.route = self.route.replace("Direct", "Crossfade")
            } else if !self.route.is_empty() {
                self.route.push_str(" · Crossfade")
            }
        } else if self.is_playing()
            && !self.opts.exclusive
            && self.song().bits() != 1
            && self.shell.fade_secs > 0
            && self.q["repeat"] != 2
        {
            let left = self.song().duration() - self.position;
            let more = self.q["order"].as_array().is_some_and(|v| {
                v.len() > 1
                    && (self.q["index"].as_u64().unwrap_or(0) as usize + 1 < v.len()
                        || self.q["repeat"] == 1)
            });
            if more
                && self.song().duration() > self.shell.fade_secs as f64 + 1.0
                && self.position > self.shell.fade_secs as f64
                && left > 0.2
                && left <= self.shell.fade_secs as f64
            {
                if let Some(old) = self.take_player() {
                    // Immediately detach old stream as a fade-out tail so it can NEVER
                    // fire auto_advance, play the N+2 track, or overwrite UI/queue state!
                    old.detach_as_tail();
                    self.opts.fade_from = Some((old.fader(), left));
                    self.command(json!({"op":"end"}), true);
                    self.opts.fade_from = None;
                    if self.is_playing() {
                        self.shell.tail = Some((old, left));
                    }
                }
            }
        }
    }
    fn showing_playback(&self) -> bool {
        self.effective_playing() || (self.motion_preview && (0.5..4.6).contains(&self.time))
    }
    fn cover_layout(h: f32) -> (f32, f32) {
        let cover = (h - 291.).clamp(217., 322.);
        let top = (h - cover - 291.) * 0.4 + 60.;
        (cover, top)
    }
    fn moving_cover(&self) -> bool {
        !self.shell.wide
            && matches!((self.from_page, self.page), (Now, Lyrics) | (Lyrics, Now))
            && self.time - self.navigated < 0.48
    }
    fn moving_sleeve(&mut self, c: &Canvas) {
        let (cover, top) = Self::cover_layout(c.h);
        let tex = self.lib.cover(c.p.ctx(), &self.song().cover.clone()).0;
        let t = ((self.time - self.navigated) / 0.48).clamp(0., 1.) as f32;
        // Smooth movement with zero velocity at both endpoints.
        let u = ease(t);
        let k = if self.page == Lyrics { u } else { 1. - u };
        let x = 180. - k * 132.;
        let y = (top + cover / 2.) * (1. - k) + 93. * k - 8. * (k * std::f32::consts::PI).sin();
        let size = cover * (1. - k) + 54. * k;
        c.art(&tex, x, y, size, 10. - k * 3.);
        c.p.ctx().request_repaint();
    }
    fn queue_neighbor(&self, offset: isize) -> Option<usize> {
        let order = self.q["order"].as_array()?;
        if order.len() <= 1 {
            return None;
        }
        let idx = self.q["index"].as_u64().unwrap_or(0) as isize;
        let len = order.len() as isize;
        let target = (idx + offset).rem_euclid(len) as usize;
        let id = order.get(target)?.as_u64()? as usize;
        (id < self.lib.songs.len()).then_some(id)
    }
    fn now(&mut self, c: &Canvas) {
        let remote = self.active_remote_state();
        let remote_local_id = remote
            .as_ref()
            .and_then(|(_, _, st, _)| self.match_remote_local_song(st));
        let live_stream = remote
            .is_none()
            .then(|| self.shell.connect_incoming_stream.clone())
            .flatten();
        let idle = remote.is_none() && live_stream.is_none() && self.idle_session();
        let has_handover = self.active_handover_partner().is_some();
        let (raw_cover, raw_base) = Self::cover_layout(c.h);
        let (cover, base) = if has_handover && c.h < 630. {
            ((raw_cover - 16.).max(198.), (raw_base - 4.).max(54.))
        } else {
            (raw_cover, raw_base)
        };
        let top = base + ((c.h - cover - 86.) * 0.5 - base) * ease(self.shell.idle);
        let meta = top + cover;
        let t = ((self.time - self.change) / 0.56).clamp(0., 1.) as f32;
        let slide = 1. - ease(t);
        let (tex, colors) = if let Some((ref pid, _, ref rst, _)) = remote {
            if let Some(lid) = remote_local_id {
                let cp = self.lib.songs[lid].cover.clone();
                self.lib.cover(c.p.ctx(), &cp)
            } else if let Some((_, rtex)) = self.shell.connect_peer_covers.get(pid) {
                (rtex.clone(), [GOLD, Color32::from_rgb(76, 68, 52)])
            } else if rst.has_session && !self.lib.songs.is_empty() && !self.idle_session() {
                let cp = self.song().cover.clone();
                self.lib.cover(c.p.ctx(), &cp)
            } else {
                self.lib.cover(c.p.ctx(), &PathBuf::new())
            }
        } else if let Some(ref ls) = live_stream {
            if let Some((ref ltex, lcols)) = ls.cover_tex {
                (ltex.clone(), lcols)
            } else {
                self.lib.cover(c.p.ctx(), &PathBuf::new())
            }
        } else {
            let cover_path = if idle {
                PathBuf::new()
            } else {
                self.song().cover.clone()
            };
            self.lib.cover(c.p.ctx(), &cover_path)
        };
        let stride = cover * 0.96 + 18.;

        // Interactive horizontal swipe directly on the album cover with buttery continuous spring handoff.
        let (p_pressed, p_down, p_released, p_dx, dt) = c.p.ctx().input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.pointer.delta().x,
                i.stable_dt.clamp(0.001, 0.04),
            )
        });
        let over_cover = c.inside(0., top - 12., 360., cover + 24.);
        if !idle && !self.lib.songs.is_empty() && self.seek.is_none() && !self.moving_cover() && !self.has_modal() {
            if p_pressed && over_cover {
                self.shell.album_drag_start = Some(c.pointer);
                self.shell.album_swipe_lock = false;
                self.shell.album_drag_vel = 0.;
            }
            if p_down {
                if let Some(start) = self.shell.album_drag_start {
                    let delta = c.pointer - start;
                    if !self.shell.album_swipe_lock
                        && delta.x.abs() > 8.
                        && delta.x.abs() > delta.y.abs() * 1.15
                    {
                        self.shell.album_swipe_lock = true;
                        self.change = -2.;
                    }
                    if self.shell.album_swipe_lock {
                        let raw = delta.x;
                        let clamped = if raw.abs() > stride {
                            raw.signum() * (stride + (raw.abs() - stride) * 0.24)
                        } else {
                            raw
                        };
                        self.shell.album_drag_x = clamped;
                        let inst = (p_dx / c.s / dt).clamp(-2200., 2200.);
                        self.shell.album_drag_vel +=
                            (inst - self.shell.album_drag_vel) * (1. - (-22. * dt).exp());
                    }
                }
            } else if p_released {
                let was_locked = self.shell.album_swipe_lock;
                let dx = self.shell.album_drag_x;
                let vx = self.shell.album_drag_vel;
                self.shell.album_drag_start = None;
                if was_locked {
                    if (dx <= -46. || vx <= -300.) && self.queue_neighbor(1).is_some() {
                        // Seamless handoff: incoming cover was already sitting at `dx + stride`!
                        self.step("next");
                        self.change = -2.;
                        self.shell.album_drag_x = dx + stride;
                        self.shell.album_drag_vel = vx.clamp(-1400., 400.);
                    } else if (dx >= 46. || vx >= 300.) && self.queue_neighbor(-1).is_some() {
                        self.command(
                            json!({"op": "prev", "seconds": 0.0}),
                            self.is_playing(),
                        );
                        self.change = -2.;
                        self.shell.album_drag_x = dx - stride;
                        self.shell.album_drag_vel = vx.clamp(-400., 1400.);
                    }
                }
                self.shell.album_swipe_lock = false;
            }
        }
        // Critically-damped spring settle (smooth continuous flow with zero abrupt jump!)
        if !self.shell.album_swipe_lock
            && (self.shell.album_drag_x.abs() > 0.25 || self.shell.album_drag_vel.abs() > 2.5)
        {
            let omega = 16.5f32;
            let zeta = 0.94f32;
            let steps = 2;
            let h_dt = dt / steps as f32;
            for _ in 0..steps {
                let acc = -omega * omega * self.shell.album_drag_x
                    - 2.0 * zeta * omega * self.shell.album_drag_vel;
                self.shell.album_drag_vel += acc * h_dt;
                self.shell.album_drag_x += self.shell.album_drag_vel * h_dt;
            }
            if self.shell.album_drag_x.abs() <= 0.25 && self.shell.album_drag_vel.abs() <= 2.5 {
                self.shell.album_drag_x = 0.;
                self.shell.album_drag_vel = 0.;
            }
        }
        let drag_x = self.shell.album_drag_x;

        let mut art_c = c.clone();
        // Clip cleanly to the player pane whenever swiping/sliding so peeking covers glide smoothly at edges.
        if t < 1. || drag_x.abs() > 0.3 {
            art_c.p = c.p.with_clip_rect(c.pane);
        }
        let drag_frac = (drag_x.abs() / stride).clamp(0., 1.);
        let pos = 180. + self.dir * slide * 392. + drag_x;

        // Always render true adjacent queue album covers peeking smoothly on left & right when swiping/settling!
        if !self.moving_cover() && (drag_x.abs() > 0.4 || self.shell.album_swipe_lock) {
            for (offset, side) in [(-1isize, -1.0f32), (1isize, 1.0f32)] {
                if let Some(nb_id) = self.queue_neighbor(offset) {
                    let nb_x = pos + side * stride;
                    if nb_x + cover * 0.5 > -18. && nb_x - cover * 0.5 < 378. {
                        let nb_cover = self.lib.songs[nb_id].cover.clone();
                        let nb_tex = self.lib.cover(c.p.ctx(), &nb_cover).0;
                        let prox = (1. - ((nb_x - 180.).abs() / stride)).clamp(0., 1.);
                        let mut peek = art_c.clone();
                        peek.fade(0.58 + 0.42 * ease(prox));
                        peek.art(
                            &nb_tex,
                            nb_x,
                            top + cover / 2.,
                            cover * (0.90 + 0.10 * ease(prox)),
                            10.,
                        );
                    }
                }
            }
        } else if t < 1. && self.prev != self.id {
            if let Some(prev_song) = self.lib.songs.get(self.prev) {
                let prev_cover = prev_song.cover.clone();
                let old = self.lib.cover(c.p.ctx(), &prev_cover).0;
                let mut faded = art_c.clone();
                faded.fade(1. - t);
                faded.art(
                    &old,
                    180. - self.dir * 400. * (1. - slide),
                    top + cover / 2.,
                    cover * (1. - t * 0.24),
                    10.,
                );
            }
        }
        let sz = cover * (1. - 0.13 * slide) * (1. - 0.11 * ease(drag_frac));
        let mut cover_clicked = false;
        if !self.moving_cover() {
            let cover_focus = self.album_pulse(
                c,
                pos,
                top + cover / 2.,
                sz,
                colors,
                Id::new("sleeve-hover"),
            );
            let cover_feel = cover_focus.feel;
            cover_clicked = cover_feel.clicked;
            let lift = if drag_x.abs() > 2. {
                0.
            } else {
                cover_feel.hover * 2.2 - cover_feel.press * 3.0 + cover_feel.bounce * 3.2
            };
            let draw_sz = sz + lift;
            for i in (1..4).rev() {
                let ext = i as f32 * 1.2;
                art_c.fill(
                    pos - draw_sz / 2. - ext,
                    top + 8. - ext - lift * 0.5,
                    draw_sz + 2. * ext,
                    draw_sz + 2. * ext,
                    10. + ext,
                    Color32::from_black_alpha(5),
                );
            }
            art_c.art(&tex, pos, top + cover / 2., draw_sz, 10.);
            cover_focus.rim(&art_c, pos, top + cover / 2., draw_sz, 10.);
        }
        if !idle
            && !self.shell.album_swipe_lock
            && drag_x.abs() < 6.
            && (cover_clicked || c.hit(180. - cover / 2., top, cover, cover))
        {
            self.goto(Lyrics);
        }
        let mut a = c.shift(0., slide * 21.);
        if idle {
            a.face = FontFamily::Name("SST Bold".into());
            a.label(53., meta + 26., 254., 22., WHITE, "Nothing playing", true);
            a.face = FontFamily::Name("SST Medium".into());
            a.label(
                21.,
                meta + 53.,
                318.,
                14.5,
                DIM,
                if self.lib.songs.is_empty() {
                    "Choose a music folder to start"
                } else {
                    "Choose a song to start"
                },
                true,
            );
            return;
        }
        let (disp_title, disp_artist, disp_album, star) =
            if let Some((_, ref pname, ref rst, _)) = remote {
                let sid = remote_local_id.unwrap_or(self.id);
                let is_fav = remote_local_id
                    .and_then(|i| self.lib.songs.get(i))
                    .map(|s| s.favorite)
                    .unwrap_or(false);
                if rst.title.is_empty() {
                    if let Some(s) = self.lib.songs.get(sid).filter(|_| !self.idle_session()) {
                        (
                            s.text("title").to_owned(),
                            s.text("artist").to_owned(),
                            s.text("album").to_owned(),
                            s.favorite,
                        )
                    } else {
                        ("Nothing playing".to_owned(), pname.clone(), String::new(), false)
                    }
                } else {
                    (
                        rst.title.clone(),
                        rst.artist.clone(),
                        rst.album.clone(),
                        is_fav,
                    )
                }
            } else if let Some(ref ls) = live_stream {
                (
                    ls.title.clone(),
                    ls.artist.clone(),
                    ls.album.clone(),
                    false,
                )
            } else {
                let s = self.song();
                (
                    s.text("title").to_owned(),
                    s.text("artist").to_owned(),
                    s.text("album").to_owned(),
                    s.favorite,
                )
            };
        let ticks = self.time - self.change - 2.;
        // Symmetric [53..307] around canvas center x=180 (matching the 53 pt right star gutter)
        // so short titles dead-center directly above Artist and Album.
        let title_feel = c.feel(Id::new(("now-title", c.start.x as i32)), 53., meta + 7., 254., 34., GOLD);
        let album_feel = c.feel(Id::new(("now-album", c.start.x as i32)), 25., meta + 65., 310., 22., GOLD);
        a.face = FontFamily::Name("SST Bold".into());
        a.glow_marquee(
            53.,
            meta + 26.,
            254.,
            22.,
            mix(WHITE, GOLD, title_feel.glow * 0.55),
            GOLD,
            title_feel.glow,
            &disp_title,
            ticks,
        );
        a.face = FontFamily::Name("SST Medium".into());
        let artist_raw = disp_artist;
        let artist_parts: Vec<String> = credits(&artist_raw)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let artist_formatted = format_artists(&artist_raw);
        let mut artist_clicked: Option<String> = None;
        let mut artist_pick_all = false;
        if artist_parts.len() > 1 {
            let font = FontId::new(15. * a.s, FontFamily::Name("SST Medium".into()));
            let full_w = a
                .p
                .layout_no_wrap(artist_formatted.clone(), font.clone(), WHITE)
                .size()
                .x
                / a.s;
            if full_w <= 314. {
                let sep = " · ";
                let sep_w = a
                    .p
                    .layout_no_wrap(sep.to_owned(), font.clone(), DIM)
                    .size()
                    .x
                    / a.s;
                let part_ws: Vec<f32> = artist_parts
                    .iter()
                    .map(|p| a.p.layout_no_wrap(p.clone(), font.clone(), WHITE).size().x / a.s)
                    .collect();
                let total_w: f32 =
                    part_ws.iter().sum::<f32>() + sep_w * (artist_parts.len().saturating_sub(1) as f32);
                let mut cur_x = 180. - total_w * 0.5;
                for (i, (part, pw)) in artist_parts.iter().zip(part_ws.iter()).enumerate() {
                    let pf = c.feel(
                        Id::new(("now-artist-part", c.start.x as i32, i)),
                        cur_x - 3.,
                        meta + 41.,
                        pw + 6.,
                        23.,
                        GOLD,
                    );
                    a.glow_label(
                        cur_x,
                        meta + 53.,
                        pw + 2.,
                        15.,
                        mix(rgba(224), GOLD, pf.glow * 0.82),
                        GOLD,
                        pf.glow,
                        part,
                        false,
                    );
                    if pf.clicked {
                        artist_clicked = Some(part.clone());
                    }
                    cur_x += pw;
                    if i + 1 < artist_parts.len() {
                        a.label(cur_x, meta + 53., sep_w + 1., 15., rgba(132), sep, false);
                        cur_x += sep_w;
                    }
                }
            } else {
                let artist_feel =
                    c.feel(Id::new(("now-artist", c.start.x as i32)), 21., meta + 41., 318., 23., GOLD);
                a.glow_marquee(
                    21.,
                    meta + 53.,
                    318.,
                    15.,
                    mix(rgba(224), GOLD, artist_feel.glow * 0.72),
                    GOLD,
                    artist_feel.glow,
                    &artist_formatted,
                    ticks - 0.4,
                );
                if artist_feel.clicked {
                    artist_pick_all = true;
                }
            }
        } else {
            let artist_feel =
                c.feel(Id::new(("now-artist", c.start.x as i32)), 25., meta + 41., 310., 23., GOLD);
            a.glow_marquee(
                21.,
                meta + 53.,
                318.,
                15.,
                mix(rgba(224), GOLD, artist_feel.glow * 0.72),
                GOLD,
                artist_feel.glow,
                &artist_formatted,
                ticks - 0.4,
            );
            if artist_feel.clicked {
                artist_clicked = Some(
                    artist_parts
                        .first()
                        .cloned()
                        .unwrap_or(artist_raw),
                );
            }
        }
        c.glow_marquee(
            21.,
            meta + 75.,
            318.,
            13.5,
            mix(rgba(165), GOLD, album_feel.glow * 0.8),
            GOLD,
            album_feel.glow,
            &disp_album,
            ticks - 1.,
        );
        if title_feel.clicked && remote.is_none() && live_stream.is_none() {
            self.goto(Info)
        }
        if let Some(chosen_artist) = artist_clicked {
            self.collection("artist", chosen_artist);
        } else if artist_pick_all {
            self.open_artist_picker(artist_parts);
        }
        if album_feel.clicked && !disp_album.is_empty() {
            self.collection("album", disp_album);
        }
        let fav_feel = c.feel(Id::new(("now-fav", c.start.x as i32)), 307., meta + 3., 48., 48., GOLD);
        let pop =
            c.p.ctx()
                .animate_bool_with_time(Id::new("favorite"), star, 0.33);
        let r = 50.
            + 9. * (std::f32::consts::PI * pop).sin()
            + fav_feel.hover * 3.
            - fav_feel.press * 3.5
            + fav_feel.bounce * 4.;
        let fav_glow = fav_feel.glow.max(if star { 0.32 } else { 0. });
        self.glow_icon(
            &a,
            if star {
                "btn_audio_play_favorite_on_normal"
            } else {
                "btn_audio_play_favorite_off_normal"
            },
            332.,
            meta + 26.,
            r,
            r,
            if star {
                mix(GOLD, WHITE, fav_feel.glow * 0.3)
            } else {
                mix(WHITE, GOLD, fav_feel.glow * 0.78)
            },
            GOLD,
            fav_glow,
        );
        if fav_feel.clicked {
            if let Some(song) = self.lib.songs.get_mut(self.id) {
                song.favorite = !star;
                self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                self.save();
            }
        }
        // Sleek borderless Walkman handover switcher centered cleanly between Album & Seek bar
        if has_handover {
            let slot_top = meta + 84.;
            let slot_bot = c.h - 138.;
            let banner_y = if slot_bot > slot_top + 28. {
                (slot_top + slot_bot - 30.) * 0.5
            } else {
                (slot_bot - 28.).max(meta + 82.)
            };
            self.render_cast_banner(c, banner_y);
        }
    }
    fn transport(&mut self, c: &Canvas, playing: bool) {
        let remote = self.active_remote_state();
        let (has_live_stream, ls_duration) = if remote.is_none() {
            if let Some(ls) = self.shell.connect_incoming_stream.as_ref() {
                (true, ls.duration_s)
            } else {
                (false, 0.0)
            }
        } else {
            (false, 0.0)
        };
        let idle = remote.is_none() && !has_live_stream && self.idle_session();
        let h = c.h;
        let y = h - 49.;
        let bar = h - 108.;
        let duration = if let Some((_, _, ref rst, _)) = remote {
            if rst.duration_s > 0.0 {
                rst.duration_s
            } else if !self.idle_session() {
                self.song().duration()
            } else {
                0.0
            }
        } else if has_live_stream {
            ls_duration
        } else if idle {
            0.0
        } else {
            self.song().duration()
        };
        let seek_feel = c.feel(Id::new(("seek-bar", c.start.x as i32)), 10., bar - 11., 340., 24., GOLD);
        if !idle && c.held && (self.seek.is_some() || c.inside(10., bar - 11., 340., 24.)) {
            self.seek = Some(((c.pointer.x - 21.) / 318.).clamp(0., 1.) as f64 * duration);
        } else if let Some(t) = self.seek.take() {
            if !idle {
                self.jump(t);
            }
        }
        let current = if let Some((_, _, _, rpos)) = remote {
            self.seek.unwrap_or(rpos)
        } else if idle {
            0.0
        } else {
            self.seek.unwrap_or(self.position)
        };
        let amount = if idle {
            0.0
        } else {
            (current / duration.max(0.01)).clamp(0., 1.) as f32
        };
        c.text(39., bar - 20., 12., WHITE, &clock(current));
        c.text(320., bar - 20., 12., WHITE, &clock(duration));
        let q_feel = c.feel(Id::new(("queue-count", c.start.x as i32)), 132., bar - 32., 96., 20., GOLD);
        let q_label = if let Some((ref pid, _, _, _)) = remote {
            let (ref qpid, ref qitems, qidx) = self.shell.connect_remote_queue;
            if qpid == pid && !qitems.is_empty() {
                format!("{}/{}", qidx + 1, qitems.len())
            } else {
                "—/—".to_owned()
            }
        } else if let Some(ref sq) = self.shell.connect_shared_queue {
            if sq.order.is_empty() {
                "—/—".to_owned()
            } else {
                format!("{}/{}", sq.index + 1, sq.order.len())
            }
        } else if has_live_stream {
            "Stream".to_owned()
        } else {
            let q_total = self.q["order"].as_array().map_or(0, Vec::len);
            if idle {
                format!("—/{q_total}")
            } else {
                format!("{}/{q_total}", self.q["index"].as_u64().unwrap_or(0) + 1)
            }
        };
        c.glow_text(
            180.,
            bar - 20.,
            12.,
            mix(rgba(170), GOLD, q_feel.glow * 0.8),
            GOLD,
            q_feel.glow,
            &q_label,
        );
        if q_feel.clicked {
            self.goto(Queue);
        }
        let stretch =
            c.p.ctx()
                .animate_bool_with_time(Id::new("scrub"), self.seek.is_some(), 0.19);
        let track = 1.4 + stretch * 1.65 + seek_feel.hover * 0.45;
        c.fill(21., bar - track, 318., 2. * track, track, rgba(48));
        let gold = Color32::from_rgb(255, 214, 134);
        if amount > 0. {
            c.glow_fill_pill(21., bar - track, 318. * amount, 2. * track, track, GOLD, 0.34);
            c.fill(21., bar - track, 318. * amount, 2. * track, track, gold);
        }
        let thumb = 21. + 318. * amount;
        let thumb_r = 5.5 + 1.0 * seek_feel.hover - 1.8 * stretch;
        c.glow_fill_circle(
            thumb,
            bar,
            thumb_r.max(3.0),
            GOLD,
            (0.45 + 0.35 * stretch + 0.38 * seek_feel.glow).min(1.05),
        );
        if stretch > 0. {
            c.lens(thumb, bar, 18. + stretch * 21., 9. + stretch * 3., true);
        }
        c.circle(thumb, bar, thumb_r, mix(gold, WHITE, seek_feel.glow * 0.35));
        let shuffled = if let Some((_, _, ref rst, _)) = remote {
            rst.shuffled
        } else if let Some(ref sq) = self.shell.connect_shared_queue {
            sq.shuffled
        } else {
            self.q["shuffled"] == true
        };
        let repeat = if let Some((_, _, ref rst, _)) = remote {
            rst.repeat as u64
        } else if let Some(ref sq) = self.shell.connect_shared_queue {
            sq.repeat as u64
        } else {
            self.q["repeat"].as_u64().unwrap_or(0)
        };
        let shuf_feel = c.feel(Id::new(("shuffle", c.start.x as i32)), 12., y - 24., 48., 48., GOLD);
        let rep_feel = c.feel(Id::new(("repeat", c.start.x as i32)), 300., y - 24., 48., 48., GOLD);
        let shuf_sz = 48. + shuf_feel.hover * 2.5 - shuf_feel.press * 3. + shuf_feel.bounce * 3.5;
        let rep_sz = 48. + rep_feel.hover * 2.5 - rep_feel.press * 3. + rep_feel.bounce * 3.5;
        self.glow_icon(
            c,
            "btn_audio_play_shuffle_on_normal",
            36.,
            y,
            shuf_sz,
            shuf_sz,
            if shuffled {
                mix(GOLD, WHITE, shuf_feel.glow * 0.25)
            } else {
                mix(rgba(166), GOLD, shuf_feel.glow * 0.85)
            },
            GOLD,
            shuf_feel.glow.max(if shuffled { 0.34 } else { 0. }),
        );
        self.glow_icon(
            c,
            if repeat == 2 {
                "btn_audio_play_repeat_current_normal"
            } else {
                "btn_audio_play_repeat_all_normal"
            },
            324.,
            y,
            rep_sz,
            rep_sz,
            if repeat > 0 {
                mix(GOLD, WHITE, rep_feel.glow * 0.25)
            } else {
                mix(rgba(166), GOLD, rep_feel.glow * 0.85)
            },
            GOLD,
            rep_feel.glow.max(if repeat > 0 { 0.34 } else { 0. }),
        );
        let mut prev_clicked = false;
        let mut next_clicked = false;
        for (idx, (x, name)) in [
            (98., "btn_audio_previous_track_normal"),
            (262., "btn_audio_next_track_normal"),
        ]
        .into_iter()
        .enumerate()
        {
            let feel = c.glass(x, y, 24., false);
            if idx == 0 {
                prev_clicked = feel.clicked;
            } else {
                next_clicked = feel.clicked;
            }
            let sz = 46. + feel.hover * 2. - feel.press * 2.5 + feel.bounce * 2.5;
            let mut center = c.clone();
            center.p = c.p.with_clip_rect(c.rect(x - 16., y - 10., 32., 20.));
            self.glow_icon(
                &center,
                name,
                x,
                y,
                sz,
                sz,
                mix(WHITE, GOLD, feel.glow * 0.72),
                GOLD,
                feel.glow,
            );
        }
        let f =
            c.p.ctx()
                .animate_bool_with_time(Id::new("play"), playing, 0.34);
        let p = ((self.time - self.pulse) / 0.54).clamp(0., 1.) as f32;
        let k = 1. - 0.1 * (p * 9.).cos() * (1. - p).powi(2);
        if p < 1. {
            c.p.circle_stroke(
                c.at(180., y),
                (34. + p * 22.) * c.s,
                Stroke::new(1.2 * c.s, add_glow(mix(WHITE, GOLD, p), 0.36 * (1. - p))),
            );
        }
        let play_feel = c.glass(180., y, k * 34., true);
        self.play_glyph(c, 180., y, f, k + play_feel.bounce * 0.05);
        if play_feel.clicked || c.hit(143., y - 36., 74., 72.) {
            self.toggle();
        }
        if prev_clicked || c.hit(66., y - 31., 64., 62.) {
            self.step("prev");
        }
        if next_clicked || c.hit(230., y - 31., 64., 62.) {
            self.step("next");
        }
        if shuf_feel.clicked {
            if self.shell.connect_active_output.is_some() {
                self.optimistic_remote_update(|s| s.shuffled = !s.shuffled);
                self.shell
                    .connect
                    .send_session_cmd(crate::connect::RemoteCmd::ToggleShuffle);
            } else if let Some(ref mut sq) = self.shell.connect_shared_queue {
                sq.toggle_shuffle();
                self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                self.sync_connect_queue_snapshot();
            } else {
                self.q = self.queue.update(&json!({"op":"shuffle"}));
                self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                self.sync_bg_deck();
                self.sync_os_media(true);
            }
        }
        if rep_feel.clicked {
            if self.shell.connect_active_output.is_some() {
                self.optimistic_remote_update(|s| s.repeat = (s.repeat + 1) % 3);
                self.shell
                    .connect
                    .send_session_cmd(crate::connect::RemoteCmd::CycleRepeat);
            } else if let Some(ref mut sq) = self.shell.connect_shared_queue {
                sq.cycle_repeat();
                self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                self.sync_connect_queue_snapshot();
            } else {
                self.q = self.queue.update(&json!({"op":"repeat"}));
                self.sync_bg_deck();
                self.sync_os_media(true);
            }
        }
    }
    fn mini(&mut self, c: &Canvas) {
        if self.shell.wide {
            return;
        }
        let remote = self.active_remote_state();
        let remote_local_id = remote
            .as_ref()
            .and_then(|(_, _, st, _)| self.match_remote_local_song(st));
        let live_stream = remote
            .is_none()
            .then(|| self.shell.connect_incoming_stream.clone())
            .flatten();
        let idle = remote.is_none() && live_stream.is_none() && self.idle_session();
        let y = c.h - 34.;
        let c = &self.entrance(c, 180., y);
        let bar_feel = c.lens(180., y - 1., 344., 29., false);
        let tex = if let Some((ref pid, _, _, _)) = remote {
            if let Some(lid) = remote_local_id {
                let cp = self.lib.songs[lid].cover.clone();
                self.lib.cover(c.p.ctx(), &cp).0
            } else if let Some((_, rtex)) = self.shell.connect_peer_covers.get(pid) {
                rtex.clone()
            } else {
                self.lib.cover(c.p.ctx(), &PathBuf::new()).0
            }
        } else if let Some(ref ls) = live_stream {
            if let Some((ref ltex, _)) = ls.cover_tex {
                ltex.clone()
            } else {
                self.lib.cover(c.p.ctx(), &PathBuf::new()).0
            }
        } else {
            let cover_path = if idle {
                PathBuf::new()
            } else {
                self.song().cover.clone()
            };
            self.lib.cover(c.p.ctx(), &cover_path).0
        };
        c.art(&tex, 40., y - 1., 42., 6.);
        let (title_str, sub_str) = if let Some((_, ref pname, ref rst, _)) = remote {
            let t = if rst.title.is_empty() {
                "Nothing playing".to_owned()
            } else {
                rst.title.clone()
            };
            (t, format!("Controlling {pname}"))
        } else if let Some(ref ls) = live_stream {
            (ls.title.clone(), format!("Streaming from {}", ls.from_name))
        } else if idle {
            (
                "Nothing playing".to_owned(),
                if self.lib.songs.is_empty() {
                    "Choose a music folder".to_owned()
                } else {
                    "Choose a song to start".to_owned()
                },
            )
        } else {
            (
                self.song().text("title").to_owned(),
                self.song().text("artist").to_owned(),
            )
        };
        c.weight("SST Bold").glow_label(
            73.,
            y - 10.,
            205.,
            15.,
            mix(WHITE, GOLD, bar_feel.glow * 0.55),
            GOLD,
            bar_feel.glow,
            &title_str,
            false,
        );
        c.weight("SST Medium").glow_label(
            73.,
            y + 9.,
            205.,
            13.,
            if remote.is_some() || live_stream.is_some() {
                GOLD
            } else {
                mix(DIM, mix(WHITE, GOLD, 0.4), bar_feel.glow * 0.55)
            },
            GOLD,
            bar_feel.glow * 0.55,
            &sub_str,
            false,
        );
        let play_feel = c.glass(318., y, 21., true);
        self.play_glyph(
            c,
            318.,
            y,
            c.p.ctx()
                .animate_bool_with_time(Id::new("play"), self.effective_playing(), 0.34),
            0.66 + play_feel.bounce * 0.04,
        );
        if play_feel.clicked || c.hit(290., y - 28., 56., 56.) {
            self.toggle();
        } else if c.hit(8., y - 30., 274., 60.) {
            if remote.is_some() || live_stream.is_some() {
                self.goto(Now);
            } else if self.lib.songs.is_empty() {
                self.choose_folder();
            } else if idle {
                self.goto(Library);
            } else {
                self.goto(Now);
            }
        }
    }
    fn pill(&self, c: &Canvas, x: f32, y: f32, w: f32, h: f32, text: &str) -> bool {
        let feel = c.lens(x + w / 2., y + h / 2., w, h / 2., false);
        let col = mix(WHITE, GOLD, feel.glow * 0.58);
        c.glow_text(
            x + w / 2.,
            y + h / 2.,
            14.,
            col,
            GOLD,
            feel.glow,
            text,
        );
        feel.clicked
    }
}

#[cfg(test)]
mod polish_tests {
    use super::*;
    #[test]
    fn sfnt_validator_accepts_embedded_sst_and_rejects_junk() {
        assert!(valid_sfnt_face(include_bytes!("../assets/fonts/SSTRg.TTF"), 0));
        assert!(!valid_sfnt_face(include_bytes!("../assets/fonts/SSTRg.TTF"), 1));
        assert!(!valid_sfnt_face(b"not a font", 0));
        // Synthetic valid TTC header with 2 OTTO faces
        let mut ttc = Vec::new();
        ttc.extend_from_slice(b"ttcf");
        ttc.extend_from_slice(&[0, 1, 0, 0]);
        ttc.extend_from_slice(&2u32.to_be_bytes());
        ttc.extend_from_slice(&20u32.to_be_bytes());
        ttc.extend_from_slice(&24u32.to_be_bytes());
        ttc.extend_from_slice(b"OTTO");
        ttc.extend_from_slice(&[0x00, 0x01, 0x00, 0x00]);
        assert!(valid_sfnt_face(&ttc, 0));
        assert!(valid_sfnt_face(&ttc, 1));
        assert!(!valid_sfnt_face(&ttc, 2));
    }
    #[test]
    fn scroll_physics_damps_and_clamps_cleanly() {
        let ctx = Context::default();
        let mut s = ScrollPhysics {
            offset: 100.,
            vel: 1000.,
            ..Default::default()
        };
        for _ in 0..90 {
            let _ = s.step(&ctx, false, false, 1., 500., 1.);
        }
        assert!(s.offset >= 100. && s.offset <= 500.);
        assert!(s.vel.abs() < 1000.);

        // Verify VelocityTracker computes accurate high-speed fling velocity ignoring trailing pause < 90ms
        let mut vt = ScrollPhysics::default();
        vt.samples[0] = (1.000, 32.);
        vt.samples[1] = (1.016, 36.);
        vt.samples[2] = (1.032, 34.);
        vt.sample_len = 3;
        vt.last_drag = 1.032;
        let v = vt.compute_fling_velocity(1.048);
        assert!(v > 2500. && v <= 7200., "Unexpected fling velocity: {v}");
        // Deliberate stop (>110ms stationary before lift) produces zero fling
        assert_eq!(vt.compute_fling_velocity(1.200), 0.);
    }
    #[test]
    fn saved_sound_setting_json_round_trip() {
        let orig = SavedSoundSetting {
            name: "Walkman Warmth".into(),
            eq_on: true,
            eq_preset: crate::dsp::EqPreset::Relaxed.index(),
            bands: crate::dsp::EqPreset::Relaxed.factory_bands().unwrap(),
            dsee_ultimate: true,
            dc_phase_on: true,
            dc_phase_type: crate::dsp::DcPhaseType::BHigh.index(),
            normalize: true,
            vinyl_on: true,
            vinyl_mode: crate::dsp::VinylMode::Turntable.index(),
        };
        let encoded = orig.to_json();
        let decoded = SavedSoundSetting::from_json(&encoded).expect("valid preset JSON");
        assert_eq!(orig, decoded);
        let summary = decoded.summary_rows();
        assert_eq!(summary.len(), 5);
        assert!(summary[0].1.contains("Relaxed"));
        assert!(summary[2].1.contains("Type B HIGH"));
        assert!(summary[4].1.contains("Turntable"));
    }
    #[test]
    fn background_deck_shuffle_repeat_and_skip_work_in_background() {
        let mut d = BackgroundDeck::default();
        d.order = vec![0, 1, 2, 3];
        d.original = vec![0, 1, 2, 3];
        d.index = 1;
        for id in 0..4 {
            d.tracks.insert(
                id,
                BgTrackInfo {
                    id,
                    path: PathBuf::from(format!("t{id}.flac")),
                    bits: 24,
                    title: format!("Track {id}"),
                    artist: "Artist".into(),
                    album: "Album".into(),
                    format: "FLAC".into(),
                    duration: 180.0,
                    cover_path: PathBuf::new(),
                },
            );
        }
        // Reversible shuffle keeps current track (id=1) active at index 0
        d.toggle_shuffle();
        assert!(d.shuffled);
        assert_eq!(d.current_id(), Some(1));
        assert!(d.queue_dirty);
        d.toggle_shuffle();
        assert!(!d.shuffled);
        assert_eq!(d.order, vec![0, 1, 2, 3]);
        assert_eq!(d.current_id(), Some(1));

        // Repeat cycles Off (0) -> All (1) -> Once (2) -> Off (0)
        d.cycle_repeat();
        assert_eq!(d.repeat, 1);
        d.cycle_repeat();
        assert_eq!(d.repeat, 2);
        // Repeat Once repeats same track on auto-advance (from_end=true)
        assert_eq!(d.step_next(true).unwrap().id, 1);
        // Manual Next skips forward even in Repeat Once
        assert_eq!(d.step_next(false).unwrap().id, 2);
        d.cycle_repeat();
        assert_eq!(d.repeat, 0);
    }
    #[test]
    fn crossfade_tail_and_gapless_preload_never_double_advance_or_skip_track() {
        let mut d = BackgroundDeck::default();
        d.order = vec![10, 11, 12]; // 10=Rapp Snitch Knishes, 11=Private Eyes, 12=Out of Touch
        d.original = vec![10, 11, 12];
        d.index = 0;
        d.preload_index = 0;
        for id in [10, 11, 12] {
            d.tracks.insert(
                id,
                BgTrackInfo {
                    id,
                    path: PathBuf::from(format!("t{id}.flac")),
                    bits: 24,
                    title: format!("Track {id}"),
                    artist: "Artist".into(),
                    album: "Album".into(),
                    format: "FLAC".into(),
                    duration: 200.0,
                    cover_path: PathBuf::new(),
                },
            );
        }
        // Track 10 starts as generation G1
        let g1 = d.bump_generation();

        // 1) Without crossfade: preloading next track (11) at EOF must NOT mutate live track (10) early
        let pre = d.preload_next_for_gen(g1).unwrap();
        assert_eq!(pre.id, 11);
        assert_eq!(d.current_id(), Some(10));
        assert!(d.live_id.is_none());
        assert!(!d.queue_dirty);
        // Only when audio reaches boundary does commit_track_live switch to 11
        let (live_info, _, _) = d.commit_track_live_for_gen(g1, 11).unwrap();
        assert_eq!(live_info.id, 11);
        assert_eq!(d.current_id(), Some(11));

        // 2) With crossfade: reset to Track 10 (g_a), then crossfade advances to Track 11 (g_b)
        d.index = 0;
        d.preload_index = 0;
        d.live_id = None;
        d.queue_dirty = false;
        let g_a = d.bump_generation();
        // Crossfade starts Track 11 -> index becomes 1 and generation bumps to g_b
        d.index = 1;
        let g_b = d.bump_generation();
        assert_ne!(g_a, g_b);
        // Stale Track 10 crossfade tail hitting EOF MUST NOT advance to Track 12 or hijack UI!
        assert!(d.preload_next_for_gen(g_a).is_none());
        assert!(d.commit_track_live_for_gen(g_a, 12).is_none());
        assert_eq!(d.current_id(), Some(11));
        assert!(d.live_id.is_none());
        // Meanwhile active Track 11 (g_b) cleanly preloads Track 12 when IT reaches EOF
        assert_eq!(d.preload_next_for_gen(g_b).unwrap().id, 12);
    }
    #[test]
    fn last_played_progress_persists_matches_path_and_stays_empty_on_first_launch() {
        let make_song = |path: &str, dur: f64| Song {
            path: PathBuf::from(path),
            info: json!({ "title": path, "artist": "Artist", "album": "Album", "duration": dur, "bits": 24 }),
            cover: PathBuf::new(),
            words: None,
            favorite: false,
            offset: 0.0,
            cached_label: "FLAC".into(),
        };
        let songs = vec![
            make_song("/music/a.flac", 210.0),
            make_song("/music/b.mp3", 185.0),
            make_song("/music/c.dsf", 300.0),
        ];

        // 1) Fresh launch (no last_played / null) returns None -> nothing playing!
        assert!(parse_last_played(&json!({}), &songs).is_none());
        assert!(parse_last_played(&json!({"last_played": null}), &songs).is_none());
        assert_eq!(encode_last_played(false, &songs, 1, 42.5, false, 0), Value::Null);

        // 2) Active session encodes exact path, id, position, shuffled, repeat and restores paused
        let encoded = encode_last_played(true, &songs, 1, 94.376, true, 2);
        let settings = json!({ "last_played": encoded });
        let (idx, pos, shuf, rep) = parse_last_played(&settings, &songs).unwrap();
        assert_eq!(idx, 1);
        assert!((pos - 94.38).abs() < 0.02);
        assert!(shuf);
        assert_eq!(rep, 2);

        // 3) Path-first match survives library reordering (b.mp3 moved from index 1 -> index 2)
        let reordered = vec![
            make_song("/music/z.flac", 180.0),
            make_song("/music/a.flac", 210.0),
            make_song("/music/b.mp3", 185.0),
        ];
        let (idx2, pos2, _, _) = parse_last_played(&settings, &reordered).unwrap();
        assert_eq!(idx2, 2);
        assert!((pos2 - 94.38).abs() < 0.02);

        // 4) Position within 0.5s of track end clamps cleanly to 0.0 so reopening starts fresh
        let near_end = encode_last_played(true, &songs, 1, 184.7, false, 0);
        let (_, pos_end, _, _) = parse_last_played(&json!({"last_played": near_end}), &songs).unwrap();
        assert_eq!(pos_end, 0.0);
    }
    #[test]
    fn default_sort_mode_is_a_to_z_across_library_while_preserving_album_and_transfers() {
        assert_eq!(SortMode::default(), SortMode::Title);
        assert!(!SortMode::Title.default_desc());
        assert_eq!(SortMode::Title.pill_label(Library, false), "A–Z");
        assert_eq!(SortMode::Title.pill_label(Library, true), "Z–A");
        for page in [Library, Albums, Artists, Genres, Favorites, HiRes] {
            assert_eq!(SortMode::for_page(page, "")[0], SortMode::Title);
        }
        assert_eq!(SortMode::for_page(Collection, "album")[0], SortMode::TrackNo);
        assert_eq!(SortMode::for_page(Transfers, "")[0], SortMode::Added);
    }
    #[test]
    fn crop_square_cover_fixes_16_9_and_4_3_youtube_thumbnails_without_distorting_squares() {
        use image::{DynamicImage, Rgb, RgbImage};
        // 1) 16:9 1280x720 YouTube cover with teal pillarboxes & white 720x720 center cover
        let mut img16 = RgbImage::from_pixel(160, 90, Rgb([10, 60, 88]));
        for y in 0..90 {
            for x in 35..125 {
                img16.put_pixel(x, y, Rgb([250, 250, 250]));
            }
        }
        let sq16 = crate::library::crop_square_cover(DynamicImage::ImageRgb8(img16));
        assert_eq!((sq16.width(), sq16.height()), (90, 90));
        assert_eq!(sq16.to_rgb8().get_pixel(45, 45).0, [250, 250, 250]);
        assert_eq!(sq16.to_rgb8().get_pixel(2, 45).0, [250, 250, 250]);

        // 2) 4:3 480x360 YouTube hqdefault with 45 px black bars top/bottom & center 270x270 art
        let mut img43 = RgbImage::from_pixel(160, 120, Rgb([2, 2, 2]));
        for y in 15..105 {
            for x in 35..125 {
                img43.put_pixel(x, y, Rgb([220, 180, 90]));
            }
        }
        let sq43 = crate::library::crop_square_cover(DynamicImage::ImageRgb8(img43));
        assert_eq!((sq43.width(), sq43.height()), (90, 90));
        assert_eq!(sq43.to_rgb8().get_pixel(45, 45).0, [220, 180, 90]);

        // 3) Already-square cover stays 100% untouched
        let sq = RgbImage::from_pixel(100, 100, Rgb([12, 34, 56]));
        let out = crate::library::crop_square_cover(DynamicImage::ImageRgb8(sq));
        assert_eq!((out.width(), out.height()), (100, 100));
    }
    #[test]
    fn elrc_sweep_gradient_is_monotonic_smooth_and_bounded() {
        let sweep_x = 120.0f32;
        let blur_span = 46.0f32;
        let sung = views::elrc_sweep_vertex_color(40.0, sweep_x, blur_span, 1.0);
        let mid = views::elrc_sweep_vertex_color(sweep_x, sweep_x, blur_span, 1.0);
        let unsung = views::elrc_sweep_vertex_color(220.0, sweep_x, blur_span, 1.0);
        assert_eq!(sung.a(), 255);
        assert_eq!(unsung.a(), 118);
        assert!(mid.a() < 255 && mid.a() > 118);
        // Smooth monotonic alpha descent across the entire optical blur window
        let mut prev_a = 255u8;
        for step in 0..=64 {
            let vx = (sweep_x - blur_span) + (blur_span * 2.0) * (step as f32 / 64.0);
            let col = views::elrc_sweep_vertex_color(vx, sweep_x, blur_span, 1.0);
            assert!(col.a() <= prev_a, "alpha must not spike at step {step}: {} > {prev_a}", col.a());
            prev_a = col.a();
        }
        // Soft creamy luminance crest near mid-sweep (brighter green/blue than solid GOLD)
        assert!(mid.g() > sung.g() || mid.b() > sung.b());
        // Opacity fade scales cleanly to zero at viewport edges
        assert_eq!(views::elrc_sweep_vertex_color(40.0, sweep_x, blur_span, 0.0).a(), 0);
        // Smart-Object blur underlay fades smoothly from glowing gold behind sung glyphs to transparent ahead
        let blur_sung = views::elrc_blur_underlay_color(40.0, sweep_x, blur_span, 1.0);
        let blur_unsung = views::elrc_blur_underlay_color(220.0, sweep_x, blur_span, 1.0);
        assert_ne!(blur_sung, Color32::TRANSPARENT);
        assert_eq!(blur_unsung, Color32::TRANSPARENT);
    }
    #[test]
    fn lyric_line_holds_highlight_until_next_line_and_drops_only_at_final_end() {
        let lines = vec![
            Line {
                start: 1.0,
                end: 2.5, // Words finish at 2.5s, but next line doesn't start until 5.0s!
                words: vec![(1.0, 1.8, "Hello ".into()), (1.8, 2.5, "world".into())],
            },
            Line {
                start: 5.0,
                end: 7.2,
                words: vec![(5.0, 6.1, "Final ".into()), (6.1, 7.2, "line".into())],
            },
        ];
        // Before first line starts -> not active
        assert!(!views::lyric_line_is_current(&lines, 0, 0, 0.5));
        // During words of line 0 -> active
        assert!(views::lyric_line_is_current(&lines, 0, 0, 1.5));
        // Between end of line 0's words (2.5s) and start of line 1 (5.0s) -> STILL highlighted!
        assert!(views::lyric_line_is_current(&lines, 0, 0, 3.8));
        // Exactly at 5.0s -> switches cleanly to line 1
        assert!(!views::lyric_line_is_current(&lines, 0, 1, 5.0));
        assert!(views::lyric_line_is_current(&lines, 1, 1, 5.0));
        // On the final line: highlighted before end, drops ONLY once past line.end (7.2s)
        assert!(views::lyric_line_is_current(&lines, 1, 1, 7.0));
        assert!(!views::lyric_line_is_current(&lines, 1, 1, 7.3));
    }
    #[test]
    fn shared_queue_advances_continuously_and_respects_repeat_and_shuffle() {
        let make = |qi: usize, sid: usize, owner: &str| crate::connect::RemoteQueueItem {
            queue_index: qi,
            song_id: sid,
            title: format!("Song {sid}"),
            artist: "Artist".into(),
            album: "Album".into(),
            format: "FLAC 96 kHz / 24 bit".into(),
            bits: 24,
            rate: 96000,
            duration_s: 200.0,
            is_current: qi == 0,
            hires: true,
            owner_device_id: owner.into(),
        };
        let mut q = SharedPlayQueue::from_items(
            vec![
                make(0, 0, "pc"),
                make(1, 1, "phone"),
                make(2, 2, "pc"),
            ],
            0,
            false,
            0,
        );
        assert_eq!(q.current().unwrap().song_id, 0);
        assert_eq!(q.step_next(true).unwrap().song_id, 1);
        assert_eq!(q.step_next(true).unwrap().song_id, 2);
        // Repeat Off stops cleanly at end
        assert!(q.step_next(true).is_none());
        // Repeat All wraps continuously back to 0
        q.repeat = 1;
        assert_eq!(q.step_next(true).unwrap().song_id, 0);
        // Repeat Once holds current track on auto-advance (from_end=true), advances on manual Next
        q.repeat = 2;
        assert_eq!(q.step_next(true).unwrap().song_id, 0);
        assert_eq!(q.step_next(false).unwrap().song_id, 1);
        // Prev > 3s restarts current track; Prev <= 3s steps cleanly backwards
        let (restarted, restart_flag) = q.step_prev(5.0).unwrap();
        assert_eq!(restarted.song_id, 1);
        assert!(restart_flag);
        let (prev_item, prev_flag) = q.step_prev(0.5).unwrap();
        assert_eq!(prev_item.song_id, 0);
        assert!(!prev_flag);
        // Shuffle keeps current track pinned at index 0 and unshuffles cleanly
        q.toggle_shuffle();
        assert!(q.shuffled);
        assert_eq!(q.current().unwrap().song_id, 0);
        q.toggle_shuffle();
        assert!(!q.shuffled);
        assert_eq!(q.current().unwrap().song_id, 0);
    }
    #[test]
    fn bg_live_stream_overrides_stale_local_deck_fields() {
        let mut d = BackgroundDeck::default();
        d.order = vec![29];
        d.original = vec![29];
        d.index = 0;
        d.saved_position = 30.0;
        d.tracks.insert(
            29,
            BgTrackInfo {
                id: 29,
                path: PathBuf::from("back_in_black.flac"),
                bits: 24,
                title: "Back In Black".into(),
                artist: "AC/DC".into(),
                album: "Back In Black".into(),
                format: "FLAC  96 kHz / 24 bit".into(),
                duration: 256.0,
                cover_path: PathBuf::new(),
            },
        );
        // Active zero-storage LAN stream must live independently of stale local song 29!
        d.live_stream = Some(BgLiveStream {
            track_id: usize::MAX - 1,
            title: "Gold (2010 Remaster)".into(),
            artist: "Spandau Ballet".into(),
            album: "True".into(),
            format: "FLAC  44.1 kHz / 16 bit".into(),
            duration: 230.0,
            cover_bytes: Some(vec![1, 2, 3, 4]),
            cover_hash: "abcdef0123456789".into(),
            file_name: "gold.flac".into(),
            file_size: 40_000_000,
            from_id: "pc-1".into(),
            from_name: "ACCHANJURINA".into(),
        });
        let ls = d.live_stream.as_ref().unwrap();
        assert_eq!(ls.title, "Gold (2010 Remaster)");
        assert_eq!(ls.track_id, usize::MAX - 1);
        assert_ne!(ls.track_id, d.current_info().unwrap().id);
        assert_eq!(ls.cover_bytes.as_deref(), Some(&[1u8, 2, 3, 4][..]));
    }
}
