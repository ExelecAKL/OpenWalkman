use crate::analysis::Analysis;
use std::sync::{
    atomic::{AtomicU8, Ordering},
    mpsc::{self, Receiver},
    Arc,
};
#[allow(dead_code)]
const PC: bool = cfg!(any(windows, target_os = "linux"));
#[allow(dead_code)]
const MOBILE: bool = cfg!(any(target_os = "android", target_os = "ios"));
fn ease(v: f32) -> f32 {
    let t = v.clamp(0., 1.);
    t * t * t * (10. + t * (-15. + 6. * t))
}
fn job<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx
}
#[derive(Clone, Copy)]
struct Intro {
    black_wait: f32,
    elapsed: f32,
    reveal_elapsed: Option<f32>,
    ready: bool,
    settled: u8,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum SortMode {
    #[default]
    Title,
    Added,
    Artist,
    Album,
    TrackNo,
    Tracks,
    Year,
    Duration,
    Quality,
}

impl SortMode {
    fn for_page(page: Page, group_kind: &str) -> &'static [Self] {
        match page {
            Albums => &[
                Self::Title,
                Self::Added,
                Self::Artist,
                Self::Year,
                Self::Tracks,
                Self::Quality,
            ],
            Artists | Genres => &[Self::Title, Self::Added, Self::Tracks],
            Transfers => &[
                Self::Added,
                Self::Title,
                Self::Artist,
                Self::Album,
                Self::Year,
                Self::Duration,
                Self::Quality,
            ],
            Collection if group_kind == "album" => &[
                Self::TrackNo,
                Self::Title,
                Self::Artist,
                Self::Duration,
                Self::Quality,
                Self::Added,
            ],
            _ => &[
                Self::Title,
                Self::Added,
                Self::Artist,
                Self::Album,
                Self::Year,
                Self::Duration,
                Self::Quality,
            ],
        }
    }
    fn effective(self, page: Page, group_kind: &str) -> Self {
        let valid = Self::for_page(page, group_kind);
        if valid.contains(&self) {
            self
        } else {
            valid[0]
        }
    }
    fn default_desc(self) -> bool {
        matches!(
            self,
            Self::Added | Self::Tracks | Self::Year | Self::Duration | Self::Quality
        )
    }
    fn label(self, page: Page) -> &'static str {
        match self {
            Self::Added => "Recently added",
            Self::Title => match page {
                Albums => "Album name (A–Z)",
                Artists => "Artist name (A–Z)",
                Genres => "Genre name (A–Z)",
                _ => "Title (A–Z)",
            },
            Self::Artist => "Artist",
            Self::Album => "Album",
            Self::TrackNo => "Track number",
            Self::Tracks => "Track count",
            Self::Year => "Release year",
            Self::Duration => "Duration",
            Self::Quality => "Audio quality",
        }
    }
    fn pill_label(self, _page: Page, desc: bool) -> String {
        let arrow = if desc { "↓" } else { "↑" };
        match self {
            Self::Added => if desc { "Added ↓".into() } else { "Added ↑".into() },
            Self::Title => if desc { "Z–A".into() } else { "A–Z".into() },
            Self::Artist => format!("Artist {arrow}"),
            Self::Album => format!("Album {arrow}"),
            Self::TrackNo => format!("Track {arrow}"),
            Self::Tracks => format!("Tracks {arrow}"),
            Self::Year => format!("Year {arrow}"),
            Self::Duration => format!("Length {arrow}"),
            Self::Quality => format!("Quality {arrow}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum AudioFilter {
    #[default]
    All,
    HiRes,
    Lossless,
    Dsd,
    Favorites,
}

impl AudioFilter {
    fn for_page(page: Page) -> &'static [Self] {
        match page {
            Favorites => &[Self::All, Self::HiRes, Self::Lossless, Self::Dsd],
            HiRes => &[Self::All, Self::Dsd, Self::Favorites],
            _ => &[
                Self::All,
                Self::HiRes,
                Self::Lossless,
                Self::Dsd,
                Self::Favorites,
            ],
        }
    }
    fn effective(self, page: Page) -> Self {
        let valid = Self::for_page(page);
        if valid.contains(&self) {
            self
        } else {
            Self::All
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::HiRes => "Hi-Res",
            Self::Lossless => "Lossless",
            Self::Dsd => "DSD",
            Self::Favorites => "Favorites",
        }
    }
    fn matches(self, s: &Song) -> bool {
        match self {
            Self::All => true,
            Self::HiRes => s.info["hires"] == true || s.bits() == 1,
            Self::Lossless => s.bits() > 0,
            Self::Dsd => s.bits() == 1 || s.info["format"].as_str() == Some("DSD"),
            Self::Favorites => s.favorite,
        }
    }
    fn matches_remote(self, item: &crate::connect::RemoteLibraryItem) -> bool {
        let fmt = item.format.to_ascii_uppercase();
        let is_dsd = item.bits == 1 || fmt.contains("DSD");
        match self {
            Self::All => true,
            Self::HiRes => item.hires || is_dsd,
            Self::Lossless => {
                item.bits > 0
                    || is_dsd
                    || fmt.contains("FLAC")
                    || fmt.contains("WAV")
                    || fmt.contains("ALAC")
                    || fmt.contains("AIFF")
            }
            Self::Dsd => is_dsd,
            Self::Favorites => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum BrowseEntry {
    Local(usize),
    Remote(usize),
}

impl BrowseEntry {
    fn local_id(self) -> Option<usize> {
        match self {
            Self::Local(id) => Some(id),
            Self::Remote(_) => None,
        }
    }
}

#[derive(Default)]
struct RowCache {
    key: (u8, usize, u8, bool, u8, String, &'static str, String, u64, u64),
    items: Vec<BrowseEntry>,
    people: Vec<String>,
    counts: Vec<usize>,
    group_labels: Vec<String>,
}

#[derive(Clone)]
struct LyricRowSpan {
    char_start: usize,
    char_end: usize,
    y_min: f32,
    y_max: f32,
    x_min: f32,
    x_max: f32,
}

#[derive(Clone)]
struct LyricLineCache {
    offset: f32,
    galley: std::sync::Arc<text::Galley>,
    height: f32,
    total_chars: usize,
    word_char_counts: Vec<usize>,
    rows: Vec<LyricRowSpan>,
}

#[derive(Default)]
struct LyricCache {
    song_id: usize,
    line_count: usize,
    scale_bits: u32,
    layouts: Vec<LyricLineCache>,
    total: f32,
}

/// Single-authority unified shared queue owned by whichever Walkman is actively outputting audio.
/// Eliminates queue conflicts across local + partner songs, Next/Prev, auto-advance, and handovers.
#[derive(Clone, Debug, Default)]
struct SharedPlayQueue {
    items: Vec<crate::connect::RemoteQueueItem>,
    order: Vec<usize>,
    index: usize,
    shuffled: bool,
    repeat: u8,
    seed: u32,
    rev: u64,
}

impl SharedPlayQueue {
    fn from_items(
        items: Vec<crate::connect::RemoteQueueItem>,
        current_index: usize,
        shuffled: bool,
        repeat: u8,
    ) -> Self {
        let len = items.len();
        let order: Vec<usize> = (0..len).collect();
        let index = if len == 0 { 0 } else { current_index.min(len - 1) };
        Self {
            items,
            order,
            index,
            shuffled,
            repeat: repeat.min(2),
            seed: 4711,
            rev: 1,
        }
    }

    fn current(&self) -> Option<&crate::connect::RemoteQueueItem> {
        let slot = *self.order.get(self.index)?;
        self.items.get(slot)
    }

    fn ordered_items(&self) -> Vec<crate::connect::RemoteQueueItem> {
        self.order
            .iter()
            .enumerate()
            .filter_map(|(qi, &slot)| {
                let mut it = self.items.get(slot)?.clone();
                it.queue_index = qi;
                it.is_current = qi == self.index;
                Some(it)
            })
            .collect()
    }

    fn shuffle_order(&mut self) {
        if self.order.len() < 2 {
            return;
        }
        let idx = self.index.min(self.order.len() - 1);
        self.order.swap(0, idx);
        self.index = 0;
        let mut r = self.seed.max(1);
        for i in (2..self.order.len()).rev() {
            r ^= r << 13;
            r ^= r >> 17;
            r ^= r << 5;
            self.order.swap(i, 1 + (r as usize % i));
        }
        self.seed = r.max(1);
    }

    fn toggle_shuffle(&mut self) {
        let cur_slot = self.order.get(self.index).copied();
        self.shuffled = !self.shuffled;
        if self.shuffled {
            self.shuffle_order();
        } else {
            self.order = (0..self.items.len()).collect();
            if let Some(cs) = cur_slot {
                self.index = cs.min(self.order.len().saturating_sub(1));
            }
        }
        self.rev = self.rev.wrapping_add(1);
    }

    fn cycle_repeat(&mut self) {
        self.repeat = (self.repeat + 1) % 3;
        self.rev = self.rev.wrapping_add(1);
    }

    fn step_next(&mut self, from_end: bool) -> Option<crate::connect::RemoteQueueItem> {
        if self.order.is_empty() {
            return None;
        }
        let next_idx = if from_end && self.repeat == 2 {
            self.index
        } else if self.index + 1 < self.order.len() {
            self.index + 1
        } else if !from_end || self.repeat == 1 {
            if self.shuffled && self.order.len() > 2 {
                self.shuffle_order();
                self.order.rotate_left(1);
            }
            0
        } else {
            return None;
        };
        self.index = next_idx;
        self.rev = self.rev.wrapping_add(1);
        self.current().cloned()
    }

    fn step_prev(&mut self, cur_sec: f64) -> Option<(crate::connect::RemoteQueueItem, bool)> {
        if self.order.is_empty() {
            return None;
        }
        if cur_sec > 3.0 {
            return self.current().cloned().map(|it| (it, true));
        }
        self.index = if self.index > 0 {
            self.index - 1
        } else {
            self.order.len() - 1
        };
        self.rev = self.rev.wrapping_add(1);
        self.current().cloned().map(|it| (it, false))
    }

    fn select_queue_index(&mut self, qi: usize) -> Option<crate::connect::RemoteQueueItem> {
        if qi >= self.order.len() {
            return None;
        }
        self.index = qi;
        self.rev = self.rev.wrapping_add(1);
        self.current().cloned()
    }
}
#[derive(Clone, Copy, Debug)]
struct QueueDrag {
    from: usize,
    target: usize,
    grab_offset_y: f32,
    drag_y: f32,
    lift_t: f32,
}

#[derive(Default, Clone, Copy)]
struct ScrollPhysics {
    offset: f32,
    vel: f32,
    target: Option<f32>,
    last_drag: f64,
    dragging: bool,
    braked: bool,
    samples: [(f64, f32); 8],
    sample_len: usize,
    sample_idx: usize,
}
impl ScrollPhysics {
    fn reset(&mut self) {
        self.offset = 0.;
        self.vel = 0.;
        self.target = None;
        self.last_drag = 0.;
        self.dragging = false;
        self.braked = false;
        self.sample_len = 0;
        self.sample_idx = 0;
    }
    fn is_moving(&self) -> bool {
        self.vel.abs() > 6. || self.target.is_some()
    }
    /// Computes weighted touch-fling velocity (dp/s) over the trailing 90 ms sample window,
    /// matching Android VelocityTracker / iOS UIScrollView behavior (ignores tiny lift-off pauses).
    fn compute_fling_velocity(&self, now: f64) -> f32 {
        if self.sample_len == 0 {
            return 0.;
        }
        // If finger sat completely still for > 110 ms before lift, treat as a deliberate stop (no fling).
        if now - self.last_drag > 0.110 {
            return 0.;
        }
        let mut total_dy = 0.0f32;
        let mut t_min = f64::MAX;
        let mut t_max = f64::MIN;
        let mut count = 0usize;
        for i in 0..self.sample_len {
            let (ts, dy) = self.samples[i];
            if now - ts <= 0.105 {
                total_dy += dy;
                t_min = t_min.min(ts);
                t_max = t_max.max(ts);
                count += 1;
            }
        }
        if count == 0 {
            return 0.;
        }
        // Span at least 16 ms so a single-frame flick computes realistic velocity without dividing by ~0.
        let span = (t_max - t_min).max(0.016) as f32;
        let v = total_dy / span;
        let max_v = if MOBILE { 7200. } else { 4200. };
        if v.abs() < 45. {
            0.
        } else {
            v.clamp(-max_v, max_v)
        }
    }
    fn step(
        &mut self,
        ctx: &Context,
        inside: bool,
        held: bool,
        scale: f32,
        max_scroll: f32,
        now: f64,
    ) -> f32 {
        let max_scroll = max_scroll.max(0.);
        let (wheel, drag_dy, just_pressed, dt) = ctx.input(|i| {
            (
                i.smooth_scroll_delta.y,
                if held { i.pointer.delta().y } else { 0. },
                i.pointer.primary_pressed(),
                i.stable_dt.clamp(0.001, 0.05),
            )
        });
        // Preserve PC mouse-wheel scrolling 100% untouched.
        if inside && wheel.abs() > 0.01 {
            let base = self.target.unwrap_or(self.offset);
            self.target = Some((base - wheel / scale).clamp(0., max_scroll));
            self.vel = 0.;
        }
        // Capture drag ownership on press inside viewport so sliding thumb past top/bottom header never aborts scroll.
        if just_pressed && inside {
            self.braked = self.vel.abs() > 140.;
            self.dragging = true;
            self.vel = 0.;
            self.target = None;
            self.sample_len = 0;
            self.sample_idx = 0;
        }
        if !held {
            if self.dragging {
                self.vel = self.compute_fling_velocity(now);
                self.dragging = false;
            }
            self.braked = false;
        } else if !self.dragging && inside && drag_dy.abs() > 0.01 {
            // Secondary drag entry (e.g., programmatic or touch drag starting mid-frame).
            self.dragging = true;
            self.vel = 0.;
            self.target = None;
            self.sample_len = 0;
            self.sample_idx = 0;
        }

        if self.dragging && held {
            self.target = None;
            if drag_dy.abs() > 0.01 {
                let delta = -drag_dy / scale;
                self.offset += delta;
                self.samples[self.sample_idx] = (now, delta);
                self.sample_idx = (self.sample_idx + 1) % self.samples.len();
                self.sample_len = (self.sample_len + 1).min(self.samples.len());
                self.last_drag = now;
            }
        } else if let Some(target) = self.target {
            let diff = target - self.offset;
            if diff.abs() < 0.35 {
                self.offset = target;
                self.target = None;
            } else {
                self.offset += diff * (1. - (-19. * dt).exp());
                ctx.request_repaint();
            }
        } else if self.vel.abs() > 6. {
            // Native mobile deceleration (k = 2.15/s ~ iOS UIScrollView / Android OverScroller);
            // crisp controlled decay on desktop click-drag (k = 3.4/s).
            let friction = if MOBILE { 2.15 } else { 3.4 };
            self.offset += self.vel * dt;
            self.vel *= (-friction * dt).exp();
            if self.vel.abs() <= 6. {
                self.vel = 0.;
            } else {
                ctx.request_repaint();
            }
        } else {
            self.vel = 0.;
        }
        let clamped = self.offset.clamp(0., max_scroll);
        if (clamped - self.offset).abs() > 0.05 {
            self.vel = 0.;
            self.target = None;
        }
        self.offset = clamped;
        self.offset
    }
}
#[derive(Clone, Debug, PartialEq)]
struct SavedSoundSetting {
    name: String,
    eq_on: bool,
    eq_preset: usize,
    bands: [f32; 10],
    dsee_ultimate: bool,
    dc_phase_on: bool,
    dc_phase_type: usize,
    normalize: bool,
    vinyl_on: bool,
    vinyl_mode: usize,
}

impl SavedSoundSetting {
    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "eq_on": self.eq_on,
            "eq_preset": self.eq_preset,
            "bands": self.bands,
            "dsee_ultimate": self.dsee_ultimate,
            "dc_phase_on": self.dc_phase_on,
            "dc_phase_type": self.dc_phase_type,
            "normalize": self.normalize,
            "vinyl_on": self.vinyl_on,
            "vinyl_mode": self.vinyl_mode,
        })
    }
    fn from_json(v: &Value) -> Option<Self> {
        let name = v.get("name")?.as_str()?.trim().to_owned();
        if name.is_empty() {
            return None;
        }
        let mut bands = [0.0f32; 10];
        if let Some(arr) = v.get("bands").and_then(|x| x.as_array()) {
            for (dst, src) in bands.iter_mut().zip(arr) {
                *dst = (src.as_f64().unwrap_or(0.0) as f32).clamp(-10.0, 10.0);
            }
        }
        Some(Self {
            name,
            eq_on: v.get("eq_on").and_then(|x| x.as_bool()).unwrap_or(false),
            eq_preset: v.get("eq_preset").and_then(|x| x.as_u64()).unwrap_or(0).min(7) as usize,
            bands,
            dsee_ultimate: v.get("dsee_ultimate").and_then(|x| x.as_bool()).unwrap_or(false),
            dc_phase_on: v.get("dc_phase_on").and_then(|x| x.as_bool()).unwrap_or(false),
            dc_phase_type: v.get("dc_phase_type").and_then(|x| x.as_u64()).unwrap_or(1).min(5) as usize,
            normalize: v.get("normalize").and_then(|x| x.as_bool()).unwrap_or(false),
            vinyl_on: v.get("vinyl_on").and_then(|x| x.as_bool()).unwrap_or(false),
            vinyl_mode: v.get("vinyl_mode").and_then(|x| x.as_u64()).unwrap_or(0).min(3) as usize,
        })
    }
    fn summary_rows(&self) -> Vec<(&'static str, String)> {
        let eq_val = if self.eq_on {
            format!("On · {}", crate::dsp::EqPreset::from_index(self.eq_preset).label())
        } else {
            "Off".into()
        };
        let dsee_val = if self.dsee_ultimate { "On" } else { "Off" }.into();
        let dc_val = if self.dc_phase_on {
            format!("On · {}", crate::dsp::DcPhaseType::from_index(self.dc_phase_type).label())
        } else {
            "Off".into()
        };
        let dyn_val = if self.normalize { "On" } else { "Off" }.into();
        let vinyl_val = if self.vinyl_on {
            format!("On · {}", crate::dsp::VinylMode::from_index(self.vinyl_mode).label())
        } else {
            "Off".into()
        };
        vec![
            ("Equalizer", eq_val),
            ("DSEE Ultimate™", dsee_val),
            ("DC Phase Linearizer", dc_val),
            ("Dynamic Normalizer", dyn_val),
            ("Vinyl Processor", vinyl_val),
        ]
    }
}

#[derive(Clone, Debug)]
enum PlaylistDialog {
    Create { name: String, add_song: Option<usize> },
    Rename { idx: usize, name: String },
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct BgTrackInfo {
    id: usize,
    path: PathBuf,
    bits: u16,
    title: String,
    artist: String,
    album: String,
    format: String,
    duration: f64,
    cover_path: PathBuf,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct BgLiveStream {
    track_id: usize,
    title: String,
    artist: String,
    album: String,
    format: String,
    duration: f64,
    cover_bytes: Option<Vec<u8>>,
    cover_hash: String,
    file_name: String,
    file_size: u64,
    from_id: String,
    from_name: String,
}

struct BackgroundDeck {
    order: Vec<usize>,
    original: Vec<usize>,
    index: usize,
    preload_index: usize,
    active_gen: u64,
    repeat: u8,
    shuffled: bool,
    seed: u32,
    saved_position: f64,
    saved_opts: Options,
    tracks: HashMap<usize, BgTrackInfo>,
    live_stream: Option<BgLiveStream>,
    live_id: Option<usize>,
    live_index: Option<usize>,
    queue_dirty: bool,
    bg_volume_dirty: Option<u8>,
}

impl Default for BackgroundDeck {
    fn default() -> Self {
        Self {
            order: vec![],
            original: vec![],
            index: 0,
            preload_index: 0,
            active_gen: 1,
            repeat: 0,
            shuffled: false,
            seed: 4711,
            saved_position: 0.0,
            saved_opts: Options::default(),
            tracks: HashMap::new(),
            live_stream: None,
            live_id: None,
            live_index: None,
            queue_dirty: false,
            bg_volume_dirty: None,
        }
    }
}

impl BackgroundDeck {
    fn current_id(&self) -> Option<usize> {
        self.order.get(self.index).copied()
    }
    fn current_info(&self) -> Option<BgTrackInfo> {
        let id = self.current_id()?;
        self.tracks.get(&id).cloned()
    }
    fn bump_generation(&mut self) -> u64 {
        self.active_gen = self.active_gen.wrapping_add(1);
        self.preload_index = self.index;
        self.active_gen
    }
    fn shuffle_order(&mut self) {
        if self.order.len() < 2 {
            return;
        }
        let idx = self.index.min(self.order.len() - 1);
        self.order.swap(0, idx);
        self.index = 0;
        self.preload_index = 0;
        let mut r = self.seed.max(1);
        for i in (2..self.order.len()).rev() {
            r ^= r << 13;
            r ^= r >> 17;
            r ^= r << 5;
            self.order.swap(i, 1 + (r as usize % i));
        }
        self.seed = r.max(1);
    }
    fn toggle_shuffle(&mut self) {
        let cur = self.current_id();
        self.shuffled = !self.shuffled;
        if self.shuffled {
            self.shuffle_order();
        } else if !self.original.is_empty() {
            self.order = self.original.clone();
            if let Some(tid) = cur {
                if let Some(pos) = self.order.iter().position(|&x| x == tid) {
                    self.index = pos;
                    self.preload_index = pos;
                }
            }
        }
        self.queue_dirty = true;
    }
    fn set_shuffle(&mut self, want: bool) {
        if self.shuffled != want {
            self.toggle_shuffle();
        }
    }
    fn cycle_repeat(&mut self) {
        self.repeat = (self.repeat + 1) % 3;
        self.queue_dirty = true;
    }
    fn set_repeat(&mut self, mode: u8) {
        self.repeat = mode.min(2);
        self.queue_dirty = true;
    }
    /// Preloads the next gapless track ahead of EOF WITHOUT mutating the live visible
    /// track (`index`, `live_id`, `queue_dirty`). Only commits at the exact audio boundary
    /// via `commit_track_live` — and refuses any stale/crossfade-tail generation!
    fn preload_next_for_gen(&mut self, gen: u64) -> Option<BgTrackInfo> {
        if self.active_gen != gen || self.order.is_empty() {
            return None;
        }
        let next_idx = if self.repeat == 2 {
            self.preload_index
        } else if self.preload_index + 1 < self.order.len() {
            self.preload_index + 1
        } else if self.repeat == 1 {
            if self.shuffled && self.order.len() > 2 {
                self.shuffle_order();
                self.order.rotate_left(1);
            }
            0
        } else {
            return None;
        };
        let next_id = *self.order.get(next_idx)?;
        self.preload_index = next_idx;
        self.tracks.get(&next_id).cloned()
    }
    /// Commits a preloaded track when its first sample actually becomes audible (`played >= boundary`).
    /// Ignores stale/crossfade-tail generations completely!
    fn commit_track_live_for_gen(&mut self, gen: u64, new_id: usize) -> Option<(BgTrackInfo, bool, u8)> {
        if self.active_gen != gen {
            return None;
        }
        self.live_id = Some(new_id);
        self.saved_position = 0.0;
        if let Some(pos) = self.order.iter().position(|&x| x == new_id) {
            self.index = pos;
            self.live_index = Some(pos);
        }
        self.queue_dirty = true;
        let info = self.tracks.get(&new_id).cloned()?;
        Some((info, self.shuffled, self.repeat))
    }
    fn step_next(&mut self, from_end: bool) -> Option<BgTrackInfo> {
        if self.order.is_empty() {
            return None;
        }
        let next_idx = if from_end && self.repeat == 2 {
            self.index
        } else if self.index + 1 < self.order.len() {
            self.index + 1
        } else if !from_end || self.repeat == 1 {
            if self.shuffled && self.order.len() > 2 {
                self.shuffle_order();
                self.order.rotate_left(1);
            }
            0
        } else {
            return None;
        };
        let next_id = *self.order.get(next_idx)?;
        self.index = next_idx;
        self.preload_index = next_idx;
        self.saved_position = 0.0;
        self.live_id = Some(next_id);
        self.live_index = Some(next_idx);
        self.queue_dirty = true;
        self.tracks.get(&next_id).cloned()
    }
    fn step_prev(&mut self, cur_sec: f64) -> Option<(BgTrackInfo, f64)> {
        if self.order.is_empty() {
            return None;
        }
        let target_idx = if cur_sec > 3.0 {
            self.index
        } else if self.index > 0 {
            self.index - 1
        } else {
            self.order.len() - 1
        };
        let target_id = *self.order.get(target_idx)?;
        self.index = target_idx;
        self.preload_index = target_idx;
        self.saved_position = 0.0;
        self.live_id = Some(target_id);
        self.live_index = Some(target_idx);
        self.queue_dirty = true;
        Some((self.tracks.get(&target_id)?.clone(), 0.0))
    }
    fn select_queue_index(&mut self, qi: usize) -> Option<BgTrackInfo> {
        let id = *self.order.get(qi)?;
        let info = self.tracks.get(&id)?.clone();
        self.index = qi;
        self.preload_index = qi;
        self.saved_position = 0.0;
        self.live_id = Some(id);
        self.live_index = Some(qi);
        self.queue_dirty = true;
        Some(info)
    }
    fn select_track_id(&mut self, id: usize) -> Option<BgTrackInfo> {
        let info = self.tracks.get(&id)?.clone();
        if let Some(qi) = self.order.iter().position(|&x| x == id) {
            self.index = qi;
            self.preload_index = qi;
            self.live_index = Some(qi);
        }
        self.saved_position = 0.0;
        self.live_id = Some(id);
        self.queue_dirty = true;
        Some(info)
    }
}

struct Shell {
    ready: bool,
    wide: bool,
    folders: Vec<PathBuf>,
    scan: Option<Receiver<Result<Vec<Song>, String>>>,
    scanned: usize,
    last_scan: f64,
    history: Vec<Page>,
    menu: Page,
    back: bool,
    sound_tab: usize,
    sound_tab_at: f64,
    sound_tab_dir: f32,
    intro: Option<Intro>,
    ambience: crate::ambience::Ambience,
    sfx: crate::sfx::Settings,
    pulse_serial: u8,
    deck_action_at: Option<f64>,
    fx: TextureHandle,
    dial_tex: Option<TextureHandle>,
    row_cache: RowCache,
    lyric_cache: LyricCache,
    list_rev: u64,
    scroll_main: ScrollPhysics,
    scroll_dev: ScrollPhysics,
    scroll_lyric: ScrollPhysics,
    drag_origin: Option<Pos2>,
    dragged: bool,
    album_drag_start: Option<Pos2>,
    album_drag_x: f32,
    album_drag_vel: f32,
    album_swipe_lock: bool,
    bench: Vec<f32>,
    latch: f32,
    latch_pos: Option<Pos2>,
    latch_radius: f32,
    taps: std::collections::VecDeque<(Pos2, f64)>,
    idle: f32,
    last_input: f64,
    carbon: TextureHandle,
    #[allow(dead_code)]
    mark: TextureHandle,
    header: TextureHandle,
    header_blur: BlurredTexture,
    text_blurs: std::sync::Arc<std::sync::Mutex<TextBlurCache>>,
    next_read: f64,
    timer: Option<f64>,
    portrait: crate::artwork::Portrait,
    artist_art: crate::artist_art::ArtistArt,
    catalog: Option<PathBuf>,
    fade_secs: u8,
    tail: Option<(Player, f64)>,
    control_end: f32,
    settings_end: f32,
    fx_end: f32,
    eq_preset: crate::dsp::EqPreset,
    eq_custom1: [f32; 10],
    eq_custom2: [f32; 10],
    eq_selected_band: usize,
    saved_presets: [Option<SavedSoundSetting>; 3],
    preset_modal: bool,
    preset_detail: Option<usize>,
    preset_renaming: Option<(usize, String)>,
    song_menu: Option<(usize, Option<usize>)>,
    playlist_picker_song: Option<usize>,
    playlist_menu: Option<usize>,
    playlist_dialog: Option<PlaylistDialog>,
    artist_picker: Option<Vec<String>>,
    sort_modal: Option<Page>,
    update_modal: bool,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    quit_modal: bool,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    quit_outro: Option<f32>,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    quit_ready: bool,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    esc_hold_secs: f32,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    esc_hold_consumed: bool,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    esc_was_down: bool,
    last_autosave_at: f64,
    last_autosave_pos: f64,
    modal_t: f32,
    modal_closing: bool,
    update_info: Option<crate::updater::ReleaseInfo>,
    update_status: crate::updater::UpdateState,
    update_check_rx: Option<Receiver<Result<Option<crate::updater::ReleaseInfo>, String>>>,
    update_dl_rx: Option<Receiver<crate::updater::DownloadProgress>>,
    update_auto_checked: bool,
    update_manual_check: bool,
    update_prompted: bool,
    update_pulse_t: f32,
    info_song: Option<usize>,
    info_deep: Option<(usize, Value)>,
    info_end: f32,
    hold_row: Option<(usize, Option<usize>, f64, Pos2)>,
    hold_consumed: bool,
    queue_drag: Option<QueueDrag>,
    queue_drop_settle: Option<(usize, f32)>,
    fullscreen: bool,
    pending_fullscreen_frames: u8,
    bg_deck: std::sync::Arc<std::sync::Mutex<BackgroundDeck>>,
    media_wake: std::sync::Arc<(std::sync::Mutex<u64>, std::sync::Condvar)>,
    media_sync_key: (usize, bool, usize, bool, u8),
    #[cfg(windows)]
    win_media: Option<crate::win_media::MediaBridge>,
    ceiling: u8,
    drag: bool,
    group: (&'static str, String),
    lists: Vec<(String, Vec<PathBuf>)>,
    counts: Option<(usize, [usize; 8])>,
    sort: SortMode,
    sort_desc: bool,
    audio_filter: AudioFilter,
    search: String,
    searching: bool,
    analysis: Option<(usize, Receiver<Result<Analysis, String>>)>,
    graph: Option<(usize, Analysis)>,
    #[cfg(any(windows, target_os = "android"))]
    headset: Option<crate::xm::Headset>,
    #[cfg(any(windows, target_os = "android"))]
    headset_session: Option<crate::xm::HeadsetSession>,
    #[cfg(any(windows, target_os = "android"))]
    headset_idle_since: Option<f64>,
    #[cfg(any(windows, target_os = "android"))]
    nc_opt_modal: bool,
    #[cfg(any(windows, target_os = "android"))]
    nc_opt_phase: Option<crate::xm::OptimizerStatus>,
    #[cfg(any(windows, target_os = "android"))]
    nc_opt_running: bool,
    #[cfg(any(windows, target_os = "android"))]
    nc_opt_done: bool,
    #[cfg(any(windows, target_os = "android"))]
    nc_opt_err: String,
    #[cfg(any(windows, target_os = "android"))]
    nc_opt_started_at: f64,
    status: String,
    ports: Vec<String>,
    ports_job: Option<Receiver<(String, Vec<String>)>>,
    endpoint: String,
    request: Option<Receiver<Result<String, String>>>,
    #[cfg(any(windows, target_os = "linux"))]
    disc: Vec<crate::disc::Track>,
    #[cfg(any(windows, target_os = "linux"))]
    toc: Option<Receiver<Result<Vec<crate::disc::Track>, String>>>,
    cd_job: Option<Receiver<std::io::Result<PathBuf>>>,
    cd_status: String,
    #[cfg(target_os = "android")]
    onboarding_perms_asked: bool,
    font_rx: Option<Receiver<FontDefinitions>>,
    tape_skin: TapeSkin,
    tape_vol_keys: bool,
    #[cfg(target_os = "android")]
    tape_vol_capture_synced: bool,
    #[cfg(target_os = "android")]
    tape_resume_gen: i32,
    tape_rocker: TapeRocker,
    tape_ff_rocker_held: bool,
    tape_rew_rocker_held: bool,
    tape_door_open: bool,
    tape_door_t: f32,
    tape_carousel_x: f32,
    tape_carousel_target: f32,
    tape_carousel_vel: f32,
    tape_carousel_dragging: bool,
    tape_reel_top_ang: f32,
    tape_reel_bot_ang: f32,
    tape_reel_vel: f32,
    tape_play_t: f32,
    tape_stop_t: f32,
    tape_ff_t: f32,
    tape_rew_t: f32,
    tape_ff_kick: f32,
    tape_rew_kick: f32,
    tape_vol_visual: f32,
    tape_ribbon_phase: f32,
    tape_hotline_t: f32,
    tape_hotline_active: bool,
    tape_hotline_prev_vol: Option<u8>,
    #[cfg(any(windows, target_os = "android"))]
    tape_hotline_prev_noise: Option<crate::xm::Noise>,
    tape_ff_held_since: Option<f64>,
    tape_rew_held_since: Option<f64>,
    tape_scrub_dir: i8,
    tape_scrub_held_secs: f32,
    tape_scrub_haptic_accum: f32,
    tape_scrub_streaming: bool,
    tape_wind_end: bool,
    tape_vol_dragging: bool,
    #[cfg(windows)]
    gamepad: crate::win_gamepad::GamepadHost,
    #[cfg(windows)]
    gamepad_snap: crate::win_gamepad::GamepadSnapshot,
    #[cfg(windows)]
    gamepad_mode: bool,
    #[cfg(windows)]
    gamepad_prev_buttons: u32,
    #[cfg(windows)]
    gamepad_nav_dir: Option<GamepadDir>,
    #[cfg(windows)]
    gamepad_nav_next: f64,
    #[cfg(windows)]
    gamepad_vol_accum: f32,
    #[cfg(windows)]
    gamepad_seek_cooldown: f64,
    #[cfg(windows)]
    gamepad_circle_hold: f32,
    #[cfg(windows)]
    gamepad_circle_consumed: bool,
    #[cfg(windows)]
    gamepad_lightbar_sync: bool,
    #[cfg(windows)]
    gamepad_haptics: bool,
    #[cfg(windows)]
    gamepad_confirm_pending: bool,
    #[cfg(windows)]
    gamepad_clear_focus_next: bool,
    connect: Arc<crate::connect::ConnectHost>,
    connect_enabled: bool,
    connect_device_id: String,
    connect_device_name: String,
    connect_trusted: Vec<crate::connect::TrustedPeer>,
    connect_selected_peer: Option<String>,
    connect_peer_states: HashMap<String, (crate::connect::RemotePlaybackState, std::time::Instant)>,
    connect_peer_covers: HashMap<String, (String, TextureHandle)>,
    connect_peer_library: (String, String, u64, Vec<crate::connect::RemoteLibraryItem>),
    connect_remote_queue: (String, Vec<crate::connect::RemoteQueueItem>, usize),
    connect_shared_queue: Option<SharedPlayQueue>,
    connect_manual_ip: String,
    connect_manual_open: bool,
    connect_consent_queue: std::collections::VecDeque<crate::connect::IncomingConsent>,
    connect_active_output: Option<(String, String, String, u16)>,
    connect_linked_peer: Option<(String, String, String, u16)>,
    connect_incoming_stream: Option<IncomingLiveStream>,
    connect_send_picker: Option<(Vec<usize>, String)>,
    connect_last_state_push: f64,
    connect_last_lib_rev: u64,
    connect_last_queue_rev: u64,
    connect_stream_end_handled: u64,
    connect_swap_gen: u64,
    connect_swap_grace: Option<(String, std::time::Instant, String, bool)>,
    connect_end: f32,
    lyric_smooth_pos: f64,
    lyric_smooth_at: f64,
}
impl Shell {
    fn new(ctx: &Context, lib: &Library, opts: &mut Options) -> Self {
        let saved = &lib.settings;
        let sfx = crate::sfx::Settings::load(saved);
        sfx.apply();
        let ceiling = saved["ceiling"].as_u64().unwrap_or(120).min(120) as u8;
        opts.volume = Some(Arc::new(AtomicU8::new(
            saved["volume"].as_u64().unwrap_or(120).min(ceiling as u64) as u8,
        )));
        opts.device = saved["device"].as_str().unwrap_or("").into();
        let mut eq_preset = crate::dsp::EqPreset::Off;
        let mut eq_custom1 = [0.0f32; 10];
        let mut eq_custom2 = [0.0f32; 10];
        let mut saved_presets: [Option<SavedSoundSetting>; 3] = [None, None, None];
        if let Some(sa) = saved.get("sound_adjustment").filter(|v| v.is_object()) {
            opts.fx.eq_on = sa["eq_on"] == true;
            eq_preset = crate::dsp::EqPreset::from_index(
                sa["eq_preset"].as_u64().unwrap_or(0) as usize,
            );
            if let Some(arr) = sa["custom1"].as_array() {
                for (d, s) in eq_custom1.iter_mut().zip(arr) {
                    *d = (s.as_f64().unwrap_or(0.0) as f32).clamp(-10.0, 10.0);
                }
            }
            if let Some(arr) = sa["custom2"].as_array() {
                for (d, s) in eq_custom2.iter_mut().zip(arr) {
                    *d = (s.as_f64().unwrap_or(0.0) as f32).clamp(-10.0, 10.0);
                }
            }
            opts.fx.dsee_ultimate = sa["dsee_ultimate"] == true;
            opts.fx.dc_phase_on = sa["dc_phase_on"] == true;
            opts.fx.dc_phase_type = crate::dsp::DcPhaseType::from_index(
                sa["dc_phase_type"].as_u64().unwrap_or(1) as usize,
            );
            opts.fx.normalize = sa["normalize"] == true;
            opts.fx.vinyl_on = sa["vinyl_on"] == true;
            opts.fx.vinyl_mode = crate::dsp::VinylMode::from_index(
                sa["vinyl_mode"].as_u64().unwrap_or(0) as usize,
            );
            opts.fx.clear_audio_plus = sa["clear_audio_plus"] == true;
            opts.fx.dsd_remastering = sa["dsd_remastering"] == true;
            opts.fx.listening = sa["listening"].as_u64().unwrap_or(0).min(2) as usize;
            if let Some(arr) = sa["saved_presets"].as_array() {
                for (slot, item) in saved_presets.iter_mut().zip(arr) {
                    *slot = SavedSoundSetting::from_json(item);
                }
            }
        } else {
            // Backward-compatible migration from legacy `fx: [phase, vinyl, normalize, listening]`
            let legacy_phase = saved["fx"][0].as_u64().unwrap_or_default().min(3) as usize;
            opts.fx.dc_phase_on = legacy_phase > 0;
            opts.fx.dc_phase_type = match legacy_phase {
                1 => crate::dsp::DcPhaseType::ALow,
                3 => crate::dsp::DcPhaseType::AHigh,
                _ => crate::dsp::DcPhaseType::AStandard,
            };
            let legacy_vinyl = saved["fx"][1].as_u64().unwrap_or_default().min(4) as usize;
            opts.fx.vinyl_on = legacy_vinyl > 0;
            opts.fx.vinyl_mode = crate::dsp::VinylMode::from_index(legacy_vinyl.saturating_sub(1));
            opts.fx.normalize = saved["fx"][2] == true;
            opts.fx.listening = saved["fx"][3].as_u64().unwrap_or_default().min(2) as usize;
            if opts.bands.iter().any(|&b| b.abs() > 0.01) {
                opts.fx.eq_on = true;
                eq_custom1 = opts.bands;
                eq_preset = crate::dsp::EqPreset::Custom1;
            }
        }
        let mut pixels = Vec::with_capacity(192 * 192);
        for y in 0..192u32 {
            for x in 0..192u32 {
                let u = x + y;
                let v = x + 192 - y;
                let alt = ((u / 8 + v / 8) % 2) == 0;
                let strand = if alt { u % 8 } else { v % 8 };
                let grain = (x * 6037 + y * 4211 + x * y * 71) % 5;
                let value = ([0, 2, 3, 6, 5, 3, 2, 0][strand as usize] + grain) as u8;
                pixels.push(if alt {
                    Color32::from_rgba_premultiplied(value / 2, value / 2, value / 2, 4)
                } else {
                    Color32::from_black_alpha(2 * value)
                });
            }
        }
        let carbon = ctx.load_texture(
            "Carbon weave",
            ColorImage {
                size: [192, 192],
                pixels,
            },
            TextureOptions::LINEAR_REPEAT,
        );
        let im = image::load_from_memory(include_bytes!("../res/mipmap-xxxhdpi/ic_launcher.png"))
            .unwrap()
            .into_rgba8();
        let mark = ctx.load_texture(
            "WM",
            ColorImage::from_rgba_unmultiplied([192, 192], &im),
            TextureOptions::LINEAR,
        );
        let mut saved_folders: Vec<PathBuf> = saved["folders"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(PathBuf::from))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(legacy) = saved["folder"].as_str().map(PathBuf::from) {
            if !saved_folders.contains(&legacy) {
                saved_folders.push(legacy);
            }
        }
        #[cfg(target_os = "android")]
        saved_folders.retain(|p| !p.to_string_lossy().contains("/Android/data/"));
        #[cfg(target_os = "android")]
        let (media_wake, bg_deck) = {
            let host = android_audio_host();
            (host.media_wake.clone(), host.bg_deck.clone())
        };
        #[cfg(not(target_os = "android"))]
        let (media_wake, bg_deck) = (
            std::sync::Arc::new((
                std::sync::Mutex::new(0u64),
                std::sync::Condvar::new(),
            )),
            std::sync::Arc::new(std::sync::Mutex::new(BackgroundDeck::default())),
        );
        #[cfg(windows)]
        let win_media = crate::win_media::MediaBridge::start(media_wake.clone());
        #[cfg(windows)]
        let gamepad_lightbar_sync = saved["gamepad_lightbar_sync"].as_bool().unwrap_or(true);
        #[cfg(windows)]
        let gamepad_haptics = saved["gamepad_haptics"].as_bool().unwrap_or(true);
        #[cfg(windows)]
        let gamepad =
            crate::win_gamepad::GamepadHost::start(gamepad_lightbar_sync, gamepad_haptics);
        let connect_enabled = saved["connect_enabled"].as_bool().unwrap_or(true);
        let connect_device_id = saved["connect_device_id"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(crate::connect::generate_device_id);
        let connect_device_name = {
            let raw = saved["connect_device_name"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(crate::connect::local_device_name);
            #[cfg(windows)]
            let cleaned = raw
                .strip_suffix(" (PC)")
                .map(str::to_owned)
                .unwrap_or(raw);
            #[cfg(not(windows))]
            let cleaned = raw;
            cleaned
        };
        let connect_trusted: Vec<crate::connect::TrustedPeer> = saved["connect_trusted"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(crate::connect::TrustedPeer::from_json)
                    .collect()
            })
            .unwrap_or_default();
        let preview_mode = std::env::var_os("WM_PREVIEW").is_some();
        let connect_save_dir = saved_folders
            .first()
            .cloned()
            .unwrap_or_else(|| lib.folder.join("Music"))
            .join("Walkman Connect");
        let connect_fallback_save_dir = lib.folder.join("Music").join("Walkman Connect");
        let connect_wake_ctx = ctx.clone();
        let wake_cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || connect_wake_ctx.request_repaint());
        let connect_cfg = crate::connect::ConnectConfig {
            device_id: connect_device_id.clone(),
            device_name: connect_device_name.clone(),
            app_version: crate::updater::APP_VERSION.to_owned(),
            enabled: connect_enabled && !preview_mode,
            trusted_peers: connect_trusted.clone(),
            save_dir: connect_save_dir,
            fallback_save_dir: connect_fallback_save_dir,
            cast_cache_dir: lib.folder.join("cast_cache"),
            remote_cover_path: lib.folder.join("connect_remote_cover.img"),
            tcp_port: if preview_mode {
                0
            } else {
                crate::connect::DEFAULT_TCP_PORT
            },
            enable_udp_discovery: !preview_mode,
            media_wake: (!preview_mode).then(|| media_wake.clone()),
        };
        #[cfg(target_os = "android")]
        let connect = {
            let host = android_audio_host();
            let mut slot = host.connect.lock().unwrap();
            if let Some(existing) = slot.as_ref() {
                existing.set_on_wake(wake_cb);
                existing.set_enabled(connect_enabled && !preview_mode);
                existing.clone()
            } else {
                let created = Arc::new(crate::connect::ConnectHost::start(connect_cfg, wake_cb));
                *slot = Some(created.clone());
                created
            }
        };
        #[cfg(not(target_os = "android"))]
        let connect = Arc::new(crate::connect::ConnectHost::start(connect_cfg, wake_cb));
        Self {
            ready: saved["setup"].as_bool().unwrap_or(false),
            wide: false,
            folders: saved_folders,
            scan: None,
            scanned: 0,
            last_scan: 0.,
            history: vec![],
            menu: Now,
            back: false,
            sound_tab: 0,
            sound_tab_at: -2.,
            sound_tab_dir: 1.,
            ambience: crate::ambience::Ambience::new(saved["ambience"] != false),
            sfx,
            pulse_serial: 0,
            deck_action_at: None,
            intro: if std::env::var_os("WM_PREVIEW").is_none() {
                Some(Intro {
                    black_wait: 0.,
                    elapsed: 0.,
                    reveal_elapsed: None,
                    ready: false,
                    settled: 0,
                })
            } else {
                None
            },
            fx: build_fx_atlas(ctx),
            dial_tex: None,
            row_cache: Default::default(),
            lyric_cache: Default::default(),
            list_rev: 1,
            scroll_main: Default::default(),
            scroll_dev: Default::default(),
            scroll_lyric: Default::default(),
            drag_origin: None,
            dragged: false,
            album_drag_start: None,
            album_drag_x: 0.,
            album_drag_vel: 0.,
            album_swipe_lock: false,
            bench: vec![],
            latch: 0.,
            latch_pos: None,
            latch_radius: 72.,
            taps: Default::default(),
            idle: 0.,
            last_input: 0.,
            carbon,
            mark,
            header: {
                let im = image::load_from_memory(include_bytes!("../assets/mark.png"))
                    .unwrap()
                    .into_rgba8();
                ctx.load_texture(
                    "Walkman gold",
                    ColorImage::from_rgba_unmultiplied(
                        [im.width() as usize, im.height() as usize],
                        &im,
                    ),
                    TextureOptions::LINEAR,
                )
            },
            header_blur: {
                let im = image::load_from_memory(include_bytes!("../assets/mark.png"))
                    .unwrap()
                    .into_rgba8();
                build_blurred_texture(
                    ctx,
                    "Walkman gold",
                    &im,
                    im.width() as usize,
                    im.height() as usize,
                    0.095,
                )
            },
            text_blurs: std::sync::Arc::new(std::sync::Mutex::new(TextBlurCache::default())),
            next_read: 0.,
            timer: None,
            portrait: Default::default(),
            artist_art: crate::artist_art::ArtistArt::new(&lib.folder, ctx.clone()),
            catalog: saved["catalog"].as_str().map(PathBuf::from),
            fade_secs: match saved["crossfade"].as_u64() {
                Some(n @ (2 | 4 | 6)) => n as u8,
                _ => 0,
            },
            tail: None,
            control_end: 760.,
            settings_end: 1180.,
            fx_end: 1120.,
            eq_preset,
            eq_custom1,
            eq_custom2,
            eq_selected_band: 5,
            saved_presets,
            preset_modal: false,
            preset_detail: None,
            preset_renaming: None,
            song_menu: None,
            playlist_picker_song: None,
            playlist_menu: None,
            playlist_dialog: None,
            artist_picker: None,
            sort_modal: None,
            update_modal: false,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            quit_modal: false,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            quit_outro: None,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            quit_ready: false,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            esc_hold_secs: 0.0,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            esc_hold_consumed: false,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            esc_was_down: false,
            last_autosave_at: 0.0,
            last_autosave_pos: 0.0,
            modal_t: 0.,
            modal_closing: false,
            update_info: None,
            update_status: crate::updater::UpdateState::Idle,
            update_check_rx: None,
            update_dl_rx: None,
            update_auto_checked: false,
            update_manual_check: false,
            update_prompted: false,
            update_pulse_t: 0.,
            info_song: None,
            info_deep: None,
            info_end: 720.,
            hold_row: None,
            hold_consumed: false,
            queue_drag: None,
            queue_drop_settle: None,
            fullscreen: PC && std::env::var_os("WM_PREVIEW").is_none(),
            pending_fullscreen_frames: if PC && std::env::var_os("WM_PREVIEW").is_none() {
                2
            } else {
                0
            },
            bg_deck,
            media_wake,
            media_sync_key: (usize::MAX, false, 0, false, 0),
            #[cfg(windows)]
            win_media,
            ceiling,
            drag: false,
            group: ("album", String::new()),
            lists: serde_json::from_value(saved["lists"].clone()).unwrap_or_default(),
            counts: None,
            sort: SortMode::Title,
            sort_desc: false,
            audio_filter: AudioFilter::All,
            search: String::new(),
            searching: false,
            analysis: None,
            graph: None,
            #[cfg(any(windows, target_os = "android"))]
            headset: None,
            #[cfg(any(windows, target_os = "android"))]
            headset_session: None,
            #[cfg(any(windows, target_os = "android"))]
            headset_idle_since: None,
            #[cfg(any(windows, target_os = "android"))]
            nc_opt_modal: false,
            #[cfg(any(windows, target_os = "android"))]
            nc_opt_phase: None,
            #[cfg(any(windows, target_os = "android"))]
            nc_opt_running: false,
            #[cfg(any(windows, target_os = "android"))]
            nc_opt_done: false,
            #[cfg(any(windows, target_os = "android"))]
            nc_opt_err: String::new(),
            #[cfg(any(windows, target_os = "android"))]
            nc_opt_started_at: 0.,
            status: String::new(),
            ports: vec![],
            ports_job: None,
            endpoint: String::new(),
            request: None,
            #[cfg(any(windows, target_os = "linux"))]
            disc: vec![],
            #[cfg(any(windows, target_os = "linux"))]
            toc: None,
            cd_job: None,
            cd_status: "Insert an audio CD and scan the drive.".into(),
            #[cfg(target_os = "android")]
            onboarding_perms_asked: false,
            font_rx: None,
            tape_skin: saved["tape_skin"]
                .as_str()
                .map(TapeSkin::from_key)
                .unwrap_or(TapeSkin::Auto),
            tape_vol_keys: saved["tape_vol_keys"].as_bool().unwrap_or(true),
            #[cfg(target_os = "android")]
            tape_vol_capture_synced: false,
            #[cfg(target_os = "android")]
            tape_resume_gen: -1,
            tape_rocker: TapeRocker::default(),
            tape_ff_rocker_held: false,
            tape_rew_rocker_held: false,
            tape_door_open: false,
            tape_door_t: 0.0,
            tape_carousel_x: 2.0,
            tape_carousel_target: 2.0,
            tape_carousel_vel: 0.0,
            tape_carousel_dragging: false,
            tape_reel_top_ang: 0.0,
            tape_reel_bot_ang: 0.45,
            tape_reel_vel: 0.0,
            tape_play_t: 0.0,
            tape_stop_t: 0.0,
            tape_ff_t: 0.0,
            tape_rew_t: 0.0,
            tape_ff_kick: 0.0,
            tape_rew_kick: 0.0,
            tape_vol_visual: saved["volume"].as_u64().unwrap_or(120).min(ceiling as u64) as f32 / ceiling.max(1) as f32,
            tape_ribbon_phase: 0.0,
            tape_hotline_t: 0.0,
            tape_hotline_active: false,
            tape_hotline_prev_vol: None,
            #[cfg(any(windows, target_os = "android"))]
            tape_hotline_prev_noise: None,
            tape_ff_held_since: None,
            tape_rew_held_since: None,
            tape_scrub_dir: 0,
            tape_scrub_held_secs: 0.0,
            tape_scrub_haptic_accum: 0.0,
            tape_scrub_streaming: false,
            tape_wind_end: false,
            tape_vol_dragging: false,
            #[cfg(windows)]
            gamepad,
            #[cfg(windows)]
            gamepad_snap: Default::default(),
            #[cfg(windows)]
            gamepad_mode: false,
            #[cfg(windows)]
            gamepad_prev_buttons: 0,
            #[cfg(windows)]
            gamepad_nav_dir: None,
            #[cfg(windows)]
            gamepad_nav_next: 0.0,
            #[cfg(windows)]
            gamepad_vol_accum: 0.0,
            #[cfg(windows)]
            gamepad_seek_cooldown: 0.0,
            #[cfg(windows)]
            gamepad_circle_hold: 0.0,
            #[cfg(windows)]
            gamepad_circle_consumed: false,
            #[cfg(windows)]
            gamepad_lightbar_sync,
            #[cfg(windows)]
            gamepad_haptics,
            #[cfg(windows)]
            gamepad_confirm_pending: false,
            #[cfg(windows)]
            gamepad_clear_focus_next: false,
            connect,
            connect_enabled,
            connect_device_id,
            connect_device_name,
            connect_trusted,
            connect_selected_peer: None,
            connect_peer_states: HashMap::new(),
            connect_peer_covers: HashMap::new(),
            connect_peer_library: (String::new(), String::new(), 0, Vec::new()),
            connect_remote_queue: (String::new(), Vec::new(), 0),
            connect_shared_queue: None,
            connect_manual_ip: String::new(),
            connect_manual_open: false,
            connect_consent_queue: Default::default(),
            connect_active_output: None,
            connect_linked_peer: None,
            connect_incoming_stream: None,
            connect_send_picker: None,
            connect_last_state_push: -10.0,
            connect_last_lib_rev: 0,
            connect_last_queue_rev: 0,
            connect_stream_end_handled: 0,
            connect_swap_gen: 0,
            connect_swap_grace: None,
            connect_end: 620.0,
            lyric_smooth_pos: 0.0,
            lyric_smooth_at: 0.0,
        }
    }
}
impl App {
    fn volume(&self) -> u8 {
        self.opts.volume.as_ref().unwrap().load(Ordering::Relaxed)
    }
    fn set_volume_local(&mut self, n: u8) {
        if self.opts.exclusive {
            self.notice("Use the amplifier volume in exclusive mode");
            return;
        }
        self.opts
            .volume
            .as_ref()
            .unwrap()
            .store(n.min(self.shell.ceiling), Ordering::Relaxed);
    }
    fn set_volume(&mut self, n: u8) {
        if self.shell.connect_active_output.is_some() {
            let clamped = n.min(120);
            self.optimistic_remote_update(|s| s.volume = clamped);
            self.shell
                .connect
                .send_session_cmd(crate::connect::RemoteCmd::SetVolume { volume: clamped });
            return;
        }
        self.set_volume_local(n);
    }
    fn can_exclusive(&self) -> bool {
        self.volume() == 120
            && self.shell.ceiling == 120
            && !self.opts.device.starts_with("ASIO · ")
    }
    fn back(&mut self) {
        if matches!(self.page, Home | Welcome) {
            return;
        }
        let page =
            self.shell
                .history
                .pop()
                .unwrap_or(if self.page == Now { Library } else { Home });
        self.change_page(page, true);
    }
    fn change_page(&mut self, page: Page, back: bool) {
        self.from_page = self.page;
        self.page = page;
        self.shell.back = back;
        self.shell.last_input = self.time;
        self.scroll = 0.;
        self.shell.scroll_main.reset();
        self.shell.album_drag_start = None;
        self.shell.album_drag_x = 0.;
        self.shell.album_drag_vel = 0.;
        self.shell.album_swipe_lock = false;
        self.navigated = self.time;
        self.until = 0.;
        self.manual_until = 0.;
        self.shell.drag = false;
        self.shell.searching = false;
        #[cfg(windows)]
        {
            self.shell.gamepad_clear_focus_next = true;
        }
        self.entered();
    }
    fn open_sound(&mut self, tab: usize) {
        let target = tab.min(2);
        if self.page == Sound && self.shell.sound_tab == target {
            return;
        }
        self.shell.sound_tab_dir = if target >= self.shell.sound_tab { 1. } else { -1. };
        self.shell.sound_tab = target;
        self.shell.sound_tab_at = self.time;
        self.scroll = 0.;
        self.shell.scroll_main.reset();
        if self.page == Sound {
            if target == 2 {
                self.shell.status.clear();
                self.refresh_control();
            }
        } else {
            self.goto(Sound);
        }
    }
    fn entered(&mut self) {
        if matches!(self.page, Info | Devices) {
            self.codec.clear()
        }
        if self.page == Spectrum
            && !self.lib.songs.is_empty()
            && self.shell.graph.as_ref().map(|v| v.0) != Some(self.id)
        {
            let t = self.song();
            let (p, d, b) = (t.path.clone(), t.duration(), t.bits());
            self.shell.status.clear();
            self.shell.graph = None;
            self.shell.analysis = Some((self.id, job(move || crate::analysis::analyze(&p, d, b))));
        }
        if self.page == Headphones || (self.page == Sound && self.shell.sound_tab == 2) {
            self.shell.status.clear();
            self.refresh_control();
        }
        if self.page == Devices {
            self.shell.status.clear();
            self.shell.scroll_dev.reset();
            if self.shell.ports_job.is_none() {
                let configured = self.opts.device.clone();
                self.shell.ports_job = Some(job(move || {
                    let ep = if !configured.is_empty() {
                        configured
                    } else {
                        #[cfg(target_os = "android")]
                        {
                            crate::android_bt::active_output_name()
                        }
                        #[cfg(not(target_os = "android"))]
                        {
                            crate::playback::default_device()
                        }
                    };
                    (ep, crate::playback::devices())
                }));
            }
        }
        if self.page == Settings {
            self.shell.endpoint = self.active_output_label();
        }
    }
    fn active_output_label(&self) -> String {
        if !self.opts.device.is_empty() {
            return self.opts.device.clone();
        }
        #[cfg(target_os = "android")]
        {
            crate::android_bt::active_output_name()
        }
        #[cfg(not(target_os = "android"))]
        {
            crate::playback::default_device()
        }
    }
    fn finish_setup(&mut self) {
        self.shell.ambience.reveal();
        self.shell.intro = Some(Intro {
            black_wait: 1.20,
            elapsed: 3.73,
            reveal_elapsed: Some(0.),
            ready: true,
            settled: 4,
        });
        self.shell.ready = true;
        self.change_page(Home, false);
        self.save();
    }
    fn add_music_folder(&mut self, dir: PathBuf) {
        if !self.shell.folders.contains(&dir) {
            self.shell.folders.push(dir);
        }
        if self.page == Welcome || !self.shell.ready {
            self.finish_setup();
        } else {
            self.save();
        }
        self.shell.scan = None;
        self.scan(true);
    }
    fn remove_music_folder(&mut self, idx: usize) {
        if idx < self.shell.folders.len() {
            self.shell.folders.remove(idx);
            self.shell.scan = None;
            self.save();
            self.notice("Removed folder from watch list");
        }
    }
    fn choose_folder(&mut self) {
        #[cfg(target_os = "android")]
        {
            if !crate::android_bt::has_audio_permission()
                || !crate::android_bt::has_bluetooth_permission()
            {
                crate::android_bt::request_onboarding_permissions();
            }
            if let Err(e) = crate::android_bt::launch_system_folder_picker() {
                self.notice(e);
            }
            return;
        }
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        {
            if let Some(picked) = rfd::FileDialog::new()
                .set_title("Choose music folders")
                .pick_folders()
            {
                let mut added_any = false;
                for p in picked {
                    if !self.shell.folders.contains(&p) {
                        self.shell.folders.push(p);
                        added_any = true;
                    }
                }
                if added_any || !self.shell.folders.is_empty() {
                    if self.page == Welcome {
                        self.finish_setup();
                    }
                    self.save();
                    self.shell.scan = None;
                    self.scan(true);
                }
            }
        }
        #[cfg(target_os = "ios")]
        {
            let p = self.lib.folder.join("Music");
            self.add_music_folder(p);
        }
    }
    fn scan(&mut self, manual: bool) {
        if self.shell.scan.is_some() || self.shell.folders.is_empty() {
            return;
        }
        self.shell.scanned = 0;
        self.shell.last_scan = self.time;
        self.shell.scan = Some(crate::folders::scan_all(
            self.shell.folders.clone(),
            self.lib.folder.clone(),
            self.lib.songs.iter().map(|s| s.path.clone()).collect(),
        ));
        if manual {
            self.notice("Looking for music…")
        }
    }
    fn pump_fonts(&mut self, ctx: &Context) {
        if let Some(rx) = &self.shell.font_rx {
            match rx.try_recv() {
                Ok(defs) => {
                    ctx.set_fonts(defs);
                    self.shell.lyric_cache.song_id = usize::MAX;
                    self.shell.font_rx = None;
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(_) => self.shell.font_rx = None,
            }
        }
    }
    fn tasks(&mut self, ctx: &Context) {
        self.pump_fonts(ctx);
        self.pump_connect(ctx);
        if self.shell.artist_art.poll() {
            ctx.request_repaint();
        }
        #[cfg(target_os = "android")]
        while let Some(dir) = crate::android_bt::poll_picked_folder() {
            self.add_music_folder(dir);
        }
        if let Some(until) = self.shell.timer {
            if until <= self.time {
                self.shell.ambience.sleep();
                self.stop_player();
                self.shell.timer = None;
                self.sync_os_media(true);
                self.notice("Sleep timer finished");
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64((until - self.time).min(15.)))
            }
        }
        let device_view = self.page == Headphones || (self.page == Sound && self.shell.sound_tab == 2);
        if device_view && self.time > self.shell.next_read {
            self.shell.next_read = self.time + 4.0;
            self.shell.endpoint = self.active_output_label();
        }
        #[cfg(any(windows, target_os = "android"))]
        {
            let keep_live = device_view
                || self.page == Tape
                || self.shell.nc_opt_modal
                || self.shell.nc_opt_running;
            let preview = std::env::var("WM_PREVIEW").ok();
            if keep_live {
                self.shell.headset_idle_since = None;
                if matches!(preview.as_deref(), Some("xm-demo" | "nc-opt")) {
                    if self.shell.headset.is_none() {
                        self.shell.headset = Some(crate::xm::demo());
                        self.codec = "LDAC".into();
                    }
                } else if preview.is_none() {
                    self.ensure_headset_session(ctx);
                }
            } else if self.shell.headset_session.is_some() {
                let since = *self.shell.headset_idle_since.get_or_insert(self.time);
                if self.time - since >= 8.0 {
                    // Release Bluetooth RFCOMM cleanly 8s after leaving Sound -> Device
                    self.shell.headset_session = None;
                    self.shell.headset_idle_since = None;
                }
            }
        }
        if self.time - self.shell.last_scan > 5.
            && !self.shell.folders.is_empty()
            && !self.motion_preview
        {
            self.scan(false)
        }
        let mut waiting = false;
        if let Some(rx) = self.shell.scan.take() {
            match rx.try_recv() {
                Ok(Ok(songs)) => {
                    let was_empty = self.lib.songs.is_empty();
                    for song in songs {
                        if !self.lib.songs.iter().any(|t| t.path == song.path) {
                            self.lib.songs.push(song);
                            self.shell.scanned += 1;
                            self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                        }
                    }
                    if was_empty && !self.lib.songs.is_empty() {
                        let items: Vec<usize> = (0..self.lib.songs.len()).collect();
                        self.id = 0;
                        self.prev = 0;
                        self.q = self.queue.update(&json!({
                            "op": "load",
                            "items": items,
                            "id": 0,
                        }));
                        self.lines = self.song().lyrics();
                    }
                    self.shell.scan = Some(rx);
                    waiting = true;
                }
                Ok(Err(e)) => self.notice(e),
                Err(mpsc::TryRecvError::Empty) => {
                    self.shell.scan = Some(rx);
                    waiting = true;
                }
                Err(_) => {
                    if self.shell.scanned > 0 {
                        if !self.has_player() && !self.lib.songs.is_empty() {
                            let cur_path = self
                                .has_session
                                .then(|| self.lib.songs.get(self.id).map(|s| s.path.clone()))
                                .flatten();
                            let items: Vec<usize> = (0..self.lib.songs.len()).collect();
                            if !self.has_session {
                                if let Some((rid, rpos, rshuf, rrep)) =
                                    parse_last_played(&self.lib.settings, &self.lib.songs)
                                {
                                    self.id = rid;
                                    self.position = rpos;
                                    self.has_session = true;
                                    self.q = self.queue.update(&json!({
                                        "op": "restore",
                                        "items": items,
                                        "id": rid,
                                        "repeat": rrep,
                                        "shuffled": rshuf,
                                    }));
                                    self.lines = self.song().lyrics();
                                    self.sync_bg_deck();
                                } else {
                                    self.q = self.queue.update(&json!({
                                        "op": "load",
                                        "items": items,
                                        "id": 0,
                                    }));
                                }
                            } else {
                                let id = cur_path
                                    .and_then(|p| self.lib.songs.iter().position(|s| s.path == p))
                                    .unwrap_or_else(|| self.id.min(self.lib.songs.len() - 1));
                                let saved_pos = self.position;
                                let shuf = self.q["shuffled"] == true;
                                let rep = self.q["repeat"].as_u64().unwrap_or(0);
                                self.id = id;
                                self.q = self.queue.update(&json!({
                                    "op": "restore",
                                    "items": items,
                                    "id": id,
                                    "repeat": rep,
                                    "shuffled": shuf,
                                }));
                                self.position = saved_pos;
                                self.lines = self.song().lyrics();
                                self.sync_bg_deck();
                            }
                        }
                        self.save();
                        self.notice(format!("Added {} tracks", self.shell.scanned));
                    } else if self.page == Folder {
                        self.notice("Music folder is up to date");
                    }
                }
            }
        }
        if let Some((id, r)) = &self.shell.analysis {
            waiting = true;
            if let Ok(data) = r.try_recv() {
                let id = *id;
                self.shell.analysis = None;
                match data {
                    Ok(g) => self.shell.graph = Some((id, g)),
                    Err(e) => self.shell.status = e,
                }
            }
        }
        #[cfg(any(windows, target_os = "android"))]
        {
            let mut events = Vec::new();
            if let Some(session) = &self.shell.headset_session {
                while let Some(ev) = session.try_recv() {
                    events.push(ev);
                }
            }
            for ev in events {
                use crate::xm::{OptEvent, OptimizerStatus, SessionEvent};
                match ev {
                    SessionEvent::State(h) => {
                        self.codec = h.codec.unwrap_or("").into();
                        self.shell.headset = Some(h);
                    }
                    SessionEvent::WriteFailed { headset, reason } => {
                        self.codec = headset.codec.unwrap_or("").into();
                        self.shell.headset = Some(headset);
                        self.notice(reason);
                    }
                    SessionEvent::Disconnected(_) => {
                        if !self.shell.nc_opt_running {
                            self.codec.clear();
                            self.shell.headset = None;
                        }
                    }
                    SessionEvent::Opt(opt_ev) => match opt_ev {
                        OptEvent::Phase(st) => {
                            self.shell.nc_opt_phase = Some(st);
                            self.shell.nc_opt_running = st.is_active();
                            self.shell.nc_opt_done = false;
                            self.shell.nc_opt_err.clear();
                        }
                        OptEvent::Measured {
                            personal,
                            barometric_atm,
                        } => {
                            if let Some(opt) =
                                self.shell.headset.as_mut().and_then(|h| h.optimizer.as_mut())
                            {
                                if personal.is_some() {
                                    opt.personal_measured = personal;
                                }
                                if barometric_atm.is_some() {
                                    opt.barometric_atm = barometric_atm;
                                }
                            }
                        }
                        OptEvent::Completed(h) => {
                            self.codec = h.codec.unwrap_or("").into();
                            self.shell.headset = Some(h);
                            self.shell.nc_opt_running = false;
                            self.shell.nc_opt_done = true;
                            self.shell.nc_opt_phase = Some(OptimizerStatus::OptimizerEnd);
                            self.shell.nc_opt_err.clear();
                        }
                        OptEvent::Cancelled => {
                            self.shell.nc_opt_running = false;
                            self.shell.nc_opt_done = false;
                            self.shell.nc_opt_phase = Some(OptimizerStatus::Idle);
                        }
                        OptEvent::Error(e) => {
                            self.shell.nc_opt_running = false;
                            self.shell.nc_opt_done = false;
                            self.shell.nc_opt_err = e;
                        }
                    },
                }
            }
        }
        if let Some(rx) = &self.shell.ports_job {
            waiting = true;
            match rx.try_recv() {
                Ok((ep, ports)) => {
                    self.shell.endpoint = ep;
                    self.shell.ports = ports;
                    self.shell.ports_job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(_) => self.shell.ports_job = None,
            }
        }
        if let Some(rx) = &self.shell.request {
            waiting = true;
            if let Ok(s) = rx.try_recv() {
                self.shell.status = s.unwrap_or_else(|s| s);
                self.shell.request = None;
                self.codec.clear();
            }
        }
        #[cfg(any(windows, target_os = "linux"))]
        if let Some(rx) = &self.shell.toc {
            waiting = true;
            if let Ok(answer) = rx.try_recv() {
                self.shell.toc = None;
                match answer {
                    Ok(d) => {
                        self.shell.cd_status =
                            format!("{} tracks   /   44.1 kHz   /   16 bit", d.len());
                        self.shell.disc = d
                    }
                    Err(e) => self.shell.cd_status = e,
                }
            }
        }
        if let Some(rx) = &self.shell.cd_job {
            waiting = true;
            if let Ok(answer) = rx.try_recv() {
                self.shell.cd_job = None;
                match answer {
                    Ok(p) => {
                        self.shell.cd_status = "Track imported".into();
                        self.import(vec![p]);
                    }
                    Err(e) => self.shell.cd_status = e.to_string(),
                }
            }
        }
        self.pump_updates(ctx, &mut waiting);
        if waiting {
            ctx.request_repaint_after(Duration::from_millis(50))
        } else if !self.shell.folders.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(5))
        }
    }
    fn check_for_updates(&mut self, manual: bool) {
        if self.shell.update_check_rx.is_some()
            || matches!(
                self.shell.update_status,
                crate::updater::UpdateState::Downloading { .. }
            )
        {
            return;
        }
        self.shell.update_auto_checked = true;
        self.shell.update_manual_check = manual;
        if manual {
            self.shell.update_status = crate::updater::UpdateState::Checking;
        }
        self.shell.update_check_rx = Some(job(crate::updater::check_latest_release));
    }
    fn start_update_download(&mut self) {
        let Some(info) = self.shell.update_info.clone() else {
            self.check_for_updates(true);
            return;
        };
        if self.shell.update_dl_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let total = info.asset_size;
        std::thread::spawn(move || {
            crate::updater::download_and_launch(info, tx);
        });
        self.shell.update_dl_rx = Some(rx);
        self.shell.update_status = crate::updater::UpdateState::Downloading {
            downloaded: 0,
            total,
        };
        self.shell.update_pulse_t = 0.0;
        self.shell.update_modal = true;
        self.shell.modal_closing = false;
        if self.shell.modal_t < 0.99 {
            self.shell.modal_t = 1.0;
        }
    }
    fn pump_updates(&mut self, ctx: &Context, waiting: &mut bool) {
        if !self.shell.update_auto_checked && std::env::var_os("WM_PREVIEW").is_none() {
            self.check_for_updates(false);
        }
        if let Some(rx) = self.shell.update_check_rx.take() {
            match rx.try_recv() {
                Ok(Ok(Some(info))) => {
                    let manual = self.shell.update_manual_check;
                    self.shell.update_manual_check = false;
                    self.shell.update_info = Some(info.clone());
                    self.shell.update_status = crate::updater::UpdateState::Available(info);
                    if manual {
                        self.shell.update_prompted = true;
                        self.open_update_modal();
                    }
                    ctx.request_repaint();
                }
                Ok(Ok(None)) => {
                    let manual = self.shell.update_manual_check;
                    self.shell.update_manual_check = false;
                    self.shell.update_status = crate::updater::UpdateState::UpToDate;
                    if manual {
                        self.notice(format!(
                            "Walkman v{} is up to date",
                            crate::updater::APP_VERSION
                        ));
                    }
                }
                Ok(Err(e)) => {
                    let manual = self.shell.update_manual_check;
                    self.shell.update_manual_check = false;
                    if manual {
                        self.shell.update_status =
                            crate::updater::UpdateState::Failed(e.clone());
                        self.notice(e);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.shell.update_check_rx = Some(rx);
                    *waiting = true;
                }
                Err(_) => {
                    self.shell.update_manual_check = false;
                }
            }
        }
        // Pre-Home Auto-Update Gate: present the obsidian update modal immediately before entering Home!
        if self.shell.intro.is_none()
            && self.page != Welcome
            && self.shell.update_info.is_some()
            && !self.shell.update_prompted
            && !self.has_modal()
            && std::env::var_os("WM_PREVIEW").is_none()
        {
            self.shell.update_prompted = true;
            self.open_update_modal();
            ctx.request_repaint();
        }
        if let Some(rx) = self.shell.update_dl_rx.take() {
            let mut keep = true;
            let mut close_app = false;
            loop {
                match rx.try_recv() {
                    Ok(crate::updater::DownloadProgress::Bytes { downloaded, total }) => {
                        self.shell.update_status =
                            crate::updater::UpdateState::Downloading { downloaded, total };
                    }
                    Ok(crate::updater::DownloadProgress::ReadyToInstall(_)) => {
                        self.shell.update_status = crate::updater::UpdateState::Installing;
                        close_app = true;
                        keep = false;
                        break;
                    }
                    Ok(crate::updater::DownloadProgress::AndroidInstallerLaunched) => {
                        self.shell.update_status = crate::updater::UpdateState::Installing;
                        keep = false;
                        break;
                    }
                    Ok(crate::updater::DownloadProgress::Error(e)) => {
                        self.shell.update_status = crate::updater::UpdateState::Failed(e);
                        keep = false;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        keep = false;
                        break;
                    }
                }
            }
            if keep {
                self.shell.update_dl_rx = Some(rx);
                *waiting = true;
            }
            if close_app {
                self.save();
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                {
                    self.shell.quit_ready = true;
                }
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
    fn ensure_initial_fullscreen(&mut self, ctx: &Context) {
        if PC && self.shell.pending_fullscreen_frames > 0 {
            self.shell.pending_fullscreen_frames -= 1;
            ctx.request_repaint();
            if self.shell.pending_fullscreen_frames == 0 {
                self.shell.fullscreen = true;
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(true));
            }
        }
    }
    fn navigation(&mut self, ctx: &Context) {
        self.tasks(ctx);
        self.tape_handle_keys(ctx);
        #[cfg(windows)]
        self.pump_gamepad(ctx);
        if PC {
            if self.shell.pending_fullscreen_frames == 0 {
                if let Some(fs) = ctx.input(|i| i.viewport().fullscreen) {
                    self.shell.fullscreen = fs;
                }
            }
            let toggle_fs = ctx.input(|i| {
                i.key_pressed(Key::F11) || (i.modifiers.alt && i.key_pressed(Key::Enter))
            });
            if toggle_fs {
                self.shell.pending_fullscreen_frames = 0;
                let next = !self.shell.fullscreen;
                self.shell.fullscreen = next;
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(next));
                return;
            }
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if self.shell.quit_outro.is_some() {
            return;
        }
        let (extra_back, backspace) = ctx.input(|i| {
            (
                i.pointer.button_clicked(PointerButton::Extra1),
                i.key_pressed(Key::Backspace),
            )
        });
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let escape_back = ctx.input(|i| i.key_pressed(Key::Escape));
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let escape_back = {
            // Track pure key_down rising/falling edges so Windows OS key auto-repeat (~500ms)
            // never resets the hold timer before reaching the exit threshold.
            let (esc_down, esc_dt) =
                ctx.input(|i| (i.key_down(Key::Escape), i.stable_dt.clamp(0.001, 0.05)));
            let downloading = matches!(
                self.shell.update_status,
                crate::updater::UpdateState::Downloading { .. }
            );
            let mut tap = false;
            let rising = esc_down && !self.shell.esc_was_down;
            let falling = !esc_down && self.shell.esc_was_down;
            if rising {
                self.shell.esc_hold_secs = 0.0;
                self.shell.esc_hold_consumed = false;
            }
            if esc_down && !self.shell.esc_hold_consumed && !downloading {
                self.shell.esc_hold_secs += esc_dt;
                ctx.request_repaint();
                if self.shell.esc_hold_secs >= 0.68 {
                    self.shell.esc_hold_consumed = true;
                    self.shell.esc_hold_secs = 0.0;
                    self.shell.esc_was_down = true;
                    self.begin_quit_outro();
                    return;
                }
            }
            if falling {
                if !self.shell.esc_hold_consumed && self.shell.esc_hold_secs < 0.30 {
                    tap = true;
                }
                self.shell.esc_hold_secs = 0.0;
                self.shell.esc_hold_consumed = false;
            } else if !esc_down {
                self.shell.esc_hold_secs = 0.0;
                self.shell.esc_hold_consumed = false;
            }
            self.shell.esc_was_down = esc_down;
            tap
        };
        if escape_back || extra_back {
            if self.shell.searching {
                self.shell.searching = false;
                self.shell.search.clear();
                ctx.memory_mut(|m| m.stop_text_input());
                return;
            }
            if self.has_modal() {
                if self.shell.playlist_dialog.is_some() {
                    ctx.memory_mut(|m| m.stop_text_input());
                }
                if !matches!(self.shell.update_status, crate::updater::UpdateState::Downloading { .. }) {
                    self.dismiss_modal();
                }
                return;
            }
            if self.shell.preset_renaming.is_some() {
                self.shell.preset_renaming = None;
                ctx.memory_mut(|m| m.stop_text_input());
                return;
            }
            if self.shell.preset_detail.is_some() {
                self.shell.preset_detail = None;
                return;
            }
            if self.shell.preset_modal {
                self.shell.preset_modal = false;
                return;
            }
            if ctx.wants_keyboard_input() {
                ctx.memory_mut(|m| m.stop_text_input());
                return;
            }
            if matches!(self.page, Home | Welcome) {
                #[cfg(target_os = "android")]
                crate::android_bt::move_to_back();
                #[cfg(not(target_os = "android"))]
                if self.page == Welcome {
                    self.finish_setup();
                }
                return;
            }
            self.back();
            return;
        }
        if self.page == Welcome {
            return;
        }
        if self.shell.searching || ctx.wants_keyboard_input() {
            return;
        }
        if backspace {
            self.back()
        }
        if ctx.input(|i| i.key_pressed(Key::L)) {
            if self.page == Lyrics {
                self.back()
            } else {
                self.goto(Lyrics)
            }
        }
        for (k, p) in [
            (Key::H, Home),
            (Key::B, Library),
            (Key::V, Volume),
            (Key::Q, Queue),
            (Key::F, Favorites),
            (Key::I, Info),
        ] {
            if ctx.input(|i| i.key_pressed(k)) {
                self.goto(p)
            }
        }
        if ctx.input(|i| i.key_pressed(Key::S)) {
            self.open_sound(0);
        }
        if ctx.input(|i| i.key_pressed(Key::D)) {
            self.open_sound(2);
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
            self.set_volume(self.volume() + 1)
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
            self.set_volume(self.volume().saturating_sub(1))
        }
        if ctx.input(|i| i.key_pressed(Key::Space)) {
            self.toggle()
        }
        if !(self.page == Tape && self.shell.tape_door_open) {
            if ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
                self.step("next")
            }
            if ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
                self.step("prev")
            }
        }
        if ctx.input(|i| i.key_pressed(Key::O)) {
            self.pick()
        }
    }
    fn safe_rect(&self, ctx: &Context, r: Rect) -> Rect {
        #[cfg(target_os = "android")]
        {
            let ppp = ctx.pixels_per_point().max(1.);
            let (top_px, bot_px, left_px, right_px) = crate::android_bt::system_insets_px();
            let top = if top_px > 0. {
                top_px / ppp + 4.
            } else {
                0.
            };
            let bottom = bot_px / ppp;
            let left = left_px / ppp;
            let right = right_px / ppp;
            let min_x = (r.left() + left).min(r.center().x - 120.);
            let max_x = (r.right() - right).max(r.center().x + 120.);
            let min_y = (r.top() + top).min(r.center().y - 160.);
            let max_y = (r.bottom() - bottom).max(r.center().y + 160.);
            Rect::from_min_max(pos2(min_x, min_y), pos2(max_x, max_y))
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = ctx;
            r
        }
    }
    fn has_modal(&self) -> bool {
        #[cfg(any(windows, target_os = "android"))]
        let nc_opt = self.shell.nc_opt_modal;
        #[cfg(not(any(windows, target_os = "android")))]
        let nc_opt = false;
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let quit_m = self.shell.quit_modal;
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let quit_m = false;
        self.shell.song_menu.is_some()
            || self.shell.playlist_picker_song.is_some()
            || self.shell.playlist_menu.is_some()
            || self.shell.playlist_dialog.is_some()
            || self.shell.artist_picker.is_some()
            || self.shell.sort_modal.is_some()
            || self.shell.update_modal
            || !self.shell.connect_consent_queue.is_empty()
            || quit_m
            || nc_opt
    }
    fn reset_modal_flags(&mut self) {
        self.shell.song_menu = None;
        self.shell.playlist_picker_song = None;
        self.shell.playlist_menu = None;
        self.shell.playlist_dialog = None;
        self.shell.artist_picker = None;
        self.shell.sort_modal = None;
        self.shell.update_modal = false;
        #[cfg(any(windows, target_os = "android"))]
        {
            self.shell.nc_opt_modal = false;
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            self.shell.quit_modal = false;
        }
    }
    fn open_song_menu(&mut self, song_id: usize, row_ctx: Option<usize>) {
        self.reset_modal_flags();
        self.shell.song_menu = Some((song_id, row_ctx));
        self.shell.modal_closing = false;
        self.shell.modal_t = 0.0;
    }
    fn open_artist_picker(&mut self, artists: Vec<String>) {
        let was_open = self.has_modal() && !self.shell.modal_closing;
        self.reset_modal_flags();
        self.shell.artist_picker = Some(artists);
        self.shell.modal_closing = false;
        self.shell.modal_t = if was_open { 0.28 } else { 0.0 };
    }
    fn open_sort_modal(&mut self, page: Page) {
        self.reset_modal_flags();
        self.shell.sort_modal = Some(page);
        self.shell.modal_closing = false;
        self.shell.modal_t = 0.0;
    }
    fn open_playlist_picker(&mut self, song_id: usize) {
        let was_open = self.has_modal() && !self.shell.modal_closing;
        self.reset_modal_flags();
        self.shell.playlist_picker_song = Some(song_id);
        self.shell.modal_closing = false;
        self.shell.modal_t = if was_open { 0.28 } else { 0.0 };
    }
    fn open_playlist_dialog(&mut self, dlg: PlaylistDialog) {
        let was_open = self.has_modal() && !self.shell.modal_closing;
        self.reset_modal_flags();
        self.shell.playlist_dialog = Some(dlg);
        self.shell.modal_closing = false;
        self.shell.modal_t = if was_open { 0.28 } else { 0.0 };
    }
    fn open_playlist_menu(&mut self, list_idx: usize) {
        self.reset_modal_flags();
        self.shell.playlist_menu = Some(list_idx);
        self.shell.modal_closing = false;
        self.shell.modal_t = 0.0;
    }
    fn open_update_modal(&mut self) {
        self.reset_modal_flags();
        self.shell.scroll_dev.reset();
        self.shell.update_modal = true;
        self.shell.modal_closing = false;
        self.shell.modal_t = 0.0;
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn open_quit_modal(&mut self) {
        if self.shell.quit_outro.is_some() || self.shell.quit_ready {
            return;
        }
        if matches!(
            self.shell.update_status,
            crate::updater::UpdateState::Downloading { .. }
        ) {
            return;
        }
        self.reset_modal_flags();
        self.shell.quit_modal = true;
        self.shell.modal_closing = false;
        self.shell.modal_t = 0.0;
    }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn begin_quit_outro(&mut self) {
        if self.shell.quit_outro.is_some() || self.shell.quit_ready {
            return;
        }
        self.clear_all_modals();
        self.shell.intro = None;
        self.shell.esc_hold_secs = 0.0;
        self.save();
        // Smooth 0.28s audio fade-out so playback melts away organically into the reverse pulse.
        let mut faders = Vec::new();
        if let Ok(guard) = self.player.lock() {
            if let Some(p) = guard.as_ref() {
                if !p.is_paused() {
                    faders.push(p.fader());
                }
            }
        }
        if let Some((tail_p, _)) = &self.shell.tail {
            faders.push(tail_p.fader());
        }
        if !faders.is_empty() {
            std::thread::spawn(move || {
                let starts: Vec<f32> = faders
                    .iter()
                    .map(|f| f32::from_bits(f.load(Ordering::Relaxed)))
                    .collect();
                const STEPS: u32 = 28;
                for step in 1..=STEPS {
                    let frac = 1.0 - (step as f32 / STEPS as f32);
                    let gain = frac * frac;
                    for (f, &s) in faders.iter().zip(starts.iter()) {
                        f.store((s * gain).to_bits(), Ordering::Relaxed);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                for f in &faders {
                    f.store(0.0f32.to_bits(), Ordering::Relaxed);
                }
            });
        }
        self.shell.quit_outro = Some(0.0);
    }
    #[cfg(any(windows, target_os = "android"))]
    fn open_nc_opt_modal(&mut self) {
        self.reset_modal_flags();
        self.shell.nc_opt_modal = true;
        self.shell.nc_opt_done = false;
        self.shell.nc_opt_err.clear();
        self.shell.modal_closing = false;
        self.shell.modal_t = 0.0;
    }
    fn dismiss_modal(&mut self) {
        if let Some(req) = self.shell.connect_consent_queue.pop_front() {
            self.shell
                .connect
                .respond_consent(req.request_id, crate::connect::ConsentDecision::Decline);
            if self.shell.connect_consent_queue.is_empty() && !self.has_modal() {
                self.shell.modal_closing = false;
                self.shell.modal_t = 0.0;
            }
            return;
        }
        if self.has_modal() {
            #[cfg(any(windows, target_os = "android"))]
            if self.shell.nc_opt_modal && self.shell.nc_opt_running {
                self.cancel_nc_optimizer();
            }
            self.shell.modal_closing = true;
        }
    }
    fn clear_all_modals(&mut self) {
        self.reset_modal_flags();
        while let Some(req) = self.shell.connect_consent_queue.pop_front() {
            self.shell
                .connect
                .respond_consent(req.request_id, crate::connect::ConsentDecision::Decline);
        }
        self.shell.scroll_dev.reset();
        self.shell.modal_closing = false;
        self.shell.modal_t = 0.0;
    }
    fn desktop(&mut self, ctx: &Context, r: Rect) -> Canvas {
        let safe = self.safe_rect(ctx, r);
        let wide = safe.width() >= 745. && safe.aspect_ratio() >= 1.08;
        self.shell.wide = wide;
        let mut scale = if wide && safe.width() >= 1000. {
            (safe.width() / 1040.).min(safe.height() / 660.).min(3.6)
        } else if wide {
            (safe.width() / 800.).min(safe.height() / 622.).min(3.6)
        } else if cfg!(target_os = "android") {
            // Anchor portrait Android strictly to width so IME keyboards never shrink the UI.
            safe.width() / 360.
        } else {
            (safe.width() / 360.).min(safe.height() / 565.)
        };
        if wide {
            scale = scale.max((safe.height() / 835.).min(safe.width() / 800.))
        }
        let h = (safe.height() / scale).min(810.);
        let width = if wide {
            (safe.width() / scale).min(1560.)
        } else {
            360.
        };
        let rect = if cfg!(target_os = "android") && !wide {
            Rect::from_min_size(safe.min, vec2(width, h) * scale)
        } else {
            Rect::from_center_size(safe.center(), vec2(width, h) * scale)
        };
        let bg = ctx.layer_painter(LayerId::background());
        let mut ground = Canvas::new(
            bg.clone(),
            bg.clone(),
            self.shell.fx.id(),
            self.shell.text_blurs.clone(),
            rect,
            r,
            scale,
            false,
        );
        if self.motion_preview && self.page == Home {
            let frame = self.test_frame.saturating_sub(4);
            let xy = match frame {
                170..=195 => Some(vec2(0.79, 0.36)),
                200..=226 => Some(vec2(0.89, 0.21)),
                230..=256 => Some(vec2(0.34, 0.74)),
                260..=284 => Some(vec2(0.45, 0.44)),
                _ => None,
            };
            if let Some(pt) = xy {
                ground.pointer = ((r.lerp_inside(pt) - rect.min) / scale).to_pos2();
            }
            if frame == 288 {
                self.add_wave(r.lerp_inside(vec2(0.29, 0.25)));
            }
        }
        if self.page != Welcome {
            ground.background(
                r,
                &self.shell.carbon,
                (self.time * 0.22).sin() as f32,
                self.shell.latch,
                self.shell.latch_pos,
                self.shell.latch_radius,
            );
        }
        let layer = LayerId::new(Order::Middle, Id::new("WM"));
        let mut root = ground.clone();
        root.p = ctx.layer_painter(layer);
        root.bloom = ctx.layer_painter(LayerId::background());
        let active = ctx.input(|i| {
            i.pointer.delta() != Vec2::ZERO || i.pointer.primary_down() || !i.events.is_empty()
        });
        if active || !self.showing_playback() || !matches!(self.page, Now | Lyrics) {
            self.shell.last_input = self.time;
        }
        let dark = (self.time - self.shell.last_input) > 5.5;
        let old = self.shell.idle;
        self.shell.idle =
            ctx.animate_bool_with_time(Id::new("auto-hide"), dark, if dark { 0.7 } else { 0.23 });
        if self.motion_preview {
            self.shell.idle = 0.;
        } else if std::env::var("WM_PREVIEW").as_deref() == Ok("idle") {
            self.shell.idle = 1.;
        }
        let (p_pressed, p_down, p_pos, p_clicked) = ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos(),
                i.pointer.primary_clicked(),
            )
        });
        if p_pressed {
            self.shell.drag_origin = p_pos;
            self.shell.dragged = self.shell.scroll_main.vel.abs() > 140.
                || self.shell.scroll_dev.vel.abs() > 140.
                || self.shell.scroll_lyric.vel.abs() > 140.;
        } else if p_down {
            if let (Some(orig), Some(cur)) = (self.shell.drag_origin, p_pos) {
                if orig.distance(cur) > 10. {
                    self.shell.dragged = true;
                }
            }
        }
        let click = self.shell.intro.is_none()
            && old < 0.5
            && p_clicked
            && !self.shell.dragged
            && !self.shell.album_swipe_lock;
        if !p_down && !p_clicked {
            self.shell.drag_origin = None;
            self.shell.dragged = false;
        }
        let progress = ((self.time - self.navigated) / 0.46).clamp(0., 1.) as f32;

        let reverse = if self.shell.back { -1. } else { 1. };
        let tabs = |p| matches!(p, Library | Albums | Artists | Favorites | HiRes);
        let local = tabs(self.page) && tabs(self.from_page);
        let still = wide
            && !matches!(self.page, Now | Lyrics | Welcome)
            && !matches!(self.from_page, Now | Lyrics | Welcome);
        let mut screen = root.clone();
        root.clicked = click && progress > 0.42;
        if !local {
            let delta = if self.moving_cover() {
                0.
            } else {
                (1. - progress).powi(2) * (progress * 4.55).cos() * reverse * 17.
            };
            screen = screen.shift(0., delta);
            screen.fade(ease(progress * 1.40));
            if !self.moving_cover() && progress < 1. && !still {
                let k = 1. - 0.046 * (1. - progress).powi(2) * (progress * 4.55).cos() * reverse;
                let center = vec2(width, h) * 0.5;
                screen = screen.shift(center.x * (1. - k), center.y * (1. - k));
                screen.s *= k;
                screen.pointer = (screen.pointer.to_vec2() / k).to_pos2();
            }
        }
        let modal_open = self.has_modal();
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let outro_active = self.shell.quit_outro.is_some();
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let outro_active = false;
        let overlay_pointer = root.pointer;
        let block_bg = modal_open || outro_active;
        screen.clicked = click && progress > 0.42 && !block_bg;
        screen.held &= progress > 0.42 && !block_bg;
        if block_bg {
            // Isolate background elements completely so hover glows & scroll never bleed behind modals!
            root.clicked = false;
            root.held = false;
            root.pointer = pos2(-9999., -9999.);
            screen.pointer = pos2(-9999., -9999.);
        }
        let page = self.page;
        let focused = matches!(page, Now | Lyrics);
        let rail = if wide && !focused && page != Welcome && width >= 1000. {
            174.
        } else {
            0.
        };
        let player_w = if wide {
            (width * 0.405).clamp(360., 480.)
        } else {
            360.
        };
        let left = if !wide {
            360.
        } else if focused {
            width * 0.5
        } else {
            width - rail - player_w - 22.
        };
        let mut main = screen.shift(rail, 0.);
        main.pane = if wide {
            main.rect(0., 0., left, h)
        } else {
            r
        };
        // No tight 360px horizontal clip on `panel` — prevents invisible vertical walls slicing
        // album auras and hover glows on Now Playing and sub-pages.
        let panel = |c: &Canvas, x: f32, w: f32| {
            let ratio = (w / 360.).min(h / 580.).max(1.);
            let mut b = c.shift(x + (w - 360. * ratio) * 0.5, 0.);
            b.pointer = (b.pointer.to_vec2() / ratio).to_pos2();
            b.s *= ratio;
            b.h = h / ratio;
            b.pane = if wide {
                c.rect(x, 0., w, h)
            } else {
                r
            };
            b
        };
        if rail > 0. {
            self.rail(if still { &root } else { &screen }, rail)
        }
        if page == Welcome {
            self.welcome(ctx, r, safe);
        } else if focused {
            let mut player = panel(&screen, 0., left);
            if self.moving_cover() {
                player.p.set_opacity(1.);
                player.bloom.set_opacity(1.);
                player.opacity = 1.;
            }
            self.gestures(&player);
            self.head(&self.entrance(&player, 180., 29.), page, true);
            if page == Lyrics && !wide {
                self.lyrics_page(&player)
            } else {
                self.now(&self.entrance(&player, 180., player.h * 0.44))
            }
            if self.moving_cover() {
                self.moving_sleeve(&player)
            }
            self.controls(&self.entrance(&player, 180., player.h - 68.));
            if wide {
                screen.hairline_v(left, h * 0.065, h * 0.87, 28);
                let mut right = panel(&screen, left + 12., width - left - 12.);
                let label = if page == Lyrics {
                    "Lyrics"
                } else {
                    "Play queue"
                };
                right
                    .weight("SST Bold")
                    .label(20., 32., 210., 21., WHITE, label, false);
                if self.pill(
                    &right,
                    230.,
                    14.,
                    112.,
                    33.,
                    if page == Lyrics {
                        "Play queue"
                    } else {
                        "Lyrics"
                    },
                ) {
                    self.toggle_lyrics()
                }
                if page == Lyrics {
                    self.lyrics_page(&right)
                } else {
                    let bottom = right.h - 16.;
                    self.rows(&mut right, 360., 61., bottom, Queue);
                }
            }
        } else {
            if matches!(
                page,
                Home | Library
                    | Favorites
                    | HiRes
                    | Albums
                    | Artists
                    | Collection
                    | Queue
                    | Genres
                    | Transfers
                    | Directories
                    | Playlists
            ) {
                self.browse(&main, left, page, rail > 0.);
            } else {
                let body = panel(&screen, rail, left);
                self.head(&body, page, false);
                match page {
                    Volume => self.dial(&body),
                    Settings => self.settings(&body),
                    Devices => self.devices(&body),
                    Headphones => {
                        self.shell.sound_tab = 2;
                        self.sound(&body);
                    }
                    Folder => self.folder(&body),
                    Effects => {
                        self.shell.sound_tab = 1;
                        self.sound(&body);
                    }
                    Spectrum => self.spectrum(&body),
                    Disc => self.discman(&body),
                    Info => self.details(&body),
                    Menu => self.menu(&body),
                    Sound => self.sound(&body),
                    Output => self.choose_output(&body),
                    Tape => self.tape(&body),
                    Connect => self.connect_page(&body),
                    _ => {}
                }
            }
            if wide {
                let start = width - player_w;
                let div = self.entrance(if still { &root } else { &screen }, start - 11., h * 0.5);
                div.hairline_v(start - 11., 22., h - 44., 26);
                let player = panel(if still { &root } else { &screen }, start, player_w);
                self.head(&self.entrance(&player, 180., 29.), Now, true);
                self.now(&self.entrance(&player, 180., player.h * 0.44));
                self.controls(&self.entrance(&player, 180., player.h - 68.));
            }
        }
        if page != Welcome {
            self.arrive(ctx, r);
        }
        self.hover_wave(ctx);
        self.consume_tap_wave(ctx);
        self.click_wave(ctx);
        // Advance smooth modal ease-in / ease-out animation (0.26s open, 0.20s close)
        if modal_open {
            let m_dt = ctx.input(|i| i.stable_dt.clamp(0.001, 0.045));
            if self.shell.modal_closing {
                self.shell.modal_t = (self.shell.modal_t - m_dt / 0.20).max(0.0);
                if self.shell.modal_t <= 0.001 {
                    self.clear_all_modals();
                }
            } else {
                self.shell.modal_t = (self.shell.modal_t + m_dt / 0.26).min(1.0);
            }
            if matches!(
                self.shell.update_status,
                crate::updater::UpdateState::Downloading { .. }
                    | crate::updater::UpdateState::Installing
            ) {
                self.shell.update_pulse_t += m_dt;
            }
        }
        #[cfg(any(windows, target_os = "android"))]
        let nc_opt_anim = self.shell.nc_opt_running;
        #[cfg(not(any(windows, target_os = "android")))]
        let nc_opt_anim = false;
        let modal_animating = self.has_modal()
            && (self.shell.modal_t < 0.999
                || self.shell.modal_closing
                || self.shell.update_modal
                || nc_opt_anim);
        let active_anim = progress < 1.
            || modal_animating
            || (page == Tape && self.is_playing())
            || self.tape_is_animating()
            || self.time - self.shell.sound_tab_at < 0.36
            || self.time - self.change < 0.85
            || self.time - self.pulse < 0.58
            || self.shell.intro.is_some()
            || !self.shell.taps.is_empty()
            || (self.shell.latch > 0.001 && self.shell.latch < 0.999)
            || self.shell.scroll_main.is_moving()
            || self.shell.scroll_dev.is_moving()
            || self.shell.scroll_lyric.is_moving()
            || self.shell.album_drag_x.abs() > 0.35
            || self.shell.album_drag_vel.abs() > 3.5
            || self.shell.hold_row.is_some()
            || self.shell.queue_drag.is_some()
            || self.shell.queue_drop_settle.is_some()
            || self.seek.is_some()
            || self.shell.drag
            || click;
        if active_anim {
            ctx.request_repaint();
        } else if self.is_playing() {
            if self.shell.idle > 0.99 && page != Lyrics && self.shell.tail.is_none() {
                ctx.request_repaint_after(Duration::from_millis(120));
            } else {
                // Native VSync frame pacing (60/90/120/144Hz) — avoids 8ms timer vs VSync jitter.
                ctx.request_repaint();
            }
        } else if active || (self.time - self.shell.last_input) < 1.5 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        let mut overlay = root.shift((width - 360.) / 2., 0.);
        overlay.pointer = overlay_pointer - vec2((width - 360.) / 2., 0.);
        overlay.p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("notice")));
        overlay.clicked = click && self.has_modal() && !self.shell.modal_closing;
        overlay.held = p_down && self.has_modal() && !self.shell.modal_closing;
        if self.has_modal() {
            self.render_modals(&overlay, r);
        }
        overlay
    }
    fn gestures(&mut self, c: &Canvas) {
        // Vertical Now Playing swipes (down -> Library, up -> Sound).
        // Horizontal album cover swipes (prev / next track) are handled live inside `now()`.
        if c.p.ctx().input(|i| i.pointer.primary_pressed()) && c.inside(0., 0., 360., c.h) {
            self.down = Some(c.pointer)
        }
        if c.p.ctx().input(|i| i.pointer.primary_released()) {
            if let Some(start) = self.down.take() {
                if self.shell.album_swipe_lock || self.seek.is_some() {
                    return;
                }
                let d = c.pointer - start;
                if d.length() > 54. {
                    if d.x.abs() > d.y.abs() {
                        if start.y > c.h - 91. {
                            self.step(if d.x < 0. { "next" } else { "prev" })
                        }
                    } else if self.page == Now {
                        self.goto(if d.y > 0. { Library } else { Sound })
                    }
                }
            }
        }
    }
    fn controls(&mut self, c: &Canvas) {
        let f = ease(self.shell.idle);
        if f >= 0.999 {
            return;
        }
        let mut p = c.shift(0., 26. * f);
        p.fade(1. - f);
        p.clicked &= f < 0.3;
        p.held &= f < 0.3;
        self.transport(&p, self.showing_playback())
    }
    fn toggle_lyrics(&mut self) {
        if self.page == Lyrics {
            self.back()
        } else {
            self.goto(Lyrics)
        }
    }
    fn arrow(&mut self, c: &Canvas) {
        let feel = c.glass(29., 29., 17., false);
        let col = mix(WHITE, GOLD, feel.glow * 0.65);
        self.glow_icon(
            c,
            "party_mode_toolbar_arrow_back",
            29.,
            29.,
            28. + feel.glow * 1.4 - feel.press * 1.6,
            28. + feel.glow * 1.4 - feel.press * 1.6,
            col,
            GOLD,
            feel.glow,
        );
        if feel.clicked || c.hit(6., 6., 44., 45.) {
            self.back()
        }
    }
    fn more(&mut self, c: &Canvas, x: f32, origin: Page) {
        let feel = c.glass(x, 29., 17., false);
        let col = mix(WHITE, GOLD, feel.glow * 0.65);
        self.glow_icon(
            c,
            "btn_option_normal",
            x,
            29.,
            21. + feel.glow * 1.2 - feel.press * 1.4,
            21. + feel.glow * 1.2 - feel.press * 1.4,
            col,
            GOLD,
            feel.glow,
        );
        if feel.clicked || c.hit(x - 20., 7., 40., 44.) {
            if self.page == Menu {
                self.back()
            } else {
                self.goto(Menu);
                self.shell.menu = origin;
            }
        }
    }
    fn head(&mut self, c: &Canvas, page: Page, player: bool) {
        if page == Tape {
            return;
        }
        let f = if player { ease(self.shell.idle) } else { 0. };
        if f >= 0.999 {
            return;
        }
        let mut top = c.shift(0., -15. * f);
        top.fade(1. - f);
        top.clicked &= f < 0.35;
        let c = &top;
        if !player || matches!(self.page, Now | Lyrics) {
            self.arrow(c)
        } else {
            let feel = c.glass(29., 29., 17., false);
            let ink = mix(WHITE, GOLD, feel.glow * 0.72);
            for dx in [-1., 1.] {
                for dy in [-1., 1.] {
                    let a = c.at(29. + 6. * dx, 29. + 6. * dy);
                    let pts = vec![a - vec2(dx * 4., 0.) * c.s, a, a - vec2(0., dy * 4.) * c.s];
                    if feel.glow > 0.02 {
                        c.p.add(Shape::line(
                            pts.clone(),
                            Stroke::new(c.s * 4.2, add_glow(GOLD, 0.24 * feel.glow)),
                        ));
                    }
                    c.p.add(Shape::line(pts, Stroke::new(c.s * 1.4, ink)));
                }
            }
            if feel.clicked || c.hit(7., 8., 43., 44.) {
                self.goto(Now)
            }
        }
        if player {
            let remote = self.active_remote_state();
            let (has_live_stream, ls_hires, ls_dsd, ls_format) = if remote.is_none() {
                if let Some(ls) = self.shell.connect_incoming_stream.as_ref() {
                    (true, ls.hires, ls.is_dsd, ls.format.clone())
                } else {
                    (false, false, false, String::new())
                }
            } else {
                (false, false, false, String::new())
            };
            let idle = remote.is_none() && !has_live_stream && self.idle_session();
            let hr = if let Some((_, _, ref rst, _)) = remote {
                rst.format.contains("24 bit") || rst.format.contains("DSD") || rst.format.contains("96") || rst.format.contains("192")
            } else if has_live_stream {
                ls_hires
            } else {
                !idle && self.song().info["hires"] == true
            };
            let w = if hr { 142. } else { 171. };
            let info_feel = c.feel(Id::new(("head-info", c.start.x as i32)), 52., 10., 167., 39., GOLD);
            let label_col = mix(rgba(229), GOLD, info_feel.glow * 0.65);
            let spec_label = if let Some((_, ref pname, ref rst, _)) = remote {
                if rst.format.is_empty() {
                    format!("Remote  ·  {pname}")
                } else {
                    format!("Remote  ·  {}", rst.format)
                }
            } else if has_live_stream {
                ls_format
            } else if idle {
                "Walkman  ·  Ready".to_owned()
            } else {
                self.song().label().to_owned()
            };
            let head_col = if remote.is_some() {
                mix(GOLD, WHITE, 0.35 + info_feel.glow * 0.25)
            } else {
                label_col
            };
            c.weight("SST Medium").glow_label(
                55.,
                29.,
                w,
                11.7,
                head_col,
                GOLD,
                info_feel.glow.max(if remote.is_some() { 0.18 } else { 0. }),
                &spec_label,
                false,
            );
            let is_dsd = if let Some((_, _, ref rst, _)) = remote {
                rst.format.starts_with("DSD")
            } else if has_live_stream {
                ls_dsd
            } else {
                !idle && self.song().bits() == 1
            };
            if is_dsd {
                self.glow_icon(
                    c,
                    "ic_se_setting_dsd_remastering",
                    201.,
                    27.,
                    112.,
                    43.,
                    mix(GOLD, WHITE, info_feel.glow * 0.25),
                    GOLD,
                    info_feel.glow.max(0.25),
                )
            } else if hr {
                self.glow_icon(
                    c,
                    "ic_audio_play_hr_mark",
                    206.,
                    29.,
                    23.,
                    14.,
                    mix(WHITE, GOLD, info_feel.glow * 0.8),
                    GOLD,
                    info_feel.glow,
                )
            }
            if !idle && remote.is_none() && !has_live_stream && info_feel.clicked {
                self.goto(Info)
            }
            let lyr_feel = c.glass(243., 29., 17., false);
            let lyr_glow = lyr_feel.glow.max(if page == Lyrics { 0.45 } else { 0. });
            let ink = if page == Lyrics {
                mix(GOLD, WHITE, lyr_feel.glow * 0.25)
            } else {
                mix(WHITE, GOLD, lyr_feel.glow * 0.75)
            };
            if lyr_glow > 0.02 {
                c.p.rect_stroke(
                    c.rect(235., 22., 16., 12.),
                    3. * c.s,
                    Stroke::new(3.8 * c.s, add_glow(GOLD, 0.22 * lyr_glow)),
                    StrokeKind::Inside,
                );
            }
            c.p.rect_stroke(
                c.rect(235., 22., 16., 12.),
                3. * c.s,
                Stroke::new(1.35 * c.s, ink),
                StrokeKind::Inside,
            );
            c.fill(238., 25.5, 10., 1., 0.5, ink);
            c.fill(238., 29., 7., 1., 0.5, ink);
            c.p.line_segment(
                [c.at(241., 33.), c.at(238., 36.)],
                Stroke::new(1.5 * c.s, ink),
            );
            if lyr_feel.clicked || c.hit(224., 8., 39., 42.) {
                self.toggle_lyrics()
            }
            let disp_vol = self.effective_volume();
            let vol_feel = c.glass(286., 29., 17., false);
            self.ticks(c, 286., 29., 15., 24, disp_vol as f32 / 120.);
            let number = disp_vol.to_string();
            c.weight("SST Bold").glow_text(
                286.,
                29.,
                10.,
                mix(WHITE, GOLD, vol_feel.glow * 0.72),
                GOLD,
                vol_feel.glow,
                if remote.is_none() && self.opts.exclusive { "EX" } else { &number },
            );
            if vol_feel.clicked || c.hit(265., 7., 42., 44.) {
                self.goto(Volume)
            }
        } else {
            let title = match page {
                Volume => "Volume",
                Settings => "Settings",
                Disc => "Discman",
                Spectrum => "Source analysis",
                Folder => "Music folders",
                Devices => "Audio output",
                Headphones | Effects | Sound => "Sound",
                Info => "Song information",
                Output => "Choose output",
                Connect => "Connect",
                Menu => {
                    if self.shell.menu == Lyrics {
                        "Lyrics options"
                    } else {
                        "Options"
                    }
                }
                _ => "",
            };
            c.weight("SST Bold")
                .label(57., 29., 238., 18., WHITE, title, false);
        }
        if player && page != Lyrics {
            let q_feel = c.glass(330., 29., 17., false);
            let q_glow = q_feel.glow.max(if self.page == Queue { 0.45 } else { 0. });
            self.glow_icon(
                c,
                "btn_listsort_handle_normal",
                330.,
                29.,
                24. + q_feel.glow * 1.1 - q_feel.press * 1.3,
                24. + q_feel.glow * 1.1 - q_feel.press * 1.3,
                if self.page == Queue {
                    mix(GOLD, WHITE, q_feel.glow * 0.25)
                } else {
                    mix(WHITE, GOLD, q_feel.glow * 0.75)
                },
                GOLD,
                q_glow,
            );
            if q_feel.clicked || c.hit(310., 7., 40., 44.) {
                if self.page == Queue {
                    self.back()
                } else {
                    self.goto(Queue)
                }
            }
        } else if matches!(page, Lyrics | Info | Spectrum) {
            self.more(c, 330., page)
        }
    }

    #[cfg(windows)]
    fn pump_gamepad(&mut self, ctx: &Context) {
        use crate::win_gamepad::btn;

        if std::env::var("WM_PREVIEW").as_deref() == Ok("wide-gamepad") {
            self.shell.gamepad_mode = true;
            gamepad_begin_frame(ctx, true, false);
            return;
        }

        let preview = std::env::var_os("WM_PREVIEW").is_some();
        let focused = !preview
            && ctx.input(|i| {
                i.viewport().focused == Some(true) && i.viewport().minimized != Some(true)
            });
        self.shell.gamepad.set_window_focused(focused);
        self.shell.gamepad.set_preferences(
            self.shell.gamepad_lightbar_sync,
            self.shell.gamepad_haptics,
        );

        let snap = self.shell.gamepad.snapshot();
        self.shell.gamepad_snap = snap;

        if self.shell.gamepad_clear_focus_next {
            self.shell.gamepad_clear_focus_next = false;
            gamepad_clear_focus(ctx);
        }

        // Strict game-safe guard: ignore controller completely when unfocused, minimized, or disconnected.
        if !focused || !snap.connected {
            self.shell.gamepad_prev_buttons = 0;
            self.shell.gamepad_nav_dir = None;
            self.shell.gamepad_circle_hold = 0.0;
            self.shell.gamepad_circle_consumed = false;
            self.shell.gamepad_confirm_pending = false;
            if !snap.connected {
                self.shell.gamepad_mode = false;
            }
            gamepad_begin_frame(ctx, false, false);
            return;
        }

        // Auto-hide focus ring & PlayStation HUD immediately when user moves or clicks the mouse.
        let mouse_used = ctx.input(|i| {
            i.pointer.delta().length() > 6.0 || i.pointer.primary_pressed()
        });
        if mouse_used {
            self.shell.gamepad_mode = false;
        }
        if snap.any_active_input() {
            self.shell.gamepad_mode = true;
            self.shell.last_input = self.time;
        }

        // Dynamic album-art LED lightbar sync (subtle Walkman luxury glow)
        if self.shell.gamepad_lightbar_sync {
            let rgb = if self.has_session && !self.lib.songs.is_empty() {
                let cp = self.song().cover.clone();
                let (_, cols) = self.lib.cover(ctx, &cp);
                let c = cols[0];
                let scale = if self.is_playing() { 0.85f32 } else { 0.42f32 };
                [
                    ((c.r() as f32 * scale).clamp(18.0, 255.0)) as u8,
                    ((c.g() as f32 * scale).clamp(14.0, 255.0)) as u8,
                    ((c.b() as f32 * scale).clamp(10.0, 255.0)) as u8,
                ]
            } else {
                // Walkman Signature Gold
                [215, 178, 108]
            };
            self.shell.gamepad.set_lightbar_rgb(rgb);
        }

        let dt = ctx.input(|i| i.stable_dt.clamp(0.001, 0.05));
        let prev = self.shell.gamepad_prev_buttons;
        let pressed = snap.buttons & !prev;
        let released = prev & !snap.buttons;
        self.shell.gamepad_prev_buttons = snap.buttons;

        // Keep polling smoothly while focused with a connected controller.
        ctx.request_repaint_after(Duration::from_millis(if self.shell.gamepad_mode {
            16
        } else {
            64
        }));

        if self.shell.quit_outro.is_some() || self.shell.intro.is_some() {
            gamepad_begin_frame(ctx, false, false);
            return;
        }

        // CREATE / SHARE: Toggle Fullscreen / Windowed (F11)
        if (pressed & btn::SHARE) != 0 {
            self.shell.pending_fullscreen_frames = 0;
            let next = !self.shell.fullscreen;
            self.shell.fullscreen = next;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(next));
            self.shell.gamepad.trigger_haptic_tick(34);
        }

        // OPTIONS: Toggle Settings
        if (pressed & btn::OPTIONS) != 0 && self.page != Welcome {
            if self.has_modal() {
                self.dismiss_modal();
            } else if self.page == Settings {
                self.back();
            } else {
                self.goto(Settings);
            }
            self.shell.gamepad.trigger_haptic_tick(36);
        }

        // Global Media Controls (Triangle = Play/Pause, Square = Favorite, L1/R1 = Prev/Next,
        // Touchpad = Lyrics/Now Playing, L3 = Shuffle, R3 = Repeat)
        if self.page != Welcome {
            if (pressed & btn::TRIANGLE) != 0 {
                self.toggle();
                self.shell.gamepad.trigger_haptic_tick(52);
            }
            if (pressed & btn::SQUARE) != 0 && !self.lib.songs.is_empty() {
                let fav = !self.lib.songs[self.id].favorite;
                self.lib.songs[self.id].favorite = fav;
                self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                self.save();
                self.notice(if fav {
                    "Added to Favorites"
                } else {
                    "Removed from Favorites"
                });
                self.shell.gamepad.trigger_haptic_tick(42);
            }
            if (pressed & btn::L1) != 0 {
                self.step("prev");
                self.shell.gamepad.trigger_haptic_tick(44);
            }
            if (pressed & btn::R1) != 0 {
                self.step("next");
                self.shell.gamepad.trigger_haptic_tick(44);
            }
            if (pressed & btn::TOUCHPAD) != 0 {
                if self.has_modal() {
                    self.dismiss_modal();
                } else if matches!(self.page, Now | Lyrics) {
                    self.toggle_lyrics();
                } else {
                    self.goto(Now);
                }
                self.shell.gamepad.trigger_haptic_tick(34);
            }
            if (pressed & btn::L3) != 0 && !self.lib.songs.is_empty() {
                if self.shell.connect_active_output.is_some() {
                    self.optimistic_remote_update(|s| s.shuffled = !s.shuffled);
                    self.shell
                        .connect
                        .send_session_cmd(crate::connect::RemoteCmd::ToggleShuffle);
                } else {
                    self.q = self.queue.update(&json!({"op": "shuffle"}));
                    self.shell.list_rev = self.shell.list_rev.wrapping_add(1);
                    self.sync_bg_deck();
                    self.sync_os_media(true);
                    self.notice(if self.q["shuffled"] == true {
                        "Shuffle: On"
                    } else {
                        "Shuffle: Off"
                    });
                }
                self.shell.gamepad.trigger_haptic_tick(34);
            }
            if (pressed & btn::R3) != 0 && !self.lib.songs.is_empty() {
                if self.shell.connect_active_output.is_some() {
                    self.optimistic_remote_update(|s| s.repeat = (s.repeat + 1) % 3);
                    self.shell
                        .connect
                        .send_session_cmd(crate::connect::RemoteCmd::CycleRepeat);
                } else {
                    self.q = self.queue.update(&json!({"op": "repeat"}));
                    self.sync_bg_deck();
                    self.sync_os_media(true);
                    let mode = match self.q["repeat"].as_u64().unwrap_or(0) {
                        1 => "Repeat: All",
                        2 => "Repeat: One",
                        _ => "Repeat: Off",
                    };
                    self.notice(mode);
                }
                self.shell.gamepad.trigger_haptic_tick(34);
            }

            // Analog L2 / R2 smooth progressive Volume control
            let vol_delta = (snap.r2 * snap.r2 - snap.l2 * snap.l2) * 64.0 * dt;
            if vol_delta.abs() > 0.001 {
                self.shell.gamepad_vol_accum += vol_delta;
                let steps = self.shell.gamepad_vol_accum.trunc() as i32;
                if steps != 0 {
                    self.shell.gamepad_vol_accum -= steps as f32;
                    let cur = self.effective_volume() as i32;
                    let cap = if self.shell.connect_active_output.is_some() {
                        120
                    } else {
                        self.shell.ceiling as i32
                    };
                    let next = (cur + steps).clamp(0, cap) as u8;
                    if next != self.effective_volume() {
                        self.set_volume(next);
                    }
                }
            } else {
                self.shell.gamepad_vol_accum = 0.0;
            }

            // Right Stick Up / Down: smooth analog scrolling
            if snap.ry.abs() > 0.16 {
                let scroll_step = snap.ry * snap.ry.abs() * 540.0 * dt;
                if self.has_modal() {
                    let base = self
                        .shell
                        .scroll_dev
                        .target
                        .unwrap_or(self.shell.scroll_dev.offset);
                    self.shell.scroll_dev.target = Some((base + scroll_step).max(0.0));
                } else if self.page == Lyrics {
                    self.manual_until = self.time + 3.2;
                    let base = self
                        .shell
                        .scroll_lyric
                        .target
                        .unwrap_or(self.lyric_scroll);
                    self.shell.scroll_lyric.target = Some((base + scroll_step).max(0.0));
                } else {
                    let base = self.shell.scroll_main.target.unwrap_or(self.scroll);
                    self.shell.scroll_main.target = Some((base + scroll_step).max(0.0));
                }
            }

            // Right Stick Left / Right: Seek ±5 s
            if snap.rx.abs() > 0.62
                && !self.idle_session()
                && !self.lib.songs.is_empty()
                && self.time >= self.shell.gamepad_seek_cooldown
            {
                let step_s = if snap.rx > 0.0 { 5.0 } else { -5.0 };
                self.jump(self.position + step_s);
                self.shell.gamepad_seek_cooldown = self.time + 0.30;
                self.shell.gamepad.trigger_haptic_tick(28);
            }
        }

        // Circle (○): Tap = Back / Close Modal; Hold ≥ 0.65 s on Home = Quit Walkman? modal
        let circle_down = (snap.buttons & btn::CIRCLE) != 0;
        if (pressed & btn::CIRCLE) != 0 {
            self.shell.gamepad_circle_hold = 0.0;
            self.shell.gamepad_circle_consumed = false;
        }
        if circle_down && !self.shell.gamepad_circle_consumed {
            self.shell.gamepad_circle_hold += dt;
            if self.page == Home
                && !self.has_modal()
                && !self.shell.searching
                && self.shell.gamepad_circle_hold >= 0.65
            {
                self.shell.gamepad_circle_consumed = true;
                self.open_quit_modal();
                self.shell.gamepad.trigger_haptic_tick(62);
            }
        }
        if (released & btn::CIRCLE) != 0 {
            if !self.shell.gamepad_circle_consumed && self.shell.gamepad_circle_hold < 0.45 {
                if self.shell.searching {
                    self.shell.searching = false;
                    self.shell.search.clear();
                    ctx.memory_mut(|m| m.stop_text_input());
                } else if self.has_modal() {
                    if !matches!(
                        self.shell.update_status,
                        crate::updater::UpdateState::Downloading { .. }
                    ) {
                        self.dismiss_modal();
                    }
                } else if self.shell.preset_renaming.is_some() {
                    self.shell.preset_renaming = None;
                    ctx.memory_mut(|m| m.stop_text_input());
                } else if self.shell.preset_detail.is_some() {
                    self.shell.preset_detail = None;
                } else if self.shell.preset_modal {
                    self.shell.preset_modal = false;
                } else if !matches!(self.page, Home | Welcome) {
                    self.back();
                }
                self.shell.gamepad.trigger_haptic_tick(30);
            }
            self.shell.gamepad_circle_hold = 0.0;
            self.shell.gamepad_circle_consumed = false;
        }

        // 2D Spatial Navigation via D-Pad & Left Stick with ergonomic repeat
        let raw_dir = if (snap.buttons & btn::DPAD_UP) != 0 || snap.ly < -0.55 {
            Some(GamepadDir::Up)
        } else if (snap.buttons & btn::DPAD_DOWN) != 0 || snap.ly > 0.55 {
            Some(GamepadDir::Down)
        } else if (snap.buttons & btn::DPAD_LEFT) != 0 || snap.lx < -0.55 {
            Some(GamepadDir::Left)
        } else if (snap.buttons & btn::DPAD_RIGHT) != 0 || snap.lx > 0.55 {
            Some(GamepadDir::Right)
        } else {
            None
        };

        let mut step_dir = None;
        if let Some(d) = raw_dir {
            if self.shell.gamepad_nav_dir != Some(d) {
                self.shell.gamepad_nav_dir = Some(d);
                self.shell.gamepad_nav_next = self.time + 0.34;
                step_dir = Some(d);
            } else if self.time >= self.shell.gamepad_nav_next {
                self.shell.gamepad_nav_next = self.time + 0.11;
                step_dir = Some(d);
            }
        } else {
            self.shell.gamepad_nav_dir = None;
        }

        let cross_pressed = (pressed & btn::CROSS) != 0;
        if cross_pressed {
            self.shell.gamepad.trigger_haptic_tick(46);
            self.shell.gamepad_confirm_pending = true;
        }

        gamepad_begin_frame(ctx, self.shell.gamepad_mode, cross_pressed);

        if let Some(d) = step_dir {
            if let Some(rect) = gamepad_step_focus(ctx, d) {
                self.shell.gamepad.trigger_haptic_tick(22);
                // Auto-scroll focused lists when stepping near top/bottom viewport edges
                let sr = ctx.screen_rect();
                if d == GamepadDir::Down && rect.bottom() > sr.bottom() - 120.0 {
                    let nudge = (rect.bottom() - (sr.bottom() - 120.0)).max(56.0);
                    if self.has_modal() {
                        let base = self.shell.scroll_dev.target.unwrap_or(self.shell.scroll_dev.offset);
                        self.shell.scroll_dev.target = Some(base + nudge);
                    } else {
                        let base = self.shell.scroll_main.target.unwrap_or(self.scroll);
                        self.shell.scroll_main.target = Some(base + nudge);
                    }
                } else if d == GamepadDir::Up && rect.top() < sr.top() + 135.0 {
                    let nudge = ((sr.top() + 135.0) - rect.top()).max(56.0);
                    if self.has_modal() {
                        let base = self.shell.scroll_dev.target.unwrap_or(self.shell.scroll_dev.offset);
                        self.shell.scroll_dev.target = Some((base - nudge).max(0.0));
                    } else {
                        let base = self.shell.scroll_main.target.unwrap_or(self.scroll);
                        self.shell.scroll_main.target = Some((base - nudge).max(0.0));
                    }
                }
            } else if matches!(d, GamepadDir::Up | GamepadDir::Down) {
                // At top/bottom edge of visible items: scroll smoothly so off-screen rows enter focus!
                let nudge = if d == GamepadDir::Down { 110.0 } else { -110.0 };
                if self.has_modal() {
                    let base = self.shell.scroll_dev.target.unwrap_or(self.shell.scroll_dev.offset);
                    self.shell.scroll_dev.target = Some((base + nudge).max(0.0));
                } else {
                    let base = self.shell.scroll_main.target.unwrap_or(self.scroll);
                    self.shell.scroll_main.target = Some((base + nudge).max(0.0));
                }
            }
        }
    }
}
