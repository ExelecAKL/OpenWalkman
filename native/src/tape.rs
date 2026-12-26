// 1:1 Pure-SVG Sony Stereo Cassette Player TPS-L2 (1979) + 9 Authentic Swappable Sony Cassettes.
// Stretch-free aspect-locked rendering, 60-120 FPS mechanical physics, dynamic Song Title & Artist
// printed on each cassette's index strip, and Tape-mode hardware Volume +/- transport.

use crate::tape_sfx::DeckSfx;

const TPS_W: f32 = 760.0;
const TPS_H: f32 = 1160.0;
const TAPE_W: f32 = 720.0;
const TAPE_H: f32 = 1140.0;

// Exact canonical cassette reel & window coordinates (1:1 shared across all 9 SVG cassettes)
const TAPE_REEL_CX_FRAC: f32 = 327.0 / TAPE_W;
const TAPE_REEL_TOP_FRAC: f32 = 327.0 / TAPE_H;
const TAPE_REEL_BOT_FRAC: f32 = 813.0 / TAPE_H;
const TAPE_REEL_DIAM_FRAC: f32 = 146.0 / TAPE_W;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TapeSkin {
    Auto,
    Chf,
    Bhf,
    Ahf,
    Jhf,
    Duad,
    Ucx,
    UcxS,
    Metal,
    MetalMaster,
}

impl TapeSkin {
    const MODELS: [Self; 9] = [
        Self::Chf,
        Self::Bhf,
        Self::Ahf,
        Self::Jhf,
        Self::Duad,
        Self::Ucx,
        Self::UcxS,
        Self::Metal,
        Self::MetalMaster,
    ];

    fn as_key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Chf => "chf",
            Self::Bhf => "bhf",
            Self::Ahf => "ahf",
            Self::Jhf => "jhf",
            Self::Duad => "duad",
            Self::Ucx => "ucx",
            Self::UcxS => "ucx_s",
            Self::Metal => "metal",
            Self::MetalMaster => "metal_master",
        }
    }

    fn from_key(s: &str) -> Self {
        match s {
            "chf" => Self::Chf,
            "bhf" => Self::Bhf,
            "ahf" => Self::Ahf,
            "jhf" => Self::Jhf,
            "duad" => Self::Duad,
            "ucx" => Self::Ucx,
            "ucx_s" => Self::UcxS,
            "metal" => Self::Metal,
            "metal_master" => Self::MetalMaster,
            _ => Self::Auto,
        }
    }

    fn model_index(self) -> Option<usize> {
        Self::MODELS.iter().position(|&m| m == self)
    }

    fn from_model_index(idx: usize) -> Self {
        Self::MODELS[idx.min(Self::MODELS.len() - 1)]
    }

    /// Sony NW-A100 / NW-ZX500 authentic format-to-cassette automatic matcher.
    fn resolve_for_format(self, bits: u16, sample_rate: u32, label: &str) -> Self {
        if self != Self::Auto {
            return self;
        }
        let up = label.to_ascii_uppercase();
        if bits == 1 || up.contains("DSD") || up.contains("DSF") || up.contains("DFF") {
            return Self::MetalMaster;
        }
        if bits >= 24 || sample_rate >= 88_200 || up.contains("HI-RES") {
            return Self::Metal;
        }
        if up.contains("FLAC")
            || up.contains("ALAC")
            || up.contains("WAV")
            || up.contains("AIFF")
            || up.contains("APE")
            || up.contains("PCM")
        {
            return Self::UcxS;
        }
        if up.contains("AAC") || up.contains("M4A") || up.contains("OPUS") || up.contains("OGG") {
            return Self::Bhf;
        }
        Self::Chf
    }

    fn asset_name(self) -> &'static str {
        match self {
            Self::Auto | Self::Ahf => "tape_ahf",
            Self::Chf => "tape_chf",
            Self::Bhf => "tape_bhf",
            Self::Jhf => "tape_jhf",
            Self::Duad => "tape_duad",
            Self::Ucx => "tape_ucx",
            Self::UcxS => "tape_ucx_s",
            Self::Metal => "tape_metal",
            Self::MetalMaster => "tape_metal_master",
        }
    }

    #[allow(dead_code)]
    fn display_name(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Chf => "CHF 46",
            Self::Bhf => "BHF 46",
            Self::Ahf => "AHF 46",
            Self::Jhf => "JHF 46",
            Self::Duad => "DUAD 46",
            Self::Ucx => "UCX 46",
            Self::UcxS => "UCX-S 46",
            Self::Metal => "METALLIC 46",
            Self::MetalMaster => "Metal Master 46",
        }
    }

    #[allow(dead_code)]
    fn bias_label(self) -> &'static str {
        match self {
            Self::Auto => "AUTO BY FORMAT",
            Self::Chf | Self::Bhf | Self::Ahf => "TYPE I · NORMAL",
            Self::Jhf | Self::Ucx | Self::UcxS => "TYPE II · CrO2",
            Self::Duad => "TYPE III · Fe-Cr",
            Self::Metal | Self::MetalMaster => "TYPE IV · METAL",
        }
    }

    fn accent(self) -> Color32 {
        match self {
            Self::Auto => GOLD,
            Self::Chf => Color32::from_rgb(220, 79, 33),
            Self::Bhf => Color32::from_rgb(52, 168, 74),
            Self::Ahf => Color32::from_rgb(96, 130, 188),
            Self::Jhf => Color32::from_rgb(176, 177, 182),
            Self::Duad => Color32::from_rgb(185, 143, 90),
            Self::Ucx => Color32::from_rgb(177, 60, 182),
            Self::UcxS => Color32::from_rgb(156, 56, 52),
            Self::Metal => Color32::from_rgb(224, 194, 100),
            Self::MetalMaster => Color32::from_rgb(211, 202, 189),
        }
    }
}

/// Pure aspect-ratio-preserving uniform fit rectangle (mathematically zero stretching on any screen).
fn tape_fit_aspect(avail: Rect, target_w: f32, target_h: f32) -> Rect {
    let s = (avail.width().max(1.0) / target_w)
        .min(avail.height().max(1.0) / target_h)
        .max(0.01);
    Rect::from_center_size(avail.center(), vec2(target_w * s, target_h * s))
}

/// Strict safety gate for Tape-mode hardware Volume `+` (Play) / `-` (Stop) capture.
fn tape_volume_capture_gate(page: Page, modal_open: bool, enabled: bool) -> bool {
    page == Tape && !modal_open && enabled
}

#[cfg(any(windows, target_os = "android"))]
fn resolve_hotline_sony_transition(
    entering_hotline: bool,
    cur_mode: crate::xm::Noise,
    saved_prev: Option<crate::xm::Noise>,
) -> (crate::xm::Noise, Option<crate::xm::Noise>, &'static str) {
    use crate::xm::Noise;
    if entering_hotline {
        let prev = if cur_mode == Noise::Ambient {
            saved_prev.unwrap_or(Noise::Cancel)
        } else {
            cur_mode
        };
        (Noise::Ambient, Some(prev), "HOT LINE · Ambient Sound")
    } else {
        let restore = saved_prev.unwrap_or(Noise::Cancel);
        let lbl = match restore {
            Noise::Cancel => "HOT LINE · Noise Canceling",
            Noise::Off => "HOT LINE · Ambient Off",
            Noise::Ambient => "HOT LINE · Off",
        };
        (restore, None, lbl)
    }
}

// Hardware Volume Rocker Multi-Pattern Recognizer timing constants
const ROCKER_CHORD_WINDOW_S: f64 = 0.14;
const ROCKER_MULTI_TAP_WINDOW_S: f64 = 0.26;
const ROCKER_HOLD_THRESHOLD_S: f64 = 0.38;
const ROCKER_CHORD_MAX_HOLD_S: f64 = 0.45;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RockerBtn {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RockerInput {
    Press(RockerBtn),
    Release(RockerBtn),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TapeRockerAction {
    Play,
    StopOrEject,
    Next,
    Prev,
    ScrubStart(i8), // +1 = FF, -1 = REW
    ScrubEnd,
    HotLine,
    ToggleEject,
}

/// Pure-Rust hardware Volume `+` / `−` pattern state machine for TPS-L2 eyes-free control:
/// - Single `+` = Play · Single `−` = Stop / Eject
/// - Double `+` = Next Track (or Next Cassette) · Double `−` = Prev Track (or Prev Cassette)
/// - Hold `+` / `−` (>= 380 ms) = 7x live FF / REW whirl scrub until released
/// - Short Chord (`+` & `−` together) or Triple `+` = Orange HOT LINE toggle
/// - Triple `−` = Direct Eject / Switch Cassette door toggle even while playing
#[derive(Default, Clone, Debug)]
struct TapeRocker {
    up_down: bool,
    down_down: bool,
    active_btn: Option<RockerBtn>,
    press_at: f64,
    chord_started_at: Option<f64>,
    scrubbing: i8,
    pending_btn: Option<RockerBtn>,
    pending_count: u8,
    pending_last_up: f64,
}

impl TapeRocker {
    fn commit_tap(btn: RockerBtn, count: u8) -> TapeRockerAction {
        match (btn, count) {
            (RockerBtn::Up, 1) => TapeRockerAction::Play,
            (RockerBtn::Up, 2) => TapeRockerAction::Next,
            (RockerBtn::Up, _) => TapeRockerAction::HotLine,
            (RockerBtn::Down, 1) => TapeRockerAction::StopOrEject,
            (RockerBtn::Down, 2) => TapeRockerAction::Prev,
            (RockerBtn::Down, _) => TapeRockerAction::ToggleEject,
        }
    }

    fn is_pending(&self) -> bool {
        self.active_btn.is_some()
            || self.pending_btn.is_some()
            || self.chord_started_at.is_some()
            || self.scrubbing != 0
    }

    fn reset(&mut self) -> Option<TapeRockerAction> {
        let was_scrub = self.scrubbing != 0;
        *self = Self::default();
        was_scrub.then_some(TapeRockerAction::ScrubEnd)
    }

    fn on_input(&mut self, input: RockerInput, now: f64) -> Option<TapeRockerAction> {
        match input {
            RockerInput::Press(btn) => {
                match btn {
                    RockerBtn::Up => self.up_down = true,
                    RockerBtn::Down => self.down_down = true,
                }
                let other_down = match btn {
                    RockerBtn::Up => self.down_down,
                    RockerBtn::Down => self.up_down,
                };
                // Detect simultaneous `+` & `−` chord press
                if other_down
                    && self.scrubbing == 0
                    && self.chord_started_at.is_none()
                    && self.active_btn.is_some()
                    && (now - self.press_at) <= ROCKER_CHORD_WINDOW_S
                {
                    self.chord_started_at = Some(self.press_at);
                    self.pending_btn = None;
                    self.pending_count = 0;
                    return None;
                }
                if self.chord_started_at.is_some() || self.scrubbing != 0 {
                    return None;
                }
                // If user switched directly from one button's pending tap to the opposite button,
                // commit the previous button's tap cleanly without dropping it.
                let flushed = if let Some(prev) = self.pending_btn {
                    if prev != btn {
                        let c = self.pending_count;
                        self.pending_btn = None;
                        self.pending_count = 0;
                        Some(Self::commit_tap(prev, c))
                    } else {
                        None
                    }
                } else {
                    None
                };
                self.active_btn = Some(btn);
                self.press_at = now;
                flushed
            }
            RockerInput::Release(btn) => {
                match btn {
                    RockerBtn::Up => self.up_down = false,
                    RockerBtn::Down => self.down_down = false,
                }
                if let Some(t0) = self.chord_started_at {
                    if !self.up_down && !self.down_down {
                        self.chord_started_at = None;
                        self.active_btn = None;
                        if (now - t0) <= ROCKER_CHORD_MAX_HOLD_S {
                            return Some(TapeRockerAction::HotLine);
                        }
                    }
                    return None;
                }
                if self.scrubbing != 0 {
                    let matches_dir = (self.scrubbing > 0 && btn == RockerBtn::Up)
                        || (self.scrubbing < 0 && btn == RockerBtn::Down);
                    if matches_dir {
                        self.scrubbing = 0;
                        self.active_btn = None;
                        self.pending_btn = None;
                        self.pending_count = 0;
                        return Some(TapeRockerAction::ScrubEnd);
                    }
                    return None;
                }
                if self.active_btn == Some(btn) {
                    self.active_btn = None;
                    if self.pending_btn == Some(btn) {
                        self.pending_count = self.pending_count.saturating_add(1);
                    } else {
                        self.pending_btn = Some(btn);
                        self.pending_count = 1;
                    }
                    self.pending_last_up = now;
                    // Instant zero-latency commit on 3rd tap!
                    if self.pending_count >= 3 {
                        let count = self.pending_count;
                        self.pending_btn = None;
                        self.pending_count = 0;
                        return Some(Self::commit_tap(btn, count));
                    }
                }
                None
            }
        }
    }

    fn tick(&mut self, now: f64) -> Option<TapeRockerAction> {
        if self.chord_started_at.is_some() {
            return None;
        }
        if self.scrubbing == 0 {
            if let Some(btn) = self.active_btn {
                if (now - self.press_at) >= ROCKER_HOLD_THRESHOLD_S {
                    self.pending_btn = None;
                    self.pending_count = 0;
                    let dir = if btn == RockerBtn::Up { 1 } else { -1 };
                    self.scrubbing = dir;
                    return Some(TapeRockerAction::ScrubStart(dir));
                }
            }
        }
        if self.active_btn.is_none() {
            if let Some(btn) = self.pending_btn {
                if (now - self.pending_last_up) >= ROCKER_MULTI_TAP_WINDOW_S {
                    let count = self.pending_count;
                    self.pending_btn = None;
                    self.pending_count = 0;
                    return Some(Self::commit_tap(btn, count));
                }
            }
        }
        None
    }
}

/// Realistic Sony TPS-L2 progressive DC motor acceleration curve for hold-to-FF / hold-to-REW:
/// - 0.00s..0.55s: controllable 3.5x -> 6.0x cue/review speed so you can nail intros & choruses
/// - 0.55s..1.50s: brisk torque climb 6.0x -> 11.5x
/// - 1.50s..2.80s: full high-speed cassette wind cruise 11.5x -> 18.0x
fn tape_scrub_speed(held_secs: f32) -> f32 {
    let t = held_secs.max(0.0);
    if t <= 0.55 {
        let u = t / 0.55;
        3.5 + 2.5 * (u * u * (3.0 - 2.0 * u))
    } else if t <= 1.50 {
        let u = (t - 0.55) / 0.95;
        6.0 + 5.5 * (u * u * (3.0 - 2.0 * u))
    } else {
        let u = ((t - 1.50) / 1.30).clamp(0.0, 1.0);
        11.5 + 6.5 * (1.0 - (1.0 - u) * (1.0 - u))
    }
}

/// Smooth overshoot ease-out curve for crisp tactile mechanical clicks & cassette seating.
fn ease_out_back(v: f32) -> f32 {
    let t = v.clamp(0.0, 1.0) - 1.0;
    let c1 = 1.35;
    let c3 = c1 + 1.0;
    1.0 + c3 * t * t * t + c1 * t * t
}

fn tape_ellipsize(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn paint_rotated_sprite(
    painter: &Painter,
    tex: &TextureHandle,
    center: Pos2,
    diam: f32,
    angle: f32,
    tint: Color32,
) {
    let half = diam * 0.5;
    let (sa, ca) = angle.sin_cos();
    let mut quad = epaint::Mesh::with_texture(tex.id());
    for (lx, ly, u, v) in [
        (-half, -half, 0.0f32, 0.0f32),
        (half, -half, 1.0, 0.0),
        (half, half, 1.0, 1.0),
        (-half, half, 0.0, 1.0),
    ] {
        quad.vertices.push(epaint::Vertex {
            pos: center + vec2(lx * ca - ly * sa, lx * sa + ly * ca),
            uv: pos2(u, v),
            color: tint,
        });
    }
    quad.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(quad);
}

fn paint_textured_rect(painter: &Painter, tex: &TextureHandle, rect: Rect, tint: Color32) {
    painter.image(
        tex.id(),
        rect,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        tint,
    );
}

impl App {
    fn resolved_tape_skin(&self) -> TapeSkin {
        let s = self.song();
        let rate = s.info["rate"].as_u64().unwrap_or_default() as u32;
        self.shell
            .tape_skin
            .resolve_for_format(s.bits(), rate, s.label())
    }

    pub(super) fn tape_is_animating(&self) -> bool {
        if self.page != Tape {
            return false;
        }
        let target_door = if self.shell.tape_door_open { 1.0 } else { 0.0 };
        let target_play = if self.is_playing() { 1.0 } else { 0.0 };
        let target_hotline = if self.shell.tape_hotline_active { 1.0 } else { 0.0 };
        let target_vol = (self.volume() as f32 / self.shell.ceiling.max(1) as f32).clamp(0.0, 1.0);
        self.is_playing()
            || self.shell.tape_scrub_dir != 0
            || self.shell.tape_rocker.is_pending()
            || self.shell.tape_reel_vel.abs() > 0.03
            || (self.shell.tape_door_t - target_door).abs() > 0.0015
            || (self.shell.tape_play_t - target_play).abs() > 0.002
            || self.shell.tape_stop_t > 0.002
            || self.shell.tape_ff_t > 0.002
            || self.shell.tape_rew_t > 0.002
            || self.shell.tape_ff_kick > 0.002
            || self.shell.tape_rew_kick > 0.002
            || (self.shell.tape_vol_visual - target_vol).abs() > 0.002
            || (self.shell.tape_hotline_t - target_hotline).abs() > 0.002
            || self.shell.tape_carousel_dragging
            || self.shell.tape_carousel_vel.abs() > 0.01
            || (self.shell.tape_carousel_x - self.shell.tape_carousel_target).abs() > 0.002
    }

    fn deck_sound(&mut self, cue: DeckSfx) {
        // A selector dot also queues a visual ripple. Claim just this action,
        // even if deck sounds are disabled, leaving other Tape UI taps alone.
        self.shell.deck_action_at = Some(self.time);
        if !self.shell.sfx.deck || self.page != Tape { return; }
        let independent = matches!(cue, DeckSfx::PlayLatch | DeckSfx::Press |
            DeckSfx::Release | DeckSfx::TapeEnd);
        if cue == DeckSfx::PlayLatch && self.song().bits() == 1 { return; }
        self.shell.ambience.try_mix_sfx(&self.opts, crate::sfx::Event::deck(cue), independent);
    }

    pub(super) fn tape_set_door(&mut self, open: bool) {
        if self.shell.tape_door_open == open { return; }
        self.deck_sound(if open { DeckSfx::DoorOpen } else { DeckSfx::DoorClose });
        self.shell.tape_door_open = open;
        if open {
            let active = self.resolved_tape_skin();
            let idx = active.model_index().unwrap_or(2) as f32;
            self.shell.tape_carousel_target = idx;
            self.shell.tape_carousel_x = idx;
            self.shell.tape_carousel_vel = 0.0;
        }
    }

    fn tape_select_skin(&mut self, skin: TapeSkin) {
        let before = self.resolved_tape_skin();
        self.shell.tape_skin = skin;
        let after = self.resolved_tape_skin();
        if after != before {
            self.deck_sound(match after {
                TapeSkin::Metal | TapeSkin::MetalMaster => DeckSfx::MetalShell,
                _ => DeckSfx::Shell,
            });
        }
        if let Some(idx) = skin.model_index() {
            self.shell.tape_carousel_target = idx as f32;
        } else {
            let resolved = self.resolved_tape_skin();
            if let Some(idx) = resolved.model_index() {
                self.shell.tape_carousel_target = idx as f32;
            }
        }
        self.save();
    }

    /// Physical TPS-L2 PLAY key (or hardware Volume `+` / keyboard `+`):
    /// latches down, closes open door if needed, and starts/resumes playback.
    pub(super) fn tape_press_play(&mut self) {
        if self.shell.tape_door_open {
            self.shell.tape_door_open = false;
        }
        self.shell.tape_stop_t = 0.0;
        if !self.is_playing() {
            self.deck_sound(DeckSfx::PlayLatch);
            self.toggle();
        } else {
            self.deck_sound(DeckSfx::Key);
            // Subtle tactile re-press pulse if already playing
            self.pulse = self.time;
        }
    }

    /// Physical TPS-L2 STOP / EJECT bar (or hardware Volume `-` / keyboard `-`):
    /// pops PLAY out and pauses if playing; when already stopped, toggles the hinged Eject door.
    pub(super) fn tape_press_stop_eject(&mut self) {
        self.shell.tape_stop_t = 1.0;
        if self.is_playing() {
            self.deck_sound(DeckSfx::Stop);
            self.toggle();
        } else {
            let next = !self.shell.tape_door_open;
            self.tape_set_door(next);
        }
    }

        /// Physical 1979 TPS-L2 Orange HOT LINE talk-through button:
    /// When a supported Sony headphone (e.g. WH-1000XM5/XM6/XM4) is connected, switches to
    /// Ambient Sound and re-triggering restores the exact previous mode (Noise Canceling or Off).
    /// Falls back to gentle talk-through volume ducking for non-Sony audio outputs.
    pub(super) fn tape_toggle_hotline(&mut self, ctx: &Context) {
        let next = !self.shell.tape_hotline_active;
        self.deck_sound(if next { DeckSfx::HotlineOn } else { DeckSfx::HotlineOff });
        self.shell.tape_hotline_active = next;

        #[cfg(any(windows, target_os = "android"))]
        {
            if self.shell.headset_session.is_none() && std::env::var_os("WM_PREVIEW").is_none() {
                self.ensure_headset_session(ctx);
            }
            if let Some(h) = self.shell.headset.as_ref() {
                if let Some(cur_mode) = h.noise {
                    use crate::xm::Setting;
                    let (target, next_saved, lbl) = resolve_hotline_sony_transition(
                        next,
                        cur_mode,
                        self.shell.tape_hotline_prev_noise,
                    );
                    self.shell.tape_hotline_prev_noise = next_saved;
                    if !next {
                        if let Some(prev_vol) = self.shell.tape_hotline_prev_vol.take() {
                            self.set_volume(prev_vol);
                        }
                    }
                    if target != cur_mode {
                        self.send_headset_setting(ctx, Setting::Noise(target));
                    }
                    self.notice(lbl);
                    return;
                }
            }
        }
        #[cfg(not(any(windows, target_os = "android")))]
        let _ = ctx;

        // Authentic fallback talk-through ducking when no Sony NC headset is attached
        if next {
            let cur = self.volume();
            self.shell.tape_hotline_prev_vol = Some(cur);
            let ducked = ((cur as f32) * 0.28).round() as u8;
            self.set_volume(ducked.min(cur));
            self.notice("HOT LINE · Talk-Through Active");
        } else {
            if let Some(prev) = self.shell.tape_hotline_prev_vol.take() {
                self.set_volume(prev);
            }
            self.notice("HOT LINE · Off");
        }
    }

    fn tape_step_cassette(&mut self, delta: i32) {
        let n = TapeSkin::MODELS.len() as i32;
        let cur = if self.shell.tape_door_open {
            self.shell.tape_carousel_target.round() as i32
        } else {
            self.resolved_tape_skin().model_index().unwrap_or(2) as i32
        };
        let next = (cur + delta).rem_euclid(n) as usize;
        self.tape_select_skin(TapeSkin::from_model_index(next));
    }

    fn tape_skip(&mut self, forward: bool) {
        self.deck_sound(DeckSfx::Key);
        if forward {
            self.shell.tape_ff_kick = 1.0;
            self.step("next");
        } else {
            self.shell.tape_rew_kick = 1.0;
            self.step("prev");
        }
    }

    fn tape_apply_rocker_action(&mut self, ctx: &Context, action: TapeRockerAction) {
        #[cfg(target_os = "android")]
        if action != TapeRockerAction::ScrubEnd {
            crate::android_bt::tape_haptic_click();
        }
        match action {
            TapeRockerAction::Play => self.tape_press_play(),
            TapeRockerAction::StopOrEject => self.tape_press_stop_eject(),
            TapeRockerAction::Next => {
                if self.shell.tape_door_open {
                    self.tape_step_cassette(1);
                } else {
                    self.tape_skip(true);
                }
            }
            TapeRockerAction::Prev => {
                if self.shell.tape_door_open {
                    self.tape_step_cassette(-1);
                } else {
                    self.tape_skip(false);
                }
            }
            TapeRockerAction::ScrubStart(dir) => {
                if self.shell.tape_door_open {
                    self.tape_step_cassette(if dir > 0 { 1 } else { -1 });
                } else {
                    self.tape_begin_scrub(dir, true);
                }
            }
            TapeRockerAction::ScrubEnd => {
                self.tape_end_scrub();
            }
            TapeRockerAction::HotLine => {
                if self.shell.tape_door_open {
                    let cur = self.resolved_tape_skin();
                    let next = if self.shell.tape_skin == TapeSkin::Auto {
                        cur
                    } else {
                        TapeSkin::Auto
                    };
                    self.tape_select_skin(next);
                } else {
                    self.tape_toggle_hotline(ctx);
                }
            }
            TapeRockerAction::ToggleEject => {
                let next = !self.shell.tape_door_open;
                self.tape_set_door(next);
            }
        }
        ctx.request_repaint();
    }

    fn tape_begin_scrub(&mut self, dir: i8, via_rocker: bool) {
        let dir = dir.clamp(-1, 1);
        if dir == 0 {
            return;
        }
        let fresh = self.shell.tape_scrub_dir != dir;
        self.shell.tape_scrub_dir = dir;
        if via_rocker {
            self.shell.tape_ff_rocker_held = dir > 0;
            self.shell.tape_rew_rocker_held = dir < 0;
        }
        if fresh {
            self.shell.tape_scrub_held_secs = 0.0;
            self.shell.tape_scrub_haptic_accum = 0.0;
            #[cfg(target_os = "android")]
            crate::android_bt::tape_haptic_click();
            let dur = self.song().duration().max(0.001);
            let speed = tape_scrub_speed(0.0);
            let engaged = self
                .player
                .lock()
                .ok()
                .and_then(|g| {
                    g.as_ref().map(|p| {
                        p.set_tape_scrub(dir, speed, dur);
                        true
                    })
                })
                .unwrap_or(false);
            self.shell.tape_scrub_streaming = engaged;
            self.shell.tape_wind_end = false;
            if !engaged {
                self.deck_sound(DeckSfx::Press);
            }
        }
    }

    fn tape_end_scrub(&mut self) {
        let was_scrub = self.shell.tape_scrub_dir != 0 || self.shell.tape_scrub_streaming;
        self.shell.tape_ff_rocker_held = false;
        self.shell.tape_rew_rocker_held = false;
        self.shell.tape_scrub_dir = 0;
        self.shell.tape_scrub_held_secs = 0.0;
        self.shell.tape_scrub_haptic_accum = 0.0;
        let streamed = self.shell.tape_scrub_streaming;
        self.shell.tape_scrub_streaming = false;
        if streamed {
            let dur = self.song().duration().max(0.001);
            if let Ok(g) = self.player.lock() {
                if let Some(p) = g.as_ref() {
                    p.set_tape_scrub(0, 4.0, dur);
                }
            }
            #[cfg(target_os = "android")]
            crate::android_bt::tape_haptic_click();
            self.sync_bg_deck();
            self.save();
            self.sync_os_media(true);
        } else if was_scrub {
            crate::ambience::wind(&self.opts, 0.);
            if self.page == Tape && !self.has_modal() {
                self.deck_sound(DeckSfx::Release);
            }
            #[cfg(target_os = "android")]
            crate::android_bt::tape_haptic_click();
            let target = self.position;
            self.jump(target);
        }
    }

    /// Polls Tape-mode hardware Volume `+` / `−` patterns (Android) and PC keyboard shortcuts strictly on `Page::Tape`.
    pub(super) fn tape_handle_keys(&mut self, ctx: &Context) {
        let capture = tape_volume_capture_gate(self.page, self.has_modal(), self.shell.tape_vol_keys);
        #[cfg(target_os = "android")]
        {
            android_audio_host()
                .tape_active
                .store(self.page == Tape, std::sync::atomic::Ordering::Relaxed);
            let resume_gen = crate::android_bt::resume_generation();
            let resumed = resume_gen != self.shell.tape_resume_gen;
            if resumed {
                self.shell.tape_resume_gen = resume_gen;
                if let Some(end_act) = self.shell.tape_rocker.reset() {
                    self.tape_apply_rocker_action(ctx, end_act);
                }
                self.shell.tape_ff_rocker_held = false;
                self.shell.tape_rew_rocker_held = false;
            }
            if resumed || self.shell.tape_vol_capture_synced != capture {
                self.shell.tape_vol_capture_synced = capture;
                crate::android_bt::set_tape_volume_transport(capture);
            }
            if capture {
                while let Some(ev) = crate::android_bt::poll_tape_rocker_event() {
                    let input = match ev {
                        crate::android_bt::TapeRockerEvent::VolUpDown => {
                            RockerInput::Press(RockerBtn::Up)
                        }
                        crate::android_bt::TapeRockerEvent::VolUpUp => {
                            RockerInput::Release(RockerBtn::Up)
                        }
                        crate::android_bt::TapeRockerEvent::VolDownDown => {
                            RockerInput::Press(RockerBtn::Down)
                        }
                        crate::android_bt::TapeRockerEvent::VolDownUp => {
                            RockerInput::Release(RockerBtn::Down)
                        }
                    };
                    if let Some(act) = self.shell.tape_rocker.on_input(input, self.time) {
                        self.tape_apply_rocker_action(ctx, act);
                    }
                    ctx.request_repaint();
                }
                if let Some(act) = self.shell.tape_rocker.tick(self.time) {
                    self.tape_apply_rocker_action(ctx, act);
                }
                // Keep timing crisp (16ms while multi-tap/hold active, 33ms idle poll)
                let wait_ms = if self.shell.tape_rocker.is_pending() {
                    16
                } else {
                    33
                };
                ctx.request_repaint_after(Duration::from_millis(wait_ms));
            } else if let Some(end_act) = self.shell.tape_rocker.reset() {
                self.tape_apply_rocker_action(ctx, end_act);
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = capture;
            if self.page != Tape || self.has_modal() {
                if let Some(end_act) = self.shell.tape_rocker.reset() {
                    self.tape_apply_rocker_action(ctx, end_act);
                }
            }
        }

        if self.page != Tape || self.has_modal() || self.shell.searching || ctx.wants_keyboard_input() {
            if self.shell.tape_scrub_dir != 0 || self.shell.tape_scrub_streaming {
                self.tape_end_scrub();
            }
            self.shell.tape_ff_held_since = None;
            self.shell.tape_rew_held_since = None;
            return;
        }
        let (k_plus_p, k_plus_r, k_minus_p, k_minus_r, k_eject, k_left, k_right, k_enter) =
            ctx.input(|i| {
                (
                    i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals),
                    i.key_released(Key::Plus) || i.key_released(Key::Equals),
                    i.key_pressed(Key::Minus),
                    i.key_released(Key::Minus),
                    i.key_pressed(Key::E),
                    i.key_pressed(Key::ArrowLeft),
                    i.key_pressed(Key::ArrowRight),
                    i.key_pressed(Key::Enter),
                )
            });
        if self.shell.tape_vol_keys {
            for (cond, inp) in [
                (k_plus_p, RockerInput::Press(RockerBtn::Up)),
                (k_plus_r, RockerInput::Release(RockerBtn::Up)),
                (k_minus_p, RockerInput::Press(RockerBtn::Down)),
                (k_minus_r, RockerInput::Release(RockerBtn::Down)),
            ] {
                if cond {
                    if let Some(act) = self.shell.tape_rocker.on_input(inp, self.time) {
                        self.tape_apply_rocker_action(ctx, act);
                    }
                }
            }
            if let Some(act) = self.shell.tape_rocker.tick(self.time) {
                self.tape_apply_rocker_action(ctx, act);
            }
            if self.shell.tape_rocker.is_pending() {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }
        if k_eject {
            let next = !self.shell.tape_door_open;
            self.tape_set_door(next);
        }
        if self.shell.tape_door_open {
            if k_left {
                self.tape_step_cassette(-1);
            } else if k_right {
                self.tape_step_cassette(1);
            } else if k_enter {
                self.tape_set_door(false);
            }
        }
    }

    /// Advances 60-120 FPS TPS-L2 mechanical springs, reel inertia, door hinge, and carousel momentum.
    fn tape_step_physics(&mut self, ctx: &Context) {
        let dt = ctx.input(|i| i.stable_dt.clamp(0.001, 0.045));
        let playing = self.is_playing();
        let dur = self.song().duration().max(0.001);
        let frac = (self.position / dur).clamp(0.0, 1.0) as f32;

        // 1. Target reel speed (rad/s): motor torque ramp-up on PLAY, progressive real-world
        //    FF/REW motor whirl (3.5x -> 18x), and authentic flywheel coast-down on release!
        let live_scrub_speed = if self.shell.tape_scrub_dir != 0 {
            self.shell.tape_scrub_held_secs += dt;
            tape_scrub_speed(self.shell.tape_scrub_held_secs)
        } else {
            0.0
        };
        let target_vel = if self.shell.tape_scrub_dir != 0 {
            let flutter = 1.0 + 0.045 * ((self.time * 42.0).sin() as f32);
            (self.shell.tape_scrub_dir as f32) * (5.2 + live_scrub_speed * 1.15) * flutter
        } else if playing {
            2.45
        } else {
            0.0
        };
        let vel_rate = if target_vel.abs() > self.shell.tape_reel_vel.abs() {
            if self.shell.tape_scrub_dir != 0 { 6.5 } else { 9.5 }
        } else {
            5.4
        };
        self.shell.tape_reel_vel +=
            (target_vel - self.shell.tape_reel_vel) * (1.0 - (-vel_rate * dt).exp());
        if self.shell.tape_reel_vel.abs() < 0.012 && target_vel == 0.0 {
            self.shell.tape_reel_vel = 0.0;
        }
        // Authentic tape-pack physics: fuller spool spins slightly slower, emptier spool faster!
        let top_factor = 0.88 + 0.34 * frac;
        let bot_factor = 1.22 - 0.34 * frac;
        self.shell.tape_reel_top_ang =
            (self.shell.tape_reel_top_ang - self.shell.tape_reel_vel * top_factor * dt)
                .rem_euclid(std::f32::consts::TAU);
        self.shell.tape_reel_bot_ang =
            (self.shell.tape_reel_bot_ang - self.shell.tape_reel_vel * bot_factor * dt)
                .rem_euclid(std::f32::consts::TAU);
        self.shell.tape_ribbon_phase =
            (self.shell.tape_ribbon_phase + self.shell.tape_reel_vel * 0.45 * dt).rem_euclid(1.0);

        // Live FF / REW scrub position & real-time Cue/Review audio sync while held!
        if self.shell.tape_scrub_dir != 0 {
            let dir = self.shell.tape_scrub_dir;
            let mut hit_boundary = false;
            // A player can appear or retire mid-hold (for example a headset
            // starts playback). Never leave both motors running.
            if let Ok(g) = self.player.lock() {
                if let Some(p) = g.as_ref() {
                    if !self.shell.tape_scrub_streaming {
                        crate::ambience::wind(&self.opts, 0.);
                    }
                    self.shell.tape_scrub_streaming = true;
                    p.set_tape_scrub(dir, live_scrub_speed, dur);
                    hit_boundary = p.take_tape_boundary() != 0;
                } else {
                    self.shell.tape_scrub_streaming = false;
                }
            }
            if !self.shell.tape_scrub_streaming {
                let delta = (dir as f64) * (live_scrub_speed as f64) * (dt as f64);
                let next_pos = (self.position + delta).clamp(0.0, dur);
                let at_end = self.song().duration() > 0. &&
                    ((dir < 0 && next_pos <= 0.001) || (dir > 0 && next_pos >= dur - 0.01));
                if at_end && !self.shell.tape_wind_end {
                    self.shell.tape_wind_end = true;
                    crate::ambience::wind(&self.opts, 0.);
                    self.deck_sound(DeckSfx::TapeEnd);
                    hit_boundary = true;
                } else if !self.shell.tape_wind_end {
                    crate::ambience::wind(&self.opts, live_scrub_speed);
                }
                self.position = next_pos;
            }
            // Tactile rhythmic Android haptic reel-ticks that accelerate naturally with tape RPM!
            #[cfg(target_os = "android")]
            {
                if hit_boundary {
                    crate::android_bt::tape_haptic_click();
                } else {
                    let tick_period = (0.155 - (live_scrub_speed / 18.0) * 0.070).clamp(0.080, 0.155);
                    self.shell.tape_scrub_haptic_accum += dt;
                    if self.shell.tape_scrub_haptic_accum >= tick_period {
                        self.shell.tape_scrub_haptic_accum -= tick_period;
                        crate::android_bt::tape_haptic_click();
                    }
                }
            }
            #[cfg(not(target_os = "android"))]
            let _ = hit_boundary;
        }

        // 2. Mechanical spring button depressions, tap kicks, volume slider glide, & hinged door animation
        let lerp_exp = |cur: f32, target: f32, speed: f32| -> f32 {
            let v = cur + (target - cur) * (1.0 - (-speed * dt).exp());
            if (v - target).abs() < 0.001 {
                target
            } else {
                v
            }
        };
        let door_target = if self.shell.tape_door_open { 1.0 } else { 0.0 };
        let door_speed = if self.shell.tape_door_open { 7.2 } else { 9.2 };
        self.shell.tape_door_t = lerp_exp(self.shell.tape_door_t, door_target, door_speed);
        self.shell.tape_play_t = lerp_exp(
            self.shell.tape_play_t,
            if playing { 1.0 } else { 0.0 },
            16.5,
        );
        self.shell.tape_stop_t = lerp_exp(self.shell.tape_stop_t, 0.0, 12.0);
        self.shell.tape_ff_kick = lerp_exp(self.shell.tape_ff_kick, 0.0, 11.5);
        self.shell.tape_rew_kick = lerp_exp(self.shell.tape_rew_kick, 0.0, 11.5);
        self.shell.tape_ff_t = lerp_exp(
            self.shell.tape_ff_t,
            if self.shell.tape_ff_held_since.is_some() || self.shell.tape_ff_rocker_held {
                1.0
            } else {
                0.0
            },
            20.0,
        );
        self.shell.tape_rew_t = lerp_exp(
            self.shell.tape_rew_t,
            if self.shell.tape_rew_held_since.is_some() || self.shell.tape_rew_rocker_held {
                1.0
            } else {
                0.0
            },
            20.0,
        );
        self.shell.tape_hotline_t = lerp_exp(
            self.shell.tape_hotline_t,
            if self.shell.tape_hotline_active { 1.0 } else { 0.0 },
            15.0,
        );
        let vol_target = (self.volume() as f32 / self.shell.ceiling.max(1) as f32).clamp(0.0, 1.0);
        self.shell.tape_vol_visual = lerp_exp(
            self.shell.tape_vol_visual,
            vol_target,
            if self.shell.tape_vol_dragging { 34.0 } else { 18.0 },
        );

        // 3. Smooth horizontal cassette switcher carousel physics & snap
        if !self.shell.tape_carousel_dragging {
            if self.shell.tape_carousel_vel.abs() > 0.02 {
                self.shell.tape_carousel_x += self.shell.tape_carousel_vel * dt;
                self.shell.tape_carousel_vel *= (-7.5 * dt).exp();
                let max_i = (TapeSkin::MODELS.len() - 1) as f32;
                if self.shell.tape_carousel_x < 0.0 || self.shell.tape_carousel_x > max_i {
                    self.shell.tape_carousel_x = self.shell.tape_carousel_x.clamp(0.0, max_i);
                    self.shell.tape_carousel_vel = 0.0;
                }
                if self.shell.tape_carousel_vel.abs() <= 0.18 {
                    self.shell.tape_carousel_vel = 0.0;
                    let snapped = self
                        .shell
                        .tape_carousel_x
                        .round()
                        .clamp(0.0, max_i) as usize;
                    self.tape_select_skin(TapeSkin::from_model_index(snapped));
                }
            } else {
                self.shell.tape_carousel_x = lerp_exp(
                    self.shell.tape_carousel_x,
                    self.shell.tape_carousel_target,
                    12.5,
                );
            }
        }
    }

    /// Renders any of the 9 authentic vertical Sony cassettes at exact aspect-locked `cassette_rect`,
    /// with 100% concentric spinning hubs, live growing/shrinking magnetic tape pancakes,
    /// and dynamic vertical `-90°` Song Title & Artist printed neatly onto the index strip!
    fn render_sony_cassette(
        &mut self,
        painter: &Painter,
        ctx: &Context,
        cassette_rect: Rect,
        skin: TapeSkin,
        use_brass_spindle: bool,
        show_index_text: bool,
        alpha: f32,
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.01 {
            return;
        }
        let tint = Color32::from_rgba_unmultiplied(255, 255, 255, (a * 255.0) as u8);
        let cw = cassette_rect.width();
        let ch = cassette_rect.height();
        let top_c = pos2(
            cassette_rect.left() + cw * TAPE_REEL_CX_FRAC,
            cassette_rect.top() + ch * TAPE_REEL_TOP_FRAC,
        );
        let bot_c = pos2(
            cassette_rect.left() + cw * TAPE_REEL_CX_FRAC,
            cassette_rect.top() + ch * TAPE_REEL_BOT_FRAC,
        );
        let reel_diam = cw * TAPE_REEL_DIAM_FRAC;
        let dur = self.song().duration().max(0.001);
        let frac = (self.position / dur).clamp(0.0, 1.0) as f32;

        // 1. Dark tape chamber behind transparent window & reel cutouts
        let chamber = if skin == TapeSkin::MetalMaster {
            Rect::from_min_max(
                pos2(
                    cassette_rect.left() + cw * (250.0 / TAPE_W),
                    cassette_rect.top() + ch * (248.0 / TAPE_H),
                ),
                pos2(
                    cassette_rect.left() + cw * (404.0 / TAPE_W),
                    cassette_rect.top() + ch * (892.0 / TAPE_H),
                ),
            )
        } else {
            Rect::from_min_max(
                pos2(
                    cassette_rect.left() + cw * (248.0 / TAPE_W),
                    cassette_rect.top() + ch * (248.0 / TAPE_H),
                ),
                pos2(
                    cassette_rect.left() + cw * (406.0 / TAPE_W),
                    cassette_rect.top() + ch * (892.0 / TAPE_H),
                ),
            )
        };
        painter.rect_filled(
            chamber,
            6.0,
            Color32::from_rgba_unmultiplied(12, 11, 10, (a * 255.0) as u8),
        );

        // 2. Live Magnetic Oxide Tape Pancakes clipped cleanly to the viewing window!
        let win_rect = if skin == TapeSkin::MetalMaster {
            Rect::from_min_max(
                pos2(
                    cassette_rect.left() + cw * (302.0 / TAPE_W),
                    cassette_rect.top() + ch * (432.0 / TAPE_H),
                ),
                pos2(
                    cassette_rect.left() + cw * (352.0 / TAPE_W),
                    cassette_rect.top() + ch * (708.0 / TAPE_H),
                ),
            )
        } else {
            Rect::from_min_max(
                pos2(
                    cassette_rect.left() + cw * (256.0 / TAPE_W),
                    cassette_rect.top() + ch * (432.0 / TAPE_H),
                ),
                pos2(
                    cassette_rect.left() + cw * (398.0 / TAPE_W),
                    cassette_rect.top() + ch * (708.0 / TAPE_H),
                ),
            )
        };
        let win_p = painter.with_clip_rect(win_rect.intersect(painter.clip_rect()));
        // Subtle metallic rear backplate mesh inside center of viewing window
        win_p.rect_filled(
            win_rect.shrink2(vec2(cw * 0.012, ch * 0.045)),
            2.0,
            Color32::from_rgba_unmultiplied(36, 34, 31, (a * 120.0) as u8),
        );
        // Supply (top) shrinks as Take-up (bottom) grows from 0% -> 100%!
        let r_min = cw * (90.0 / TAPE_W);
        let r_max = cw * (206.0 / TAPE_W);
        let r_top = r_max - (r_max - r_min) * frac;
        let r_bot = r_min + (r_max - r_min) * frac;
        let oxide_dark = Color32::from_rgba_unmultiplied(24, 20, 17, (a * 255.0) as u8);
        let oxide_mid = Color32::from_rgba_unmultiplied(46, 38, 32, (a * 210.0) as u8);
        let oxide_rim = Color32::from_rgba_unmultiplied(74, 62, 52, (a * 165.0) as u8);
        for (center, rad) in [(top_c, r_top), (bot_c, r_bot)] {
            win_p.circle_filled(center, rad, oxide_dark);
            win_p.circle_stroke(center, rad * 0.88, Stroke::new((cw * 0.008).max(1.0), oxide_mid));
            win_p.circle_stroke(center, rad * 0.72, Stroke::new((cw * 0.006).max(0.8), oxide_mid));
            win_p.circle_stroke(center, rad, Stroke::new((cw * 0.005).max(0.8), oxide_rim));
        }
        // Subtle animated magnetic oxide sheen gliding across the tape ribbon as the motor turns!
        if self.shell.tape_reel_vel.abs() > 0.08 {
            let phase = self.shell.tape_ribbon_phase;
            let glint_y = win_rect.top() + win_rect.height() * phase;
            let speed_boost = (self.shell.tape_reel_vel.abs() / 16.5).clamp(0.22, 1.0);
            win_p.line_segment(
                [
                    pos2(win_rect.left() + cw * 0.02, glint_y),
                    pos2(win_rect.right() - cw * 0.02, glint_y),
                ],
                Stroke::new(
                    (cw * 0.012).max(1.2),
                    Color32::from_rgba_unmultiplied(
                        215,
                        196,
                        164,
                        (a * speed_boost * 34.0) as u8,
                    ),
                ),
            );
        }

        // 3. 100% Concentric Rotating Spindles / Reels!
        let reel_tex = self.icon_tex(
            ctx,
            if use_brass_spindle {
                "tps_l2_spindle"
            } else {
                "tps_l2_reel_dark"
            },
        );
        paint_rotated_sprite(
            painter,
            &reel_tex,
            top_c,
            reel_diam,
            self.shell.tape_reel_top_ang,
            tint,
        );
        paint_rotated_sprite(
            painter,
            &reel_tex,
            bot_c,
            reel_diam,
            self.shell.tape_reel_bot_ang,
            tint,
        );

        // 4. Crisp Pure-SVG Cassette Shell Overlay (transparent reel & window cutouts reveal reels/tape!)
        let shell_tex = self.icon_tex(ctx, skin.asset_name());
        paint_textured_rect(painter, &shell_tex, cassette_rect, tint);

        // 5. Dynamic Song Title & Artist Printed Vertically (-90°) on Each Cassette's Index Strip!
        // Placed cleanly inside the inner ruled columns so both lines stay legible when ejected
        // AND peek cleanly inside the TPS-L2 smoked acrylic viewing window without clipping.
        if show_index_text && cw >= 110.0 {
            let title_raw = self.song().text("title").to_owned();
            let artist_raw = self.song().text("artist").to_owned();
            let title = tape_ellipsize(&title_raw, 34);
            let artist = tape_ellipsize(&artist_raw, 36);

            let (title_col_x, artist_col_x, base_y, max_len_px, title_col, artist_col) =
                match skin {
                    TapeSkin::MetalMaster => (
                        cassette_rect.left() + cw * (72.0 / TAPE_W),
                        cassette_rect.left() + cw * (110.0 / TAPE_W),
                        cassette_rect.top() + ch * (936.0 / TAPE_H),
                        ch * (310.0 / TAPE_H),
                        Color32::from_rgba_unmultiplied(78, 70, 60, (a * 235.0) as u8),
                        Color32::from_rgba_unmultiplied(102, 92, 80, (a * 210.0) as u8),
                    ),
                    TapeSkin::Metal => (
                        cassette_rect.left() + cw * (78.0 / TAPE_W),
                        cassette_rect.left() + cw * (134.0 / TAPE_W),
                        cassette_rect.top() + ch * (936.0 / TAPE_H),
                        ch * (780.0 / TAPE_H),
                        Color32::from_rgba_unmultiplied(24, 24, 26, (a * 240.0) as u8),
                        Color32::from_rgba_unmultiplied(64, 62, 58, (a * 220.0) as u8),
                    ),
                    TapeSkin::Ucx | TapeSkin::UcxS => (
                        cassette_rect.left() + cw * (130.0 / TAPE_W),
                        cassette_rect.left() + cw * (174.0 / TAPE_W),
                        cassette_rect.top() + ch * (946.0 / TAPE_H),
                        ch * (780.0 / TAPE_H),
                        Color32::from_rgba_unmultiplied(24, 26, 32, (a * 240.0) as u8),
                        Color32::from_rgba_unmultiplied(68, 70, 78, (a * 220.0) as u8),
                    ),
                    _ => (
                        cassette_rect.left() + cw * (126.0 / TAPE_W),
                        cassette_rect.left() + cw * (178.0 / TAPE_W),
                        cassette_rect.top() + ch * (946.0 / TAPE_H),
                        ch * (780.0 / TAPE_H),
                        Color32::from_rgba_unmultiplied(24, 26, 30, (a * 240.0) as u8),
                        Color32::from_rgba_unmultiplied(66, 68, 74, (a * 220.0) as u8),
                    ),
                };

            let title_sz = (cw * (28.0 / TAPE_W)).clamp(8.5, 20.0);
            let artist_sz = (cw * (22.0 / TAPE_W)).clamp(7.5, 16.5);
            let title_g = painter.layout_no_wrap(
                title,
                FontId::new(title_sz, FontFamily::Name("SST Bold".into())),
                title_col,
            );
            let artist_g = painter.layout_no_wrap(
                artist,
                FontId::new(artist_sz, FontFamily::Name("SST Medium".into())),
                artist_col,
            );
            let label_clip = Rect::from_min_max(
                pos2(cassette_rect.left() + cw * 0.08, base_y - max_len_px),
                pos2(cassette_rect.left() + cw * 0.34, base_y + 4.0),
            )
            .intersect(painter.clip_rect());
            let lp = painter.with_clip_rect(label_clip);
            let mut ts = epaint::TextShape::new(pos2(title_col_x, base_y), title_g, title_col);
            ts.angle = -std::f32::consts::FRAC_PI_2;
            lp.add(Shape::Text(ts));
            let mut as_ = epaint::TextShape::new(pos2(artist_col_x, base_y), artist_g, artist_col);
            as_.angle = -std::f32::consts::FRAC_PI_2;
            lp.add(Shape::Text(as_));
        }
    }

    /// Renders the 1:1 Interactive Sony TPS-L2 Hardware Unit inside `tps_rect` (exact 760:1160 aspect ratio!)
    /// with true hinged door-open swing animation (`door_hinge: 0.0..1.0`) and spring mechanical keys!
    fn render_tps_l2_hardware(
        &mut self,
        painter: &Painter,
        ctx: &Context,
        tps_rect: Rect,
        skin: TapeSkin,
        door_hinge: f32,
        hide_loaded_tape: bool,
        allow_input: bool,
        alpha: f32,
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.01 {
            return;
        }
        let s = tps_rect.width() / TPS_W;
        let to_rect = |x: f32, y: f32, w: f32, h: f32| -> Rect {
            Rect::from_min_size(tps_rect.min + vec2(x * s, y * s), vec2(w * s, h * s))
        };
        let to_pt = |x: f32, y: f32| -> Pos2 { tps_rect.min + vec2(x * s, y * s) };
        let tint = Color32::from_rgba_unmultiplied(255, 255, 255, (a * 255.0) as u8);

        let (p_pos, p_pressed, p_down, p_released, p_clicked) = if allow_input {
            ctx.input(|i| {
                (
                    i.pointer.interact_pos(),
                    i.pointer.primary_pressed(),
                    i.pointer.primary_down(),
                    i.pointer.primary_released(),
                    i.pointer.primary_clicked(),
                )
            })
        } else {
            (None, false, false, false, false)
        };

        // Grounded studio drop shadow beneath the TPS-L2 aluminum body
        let body_shadow = to_rect(16.0, 52.0, 680.0, 1060.0);
        for (expand, dy, op) in [(16.0f32, 12.0f32, 34u8), (7.0, 6.0, 64)] {
            painter.rect_filled(
                body_shadow.expand(expand * s).translate(vec2(0.0, dy * s)),
                24.0 * s,
                Color32::from_black_alpha(((op as f32) * a) as u8),
            );
        }

        // 1. Protruding Mechanical Hardware Keys (rendered behind chassis bevel so they physically slide INWARD!)
        let hotline_dy = 9.5 * self.shell.tape_hotline_t;
        let hotline_rect = to_rect(166.0, 14.0 + hotline_dy, 100.0, 50.0);
        let hotline_tex = self.icon_tex(ctx, "tps_l2_hotline");
        paint_textured_rect(painter, &hotline_tex, hotline_rect, tint);
        if self.shell.tape_hotline_t > 0.02 {
            painter.rect_stroke(
                hotline_rect.shrink(1.0 * s),
                7.0 * s,
                Stroke::new(
                    2.0 * s,
                    Color32::from_rgba_unmultiplied(
                        255,
                        196,
                        72,
                        (self.shell.tape_hotline_t * 175.0 * a) as u8,
                    ),
                ),
                StrokeKind::Outside,
            );
        }

        let ff_press = self.shell.tape_ff_t.max(self.shell.tape_ff_kick);
        let rew_press = self.shell.tape_rew_t.max(self.shell.tape_rew_kick);
        let ff_dx = -17.0 * ff_press;
        let rew_dx = -17.0 * rew_press;
        let play_dx = -20.5 * ease_out_back(self.shell.tape_play_t).clamp(0.0, 1.08);
        let stop_dx = -14.0 * self.shell.tape_stop_t;

        let ff_rect = to_rect(678.0 + ff_dx, 172.0, 72.0, 80.0);
        let rew_rect = to_rect(678.0 + rew_dx, 266.0, 72.0, 80.0);
        let play_rect = to_rect(678.0 + play_dx, 366.0, 76.0, 134.0);
        let stop_rect = to_rect(648.0 + stop_dx, 514.0, 74.0, 120.0);

        let key_knurled = self.icon_tex(ctx, "tps_l2_key_knurled");
        let key_play = self.icon_tex(ctx, "tps_l2_key_play");
        let key_stop = self.icon_tex(ctx, "tps_l2_key_stop");
        paint_textured_rect(painter, &key_knurled, ff_rect, tint);
        paint_textured_rect(painter, &key_knurled, rew_rect, tint);
        paint_textured_rect(painter, &key_play, play_rect, tint);

        // 2. Main TPS-L2 Brushed Navy Cap + Brushed Silver Right Housing + Bay Recess
        let chassis_tex = self.icon_tex(ctx, "tps_l2_chassis");
        paint_textured_rect(painter, &chassis_tex, tps_rect, tint);

        // Live Breathing Glowing Red OPERATION LED at (484, 52) when playing!
        if self.shell.tape_play_t > 0.02 {
            let led_c = to_pt(484.0, 52.0);
            let breath = 0.86 + 0.14 * ((self.time * 3.1).sin() as f32);
            let glow_a = (self.shell.tape_play_t * breath * a).clamp(0.0, 1.0);
            painter.circle_filled(
                led_c,
                18.0 * s,
                Color32::from_rgba_unmultiplied(255, 52, 42, (glow_a * 68.0) as u8),
            );
            painter.circle_filled(
                led_c,
                10.0 * s,
                Color32::from_rgba_unmultiplied(255, 76, 60, (glow_a * 145.0) as u8),
            );
            painter.circle_filled(
                led_c,
                5.4 * s,
                Color32::from_rgba_unmultiplied(255, 132, 108, (glow_a * 255.0) as u8),
            );
        }

        // STOP / EJECT recessed silver bar on top of right housing
        paint_textured_rect(painter, &key_stop, stop_rect, tint);

        // 3. Functional Silver Dual LEFT / RIGHT VOLUME Slider Knob smoothly tracking Walkman volume!
        let ceil = self.shell.ceiling.max(1) as f32;
        let vol_frac = self.shell.tape_vol_visual.clamp(0.0, 1.0);
        let knob_y_top = 702.0;
        let knob_y_bot = 874.0;
        let knob_y = knob_y_bot - (knob_y_bot - knob_y_top) * vol_frac;
        let vol_knob_rect = to_rect(616.0, knob_y, 52.0, 72.0);
        let vol_knob_tex = self.icon_tex(ctx, "tps_l2_vol_knob");
        paint_textured_rect(painter, &vol_knob_tex, vol_knob_rect, tint);

        // 4. Loaded Sony Cassette sitting inside the TPS-L2 Bay (exact 720:1140 proportions!)
        // When `hide_loaded_tape` is true, the cassette is animated lifting out into the switcher!
        let bay_rect = to_rect(34.0, 278.0, 490.0, 776.0);
        if !hide_loaded_tape {
            self.render_sony_cassette(painter, ctx, bay_rect, skin, true, false, a);
        }

        // 5. Hinged Navy Aluminum Front Door — physically swings outward on its left hinge when opening!
        let door_tex = self.icon_tex(ctx, "tps_l2_door");
        let hinge = door_hinge.clamp(0.0, 1.0);
        if hinge < 0.005 {
            paint_textured_rect(painter, &door_tex, tps_rect, tint);
        } else if hinge < 0.995 {
            // Left-hinged perspective swing: horizontal foreshortening around left edge x=16 + dark bay shadow!
            let cos_swing = (1.0 - hinge * 0.92).max(0.06);
            let pivot_x = tps_rect.left() + 16.0 * s;
            let door_rect = Rect::from_min_max(
                pos2(pivot_x - 16.0 * s * cos_swing, tps_rect.top() - 8.0 * hinge * s),
                pos2(
                    pivot_x + (TPS_W - 16.0) * s * cos_swing,
                    tps_rect.bottom() + 8.0 * hinge * s,
                ),
            );
            let door_a = (a * (1.0 - hinge * 0.65)).clamp(0.0, 1.0);
            paint_textured_rect(
                painter,
                &door_tex,
                door_rect,
                Color32::from_rgba_unmultiplied(255, 255, 255, (door_a * 255.0) as u8),
            );
        }

        // 6. Subtle interactive hover feedback & 1:1 hardware hitboxes
        if !allow_input {
            return;
        }
        let vol_track_hit = to_rect(592.0, 686.0, 100.0, 274.0);
        let ff_hit = to_rect(608.0, 166.0, 148.0, 92.0);
        let rew_hit = to_rect(608.0, 260.0, 148.0, 92.0);
        let play_hit = to_rect(608.0, 360.0, 150.0, 144.0);
        let stop_hit = to_rect(584.0, 508.0, 148.0, 132.0);
        let hotline_hit = to_rect(152.0, 4.0, 128.0, 68.0);
        let window_hit = to_rect(134.0, 376.0, 256.0, 580.0);

        // Interactive Volume Slider drag
        if p_pressed {
            if let Some(pos) = p_pos {
                if vol_track_hit.contains(pos) {
                    self.shell.tape_vol_dragging = true;
                }
            }
        }
        if !p_down {
            if self.shell.tape_vol_dragging {
                self.shell.tape_vol_dragging = false;
                self.save();
            }
        }
        if self.shell.tape_vol_dragging {
            if let Some(pos) = p_pos {
                let top_px = tps_rect.top() + (knob_y_top + 36.0) * s;
                let bot_px = tps_rect.top() + (knob_y_bot + 36.0) * s;
                let f = ((bot_px - pos.y) / (bot_px - top_px).max(1.0)).clamp(0.0, 1.0);
                let target_v = (f * ceil).round() as u8;
                if target_v != self.volume() {
                    self.set_volume(target_v);
                }
            }
        }

        // FF / REW tap-skip vs press-and-hold real-world Cue/Review whirl scrub!
        if p_pressed {
            if let Some(pos) = p_pos {
                if ff_hit.contains(pos) {
                    self.shell.tape_ff_held_since = Some(self.time);
                } else if rew_hit.contains(pos) {
                    self.shell.tape_rew_held_since = Some(self.time);
                }
            }
        }
        if p_down {
            if let Some(t0) = self.shell.tape_ff_held_since {
                if self.time - t0 >= 0.22 {
                    self.tape_begin_scrub(1, false);
                }
            } else if let Some(t0) = self.shell.tape_rew_held_since {
                if self.time - t0 >= 0.22 {
                    self.tape_begin_scrub(-1, false);
                }
            }
        }
        if p_released || !p_down {
            if let Some(t0) = self.shell.tape_ff_held_since.take() {
                if self.time - t0 < 0.22 && self.shell.tape_scrub_dir == 0 {
                    #[cfg(target_os = "android")]
                    crate::android_bt::tape_haptic_click();
                    self.tape_skip(true);
                } else {
                    self.tape_end_scrub();
                }
            }
            if let Some(t0) = self.shell.tape_rew_held_since.take() {
                if self.time - t0 < 0.22 && self.shell.tape_scrub_dir == 0 {
                    #[cfg(target_os = "android")]
                    crate::android_bt::tape_haptic_click();
                    self.tape_skip(false);
                } else {
                    self.tape_end_scrub();
                }
            }
        }

        if p_clicked && !self.shell.tape_vol_dragging && !self.shell.dragged {
            if let Some(pos) = p_pos {
                if play_hit.contains(pos) {
                    self.tape_press_play();
                } else if stop_hit.contains(pos) {
                    self.tape_press_stop_eject();
                } else if hotline_hit.contains(pos) {
                    self.tape_toggle_hotline(ctx);
                } else if window_hit.contains(pos) {
                    self.tape_set_door(true);
                }
            }
        }
    }

    /// Pure Immersive Phone TPS-L2 Cassette Player — ONLY the 1:1 hardware player & its controls!
    /// Zero top headers, zero bottom scrub bars, zero chrome or clutter.
    /// Tap the smoked window or press STOP/EJECT (when stopped) to swipe & swap all 9 Sony cassettes.
    pub(super) fn tape_portrait(&mut self, c: &Canvas) {
        let ctx = c.p.ctx().clone();
        self.tape_step_physics(&ctx);

        let skin = self.resolved_tape_skin();

        // Full-viewport stage — strictly aspect-locked, zero stretching on any phone screen ratio!
        let stage_rect = Rect::from_min_max(c.at(6.0, 12.0), c.at(354.0, c.h - 14.0));
        let _ = skin.accent();

        // Two-stage choreographed 60-120 FPS mechanical animation:
        //   Stage 1 (0.00 -> 0.45): TPS-L2 hinged navy door swings smoothly open!
        //   Stage 2 (0.30 -> 1.00): Active Sony cassette lifts smoothly out of the bay into center-stage carousel!
        let door_hinge = ease((self.shell.tape_door_t / 0.48).clamp(0.0, 1.0));
        let lift_u = ease(((self.shell.tape_door_t - 0.24) / 0.76).clamp(0.0, 1.0));

        let tps_base = tape_fit_aspect(stage_rect, TPS_W, TPS_H);
        let tps_s = tps_base.width() / TPS_W;
        let bay_in_tps = Rect::from_min_size(
            tps_base.min + vec2(34.0 * tps_s, 278.0 * tps_s),
            vec2(490.0 * tps_s, 776.0 * tps_s),
        );

        // 1. Pure 1:1 Sony TPS-L2 Hardware Unit (door swings open first, then chassis gently recedes)
        let chassis_a = 1.0 - lift_u;
        if chassis_a > 0.005 {
            let recede = 1.0 - 0.09 * lift_u;
            let tps_rect = Rect::from_center_size(
                tps_base.center() + vec2(0.0, 18.0 * lift_u * c.s),
                tps_base.size() * recede,
            );
            self.render_tps_l2_hardware(
                &c.p,
                &ctx,
                tps_rect,
                skin,
                door_hinge,
                lift_u > 0.02,
                self.shell.tape_door_t < 0.08,
                chassis_a,
            );
        }

        // 2. Ejected Swipeable 9-Cassette Sony Switcher (lifts smoothly from the exact TPS-L2 bay!)
        if lift_u > 0.005 {
            let car_avail = Rect::from_min_max(
                pos2(stage_rect.left() + 4.0 * c.s, stage_rect.top() + 8.0 * c.s),
                pos2(stage_rect.right() - 4.0 * c.s, stage_rect.bottom() - 26.0 * c.s),
            );
            let card_base = tape_fit_aspect(car_avail, TAPE_W, TAPE_H);
            let step_x = card_base.width() * 1.10;

            let (p_pos, p_pressed, p_down, p_delta, p_clicked) = ctx.input(|i| {
                (
                    i.pointer.interact_pos(),
                    i.pointer.primary_pressed(),
                    i.pointer.primary_down(),
                    i.pointer.delta(),
                    i.pointer.primary_clicked(),
                )
            });
            if lift_u > 0.6 {
                if p_pressed {
                    if let Some(pos) = p_pos {
                        if car_avail.contains(pos) {
                            self.shell.tape_carousel_dragging = true;
                            self.shell.tape_carousel_vel = 0.0;
                        }
                    }
                }
                if self.shell.tape_carousel_dragging && p_down {
                    if p_delta.x.abs() > 0.1 {
                        let d_idx = -p_delta.x / step_x.max(40.0);
                        let max_i = (TapeSkin::MODELS.len() - 1) as f32;
                        // Elastic rubber-band resistance past first/last Sony cassette
                        let over = self.shell.tape_carousel_x < 0.0 || self.shell.tape_carousel_x > max_i;
                        let mult = if over { 0.35 } else { 1.0 };
                        self.shell.tape_carousel_x =
                            (self.shell.tape_carousel_x + d_idx * mult).clamp(-0.32, max_i + 0.32);
                        let dt = ctx.input(|i| i.stable_dt.max(0.004));
                        self.shell.tape_carousel_vel = d_idx / dt;
                    }
                } else if self.shell.tape_carousel_dragging && !p_down {
                    self.shell.tape_carousel_dragging = false;
                    // A click commits on the hit card below. Only a drag
                    // selects by projected position, never both in one frame.
                    if !p_clicked || self.shell.dragged {
                        let max_i = (TapeSkin::MODELS.len() - 1) as f32;
                        let projected = (self.shell.tape_carousel_x + self.shell.tape_carousel_vel * 0.15)
                            .round()
                            .clamp(0.0, max_i) as usize;
                        self.tape_select_skin(TapeSkin::from_model_index(projected));
                    }
                    self.shell.tape_carousel_vel = 0.0;
                }
            }

            let clip_p = c.p.with_clip_rect(Rect::from_min_max(
                pos2(c.pane.left(), car_avail.top() - 12.0 * c.s),
                pos2(c.pane.right(), car_avail.bottom() + 12.0 * c.s),
            ));
            let center_f = self.shell.tape_carousel_x;
            let mut order: Vec<usize> = (0..TapeSkin::MODELS.len()).collect();
            order.sort_by(|&a, &b| {
                let da = (a as f32 - center_f).abs();
                let db = (b as f32 - center_f).abs();
                db.total_cmp(&da)
            });
            for idx in order {
                let dist = idx as f32 - center_f;
                if dist.abs() > 1.7 {
                    continue;
                }
                let model = TapeSkin::MODELS[idx];
                let is_active_center = dist.abs() < 0.45;
                // Active cassette morphs smoothly from the EXACT TPS-L2 bay rect -> full-size center card!
                let (rect, item_a) = if is_active_center && lift_u < 0.995 {
                    let c_pos = bay_in_tps.center().lerp(
                        pos2(car_avail.center().x + dist * step_x, car_avail.center().y),
                        lift_u,
                    );
                    let c_sz = bay_in_tps.size() * (1.0 - lift_u) + card_base.size() * lift_u;
                    (Rect::from_center_size(c_pos, c_sz), 1.0)
                } else {
                    let scale_k = (1.0 - 0.13 * dist.abs().min(1.2)) * (0.92 + 0.08 * lift_u);
                    let side_fade = ease(((lift_u - 0.35) / 0.65).clamp(0.0, 1.0));
                    let a_val = if is_active_center {
                        1.0
                    } else {
                        side_fade * (1.0 - 0.48 * dist.abs().min(1.0))
                    };
                    let cx = car_avail.center().x + dist * step_x;
                    let cy = car_avail.center().y + dist.abs() * 8.0 * c.s;
                    (Rect::from_center_size(pos2(cx, cy), card_base.size() * scale_k), a_val)
                };
                if item_a <= 0.01 {
                    continue;
                }
                clip_p.rect_filled(
                    rect.expand(5.0 * c.s * lift_u)
                        .translate(vec2(0.0, 7.0 * c.s * lift_u)),
                    14.0 * c.s,
                    Color32::from_black_alpha((item_a * lift_u * 92.0) as u8),
                );
                self.render_sony_cassette(
                    &clip_p,
                    &ctx,
                    rect,
                    model,
                    lift_u < 0.35,
                    lift_u > 0.35,
                    item_a,
                );

                if lift_u > 0.75 && p_clicked && !self.shell.dragged {
                    if let Some(pos) = p_pos {
                        if rect.contains(pos) {
                            if dist.abs() < 0.35 {
                                self.tape_select_skin(model);
                                self.tape_set_door(false);
                            } else {
                                self.tape_select_skin(model);
                            }
                        }
                    }
                }
            }

            // Minimal color dots along very bottom edge only while door is open
            let dots_a = ease(((lift_u - 0.4) / 0.6).clamp(0.0, 1.0));
            if dots_a > 0.02 {
                let cur_idx = self
                    .shell
                    .tape_carousel_x
                    .round()
                    .clamp(0.0, (TapeSkin::MODELS.len() - 1) as f32) as usize;
                let dots_w = (TapeSkin::MODELS.len() as f32 - 1.0) * 16.0;
                let x0 = 180.0 - dots_w * 0.5;
                let dot_y = c.h - 14.0;
                for (i, m) in TapeSkin::MODELS.iter().enumerate() {
                    let dx = x0 + i as f32 * 16.0;
                    let active = i == cur_idx;
                    c.circle(
                        dx,
                        dot_y,
                        if active { 4.2 } else { 2.6 },
                        if active {
                            m.accent()
                        } else {
                            m.accent().gamma_multiply(0.38)
                        }
                        .gamma_multiply(dots_a),
                    );
                    if lift_u > 0.75 && c.hit(dx - 7., dot_y - 10., 14., 20.) {
                        self.tape_select_skin(*m);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tape_tests {
    use super::*;

    #[test]
    fn auto_format_matches_sony_cassette_hierarchy() {
        assert_eq!(
            TapeSkin::Auto.resolve_for_format(1, 2_822_400, "DSD64 2.8 MHz / 1 bit"),
            TapeSkin::MetalMaster
        );
        assert_eq!(
            TapeSkin::Auto.resolve_for_format(24, 96_000, "FLAC 96 kHz / 24 bit"),
            TapeSkin::Metal
        );
        assert_eq!(
            TapeSkin::Auto.resolve_for_format(16, 44_100, "FLAC 44.1 kHz / 16 bit"),
            TapeSkin::UcxS
        );
        assert_eq!(
            TapeSkin::Auto.resolve_for_format(16, 44_100, "AAC 256 kbps"),
            TapeSkin::Bhf
        );
        assert_eq!(
            TapeSkin::Auto.resolve_for_format(16, 44_100, "MP3 320 kbps"),
            TapeSkin::Chf
        );
        // Manual choice overrides Auto
        assert_eq!(
            TapeSkin::Duad.resolve_for_format(1, 2_822_400, "DSD64"),
            TapeSkin::Duad
        );
    }

    #[test]
    fn tps_l2_and_cassettes_never_stretch_on_any_screen_aspect_ratio() {
        let target_tps = TPS_W / TPS_H;
        let target_tape = TAPE_W / TAPE_H;
        let viewports = [
            Rect::from_min_size(pos2(0., 0.), vec2(336., 580.)),   // compact phone portrait
            Rect::from_min_size(pos2(0., 0.), vec2(336., 780.)),   // tall 20:9 phone portrait
            Rect::from_min_size(pos2(0., 0.), vec2(850., 682.)),   // tablet
            Rect::from_min_size(pos2(0., 0.), vec2(1100., 780.)),  // laptop
            Rect::from_min_size(pos2(0., 0.), vec2(1920., 1080.)), // 16:9 fullscreen
            Rect::from_min_size(pos2(0., 0.), vec2(3440., 1440.)), // ultrawide 21:9
        ];
        for vp in viewports {
            let r_tps = tape_fit_aspect(vp, TPS_W, TPS_H);
            let r_tape = tape_fit_aspect(vp, TAPE_W, TAPE_H);
            assert!(
                ((r_tps.width() / r_tps.height()) - target_tps).abs() < 0.001,
                "TPS-L2 stretched on {vp:?}: got {r_tps:?}"
            );
            assert!(
                ((r_tape.width() / r_tape.height()) - target_tape).abs() < 0.001,
                "Cassette stretched on {vp:?}: got {r_tape:?}"
            );
            assert!(r_tps.width() <= vp.width() + 0.01 && r_tps.height() <= vp.height() + 0.01);
            assert!(r_tape.width() <= vp.width() + 0.01 && r_tape.height() <= vp.height() + 0.01);
        }
    }

    #[test]
    fn volume_key_capture_is_strictly_gated_to_tape_page() {
        assert!(tape_volume_capture_gate(Tape, false, true));
        assert!(!tape_volume_capture_gate(Tape, true, true));
        assert!(!tape_volume_capture_gate(Tape, false, false));
        for p in [Now, Home, Library, Sound, Settings, Queue, Lyrics, Volume] {
            assert!(!tape_volume_capture_gate(p, false, true));
        }
    }

    #[test]
    fn rocker_single_double_triple_tap_patterns() {
        let mut r = TapeRocker::default();
        // Single Vol+ -> Play
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Up), 1.00), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Up), 1.08), None);
        assert_eq!(r.tick(1.25), None);
        assert_eq!(r.tick(1.36), Some(TapeRockerAction::Play));

        // Single Vol- -> StopOrEject
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Down), 2.00), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Down), 2.07), None);
        assert_eq!(r.tick(2.35), Some(TapeRockerAction::StopOrEject));

        // Double Vol+ -> Next
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Up), 3.00), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Up), 3.06), None);
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Up), 3.16), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Up), 3.22), None);
        assert_eq!(r.tick(3.50), Some(TapeRockerAction::Next));

        // Double Vol- -> Prev
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Down), 4.00), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Down), 4.05), None);
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Down), 4.14), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Down), 4.20), None);
        assert_eq!(r.tick(4.48), Some(TapeRockerAction::Prev));

        // Triple Vol+ -> instant HotLine on 3rd release!
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Up), 5.00), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Up), 5.05), None);
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Up), 5.14), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Up), 5.19), None);
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Up), 5.28), None);
        assert_eq!(
            r.on_input(RockerInput::Release(RockerBtn::Up), 5.33),
            Some(TapeRockerAction::HotLine)
        );

        // Triple Vol- -> instant ToggleEject on 3rd release!
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Down), 6.00), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Down), 6.05), None);
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Down), 6.14), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Down), 6.19), None);
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Down), 6.28), None);
        assert_eq!(
            r.on_input(RockerInput::Release(RockerBtn::Down), 6.33),
            Some(TapeRockerAction::ToggleEject)
        );
    }

    #[test]
    fn rocker_hold_scrub_and_release() {
        let mut r = TapeRocker::default();
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Up), 1.00), None);
        assert_eq!(r.tick(1.30), None);
        assert_eq!(r.tick(1.40), Some(TapeRockerAction::ScrubStart(1)));
        assert_eq!(r.tick(1.80), None);
        assert_eq!(
            r.on_input(RockerInput::Release(RockerBtn::Up), 2.10),
            Some(TapeRockerAction::ScrubEnd)
        );
        // No stray Play tap after releasing a hold!
        assert_eq!(r.tick(2.50), None);

        // Hold Vol- -> REW scrub (-1)
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Down), 3.00), None);
        assert_eq!(r.tick(3.40), Some(TapeRockerAction::ScrubStart(-1)));
        assert_eq!(
            r.on_input(RockerInput::Release(RockerBtn::Down), 3.90),
            Some(TapeRockerAction::ScrubEnd)
        );
        assert_eq!(r.tick(4.40), None);
    }

    #[test]
    fn rocker_chord_toggles_hotline_without_spurious_taps() {
        let mut r = TapeRocker::default();
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Up), 1.00), None);
        assert_eq!(r.on_input(RockerInput::Press(RockerBtn::Down), 1.06), None);
        assert_eq!(r.on_input(RockerInput::Release(RockerBtn::Up), 1.18), None);
        assert_eq!(
            r.on_input(RockerInput::Release(RockerBtn::Down), 1.22),
            Some(TapeRockerAction::HotLine)
        );
        // Zero leaked Play/Stop actions afterwards
        assert_eq!(r.tick(2.00), None);
    }

    #[test]
    fn rocker_reset_on_pause_resume_prevents_stuck_hold() {
        let mut r = TapeRocker::default();
        r.on_input(RockerInput::Press(RockerBtn::Up), 1.00);
        assert_eq!(r.tick(1.40), Some(TapeRockerAction::ScrubStart(1)));
        assert_eq!(r.reset(), Some(TapeRockerAction::ScrubEnd));
        assert!(!r.is_pending());
        assert_eq!(r.tick(2.00), None);
    }

    #[cfg(any(windows, target_os = "android"))]
    #[test]
    fn hotline_sony_peripheral_restores_exact_prior_nc_or_off_mode() {
        use crate::xm::Noise;
        // Starting from Noise Canceling -> Ambient Sound -> restores Noise Canceling
        let (t1, saved1, l1) = resolve_hotline_sony_transition(true, Noise::Cancel, None);
        assert_eq!(t1, Noise::Ambient);
        assert_eq!(saved1, Some(Noise::Cancel));
        assert_eq!(l1, "HOT LINE · Ambient Sound");
        let (t2, saved2, l2) = resolve_hotline_sony_transition(false, Noise::Ambient, saved1);
        assert_eq!(t2, Noise::Cancel);
        assert_eq!(saved2, None);
        assert_eq!(l2, "HOT LINE · Noise Canceling");

        // Starting from Ambient Off -> Ambient Sound -> restores exact Off
        let (t3, saved3, _) = resolve_hotline_sony_transition(true, Noise::Off, None);
        assert_eq!(t3, Noise::Ambient);
        assert_eq!(saved3, Some(Noise::Off));
        let (t4, saved4, l4) = resolve_hotline_sony_transition(false, Noise::Ambient, saved3);
        assert_eq!(t4, Noise::Off);
        assert_eq!(saved4, None);
        assert_eq!(l4, "HOT LINE · Ambient Off");
    }

    #[test]
    fn tape_scrub_speed_ramps_progressively_and_caps_cleanly() {
        let s0 = tape_scrub_speed(0.0);
        let s1 = tape_scrub_speed(0.55);
        let s2 = tape_scrub_speed(1.50);
        let s3 = tape_scrub_speed(3.50);
        assert!((s0 - 3.5).abs() < 0.05);
        assert!((s1 - 6.0).abs() < 0.05);
        assert!((s2 - 11.5).abs() < 0.05);
        assert!((s3 - 18.0).abs() < 0.05);
        let mut prev = s0;
        for i in 1..=60 {
            let cur = tape_scrub_speed(i as f32 * 0.06);
            assert!(cur >= prev - 1e-5 && cur <= 18.01);
            prev = cur;
        }
    }
}
