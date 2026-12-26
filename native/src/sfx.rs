//! Short UI sounds, shared by the ambience callback and the on-demand output.
//! Only compact events cross the thread boundary. Samples live for the app's lifetime.
use crate::tape_sfx::{DeckSfx, TapeTransportDsp};
use std::f32::consts::{PI, TAU};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    OnceLock,
};

const RATE: usize = 48_000;
const TAP_COUNT: usize = 5;
const PENDING: usize = 16;

static PULSE_ON: AtomicBool = AtomicBool::new(true);
static DECK_ON: AtomicBool = AtomicBool::new(true);
static FOREGROUND: AtomicBool = AtomicBool::new(true);
static PROTECTED: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Settings {
    pub pulse: bool,
    pub deck: bool,
}

impl Settings {
    pub fn load(saved: &serde_json::Value) -> Self {
        Self {
            pulse: saved["pulse_sfx"].as_bool().unwrap_or(true),
            deck: saved["tape_sfx"].as_bool().unwrap_or(true),
        }
    }

    pub fn apply(self) {
        // Prime every one-shot at startup, including when ambience is off.
        // The first key press then has the same DSP cost as subsequent ones.
        let _ = bank();
        PULSE_ON.store(self.pulse, Ordering::Release);
        DECK_ON.store(self.deck, Ordering::Release);
    }

    pub fn save(self, saved: &mut serde_json::Value) {
        saved["pulse_sfx"] = self.pulse.into();
        saved["tape_sfx"] = self.deck.into();
    }
}

pub fn foreground(active: bool) {
    FOREGROUND.store(active, Ordering::Release);
}

pub fn protected() -> bool {
    PROTECTED.load(Ordering::Acquire) != 0
}

pub fn allowed() -> bool {
    FOREGROUND.load(Ordering::Acquire) && !protected()
}

pub fn deck_enabled() -> bool {
    allowed() && DECK_ON.load(Ordering::Acquire)
}

// Nested decoder lifetimes (including crossfade tails) must not unmute one another.
pub struct ProtectedRoute;

impl ProtectedRoute {
    pub fn enter() -> Self {
        PROTECTED.fetch_add(1, Ordering::AcqRel);
        crate::ambience::silence_for_protected_output();
        Self
    }
}
impl Drop for ProtectedRoute {
    fn drop(&mut self) {
        PROTECTED.fetch_sub(1, Ordering::AcqRel);
    }
}

// The existing pulse and idle cues share a D/A resonance (73.4, 147 and 440 Hz).
// A short, lossy strike carries that body. The upper modes keep it audible
// on small speakers even when the 75 Hz tail is inaudible.
fn pulse_pcm() -> Vec<f32> {
    const FRAMES: usize = RATE * 220 / 1000;
    let mut pcm = vec![0.; FRAMES * 2];
    for i in 0..672 {
        let t = i as f32 / RATE as f32;
        let u = t / 0.014;
        let env = (t * 4100.).min(1.) * (1. - u).powi(2);
        let body = (TAU * t * (140. - 32.5 * u)).sin();
        let glass = (TAU * 587.33 * t).sin() + 0.42 * (TAU * 1479.98 * t).sin();
        let hit = env * (body + 0.48 * (-t * 350.).exp() * glass);
        pcm[2 * i..2 * i + 2].fill(hit);
    }
    // Dots arrive farther apart and with increasing interaural spread as the
    // visual wave slows down. Each is a damped pair of modes, not a sustained note.
    let dots = [
        (10., 880., 0.49),
        (15.5, 1174.66, 0.34),
        (23., 739.99, 0.32),
        (32., 1760., 0.23),
        (44., 1108.73, 0.24),
        (58., 587.33, 0.22),
        (74., 1318.51, 0.16),
        (93., 880., 0.135),
        (114., 1174.66, 0.09),
    ];
    for (j, (onset, hz, gain)) in dots.into_iter().enumerate() {
        for ch in 0..2 {
            let far = (j + ch) % 2 == 1;
            let shift = if far { 1 + j * 2 } else { 0 };
            let first = (onset * 48.) as usize + shift;
            for n in 0..1680 {
                let t = n as f32 / RATE as f32;
                let a = TAU * hz * t;
                let env =
                    (t * 1350.).min(1.) * (-t * 147.).exp() * ((1679 - n) as f32 / 260.).min(1.);
                let grain = a.sin() + 0.26 * (a * 2.012).sin() * (-t * 260.).exp();
                pcm[(first + n) * 2 + ch] += gain * env * grain * if far { 0.84 } else { 1. };
            }
        }
    }
    // Reflect only the droplet train, 45 ms later (-14 dB), with a soft
    // low-pass and short diffuse tail. Work from a dry copy, never feedback.
    let dry = pcm.clone();
    let mut low = [0.; 2];
    for i in 2640..FRAMES {
        let fade = ((FRAMES - 1 - i) as f32 / 1440.).min(1.);
        for ch in 0..2 {
            let delayed = |lag: usize| dry[(i - lag) * 2 + 1 - ch];
            let mut sample = delayed(2160);
            if i >= 3672 {
                sample += 0.28 * delayed(3192);
            }
            low[ch] += 0.175 * (sample - low[ch]);
            pcm[2 * i + ch] += 0.1995 * low[ch] * fade;
        }
    }
    // Reserve headroom for the loud side of the equal-power pan.
    let peak = pcm.iter().copied().map(f32::abs).fold(0.001, f32::max);
    for s in &mut pcm {
        *s *= 0.161 / peak;
    }
    pcm
}

struct Bank {
    pulse: Vec<f32>,
    deck: [Vec<f32>; DeckSfx::ALL.len()],
}

fn bank() -> &'static Bank {
    static CACHE: OnceLock<Bank> = OnceLock::new();
    CACHE.get_or_init(|| Bank {
        pulse: pulse_pcm(),
        deck: DeckSfx::ALL.map(DeckSfx::render),
    })
}

// The low byte identifies a cached sound (0 = pulse). The rest stores the
// variation, gain selection and exact horizontal position. No pointers cross
// this queue. The UI is the sole producer, each stream has one consumer.
#[derive(Clone, Copy)]
pub struct Event(u64);
impl Event {
    pub fn pulse(x: f32, serial: u8, playing: bool) -> Self {
        let x = if x.is_finite() { x.clamp(-1., 1.) } else { 0. };
        Self((u64::from(x.to_bits()) << 32) | (u64::from(serial) << 8) | ((playing as u64) << 16))
    }
    pub fn deck(kind: DeckSfx) -> Self {
        Self(1 + kind as u64)
    }
    pub fn enabled(self) -> bool {
        if self.0 as u8 == 0 {
            PULSE_ON.load(Ordering::Acquire)
        } else {
            DECK_ON.load(Ordering::Acquire)
        }
    }
}

#[derive(Default)]
pub struct Bus {
    slots: [AtomicU64; PENDING],
    write: AtomicUsize,
    read: AtomicUsize,
    motor: AtomicU32,
    playing: AtomicBool,
}

impl Bus {
    pub fn push(&self, event: Event) -> bool {
        let w = self.write.load(Ordering::Relaxed);
        if w.wrapping_sub(self.read.load(Ordering::Acquire)) >= PENDING {
            return false;
        }
        self.slots[w % PENDING].store(event.0, Ordering::Relaxed);
        self.write.store(w.wrapping_add(1), Ordering::Release);
        true
    }

    pub fn set_motor(&self, speed: f32) {
        self.motor.store(speed.to_bits(), Ordering::Release);
    }

    pub fn pending(&self) -> bool {
        self.write.load(Ordering::Acquire) != self.read.load(Ordering::Acquire)
    }

    pub fn busy(&self) -> bool {
        self.pending()
            || self.playing.load(Ordering::Acquire)
            || self.motor.load(Ordering::Acquire) != 0
    }
}

#[derive(Clone, Copy)]
struct Voice {
    pcm: &'static [f32],
    pos: f64,
    rate: f64,
    delay: [f64; 2],
    gain: [f32; 2],
    mirror: usize,
}

impl Voice {
    fn new(bank: &'static Bank, event: Event) -> Self {
        let id = event.0 as u8;
        if id != 0 {
            return Self {
                pcm: &bank.deck[id as usize - 1],
                pos: 0.,
                rate: 1.,
                delay: [0.; 2],
                gain: [1.; 2],
                mirror: 0,
            };
        }
        let x = f32::from_bits((event.0 >> 32) as u32);
        let playing = event.0 & (1 << 16) != 0;
        let level = if playing { 0.50 } else { 1. };
        let angle = (1. + x * 0.32) * PI * 0.25;
        let scale = level * std::f32::consts::SQRT_2;
        let rates = [1., 1.013, 0.984, 1.006, 0.991, 1.018, 0.996];
        let rate = rates[(event.0 >> 8) as u8 as usize % rates.len()];
        let lag = f64::from(x) * 0.00016 * RATE as f64 * rate;
        Self {
            pcm: &bank.pulse,
            pos: 0.,
            rate,
            delay: [lag.max(0.), (-lag).max(0.)],
            gain: [angle.cos() * scale, angle.sin() * scale],
            mirror: usize::from(x < 0.),
        }
    }

    fn sample(&mut self, step: f64, mix: &mut [f32; 2]) -> bool {
        let len = self.pcm.len() / 2;
        for (ch, dst) in mix.iter_mut().enumerate() {
            let at = self.pos - self.delay[ch];
            if at < 0. || at >= len as f64 {
                continue;
            }
            let j = at as usize;
            let src = ch ^ self.mirror;
            let a = self.pcm[2 * j + src];
            let b = self.pcm[2 * (j + 1).min(len - 1) + src];
            *dst += (a + (b - a) * (at - j as f64) as f32) * self.gain[ch];
        }
        self.pos += step * self.rate;
        self.pos < len as f64 + self.delay[0].max(self.delay[1])
    }
}

pub struct Mixer {
    bank: &'static Bank,
    taps: [Option<Voice>; TAP_COUNT],
    deck: [Option<Voice>; 4],
    motor: TapeTransportDsp,
    speed: f32,
    motor_gain: f32,
    running: bool,
    rate: u32,
}

impl Mixer {
    // Construct before opening CPAL. Neither cache initialization nor any
    // reference-counted sample destruction can occur on the render thread.
    pub fn new() -> Self {
        Self {
            bank: bank(),
            taps: [None; TAP_COUNT],
            deck: [None; 4],
            motor: TapeTransportDsp::default(),
            speed: 0.,
            motor_gain: 0.,
            running: false,
            rate: RATE as u32,
        }
    }

    pub fn sync(&mut self, bus: &Bus, rate: u32, muted: bool) {
        let pulse = !muted && PULSE_ON.load(Ordering::Acquire);
        let deck = !muted && DECK_ON.load(Ordering::Acquire);
        if !pulse {
            self.taps.fill(None);
        }
        if !deck {
            self.deck.fill(None);
            self.motor_gain = 0.;
        }
        self.rate = rate;
        let speed = f32::from_bits(bus.motor.load(Ordering::Acquire));
        self.running = deck && speed > 0.;
        if self.running {
            self.speed = speed;
        }
        let mut r = bus.read.load(Ordering::Relaxed);
        let w = bus.write.load(Ordering::Acquire);
        while r != w {
            let event = Event(bus.slots[r % PENDING].load(Ordering::Relaxed));
            r = r.wrapping_add(1);
            let voices: &mut [_] = if event.0 as u8 == 0 {
                if !pulse {
                    continue;
                }
                &mut self.taps
            } else {
                if !deck {
                    continue;
                }
                &mut self.deck
            };
            // Preserve age order even when a short key sound finishes before
            // a longer door sound. Only steal a voice from the same group.
            let mut live = 0;
            for i in 0..voices.len() {
                if voices[i].is_some() {
                    voices.swap(i, live);
                    live += 1;
                }
            }
            if live == voices.len() {
                voices.rotate_left(1);
                live -= 1;
            }
            voices[live] = Some(Voice::new(self.bank, event));
        }
        bus.playing.store(self.active(), Ordering::Release);
        bus.read.store(w, Ordering::Release);
    }

    pub fn active(&self) -> bool {
        self.running
            || self.motor_gain > 0.
            || self.taps.iter().chain(&self.deck).any(Option::is_some)
    }

    pub fn next(&mut self, step: f64) -> [f32; 2] {
        let mut pair = [0.; 2];
        for slot in self.taps.iter_mut().chain(&mut self.deck) {
            if let Some(voice) = slot {
                if !voice.sample(step, &mut pair) {
                    *slot = None;
                }
            }
        }
        if self.running || self.motor_gain > 0. {
            // A four millisecond coast avoids cutting the motor mid-cycle.
            let delta = 1. / (self.rate as f32 * 0.004);
            self.motor_gain = if self.running {
                (self.motor_gain + delta).min(1.)
            } else {
                (self.motor_gain - delta).max(0.)
            };
            let mut wind = [0.; 2];
            self.motor
                .mix_motor_whirr(self.rate, self.speed, false, &mut wind);
            pair[0] += self.motor_gain * wind[0];
            pair[1] += self.motor_gain * wind[1];
        }
        // A linked soft knee retains stereo balance and leaves room for ambience.
        let peak = pair[0].abs().max(pair[1].abs());
        if peak > 0.42 {
            let excess = peak - 0.42;
            let gain = (0.42 + 0.3 * excess / (0.3 + excess)) / peak;
            pair = pair.map(|s| s * gain);
        }
        pair
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(event: Event) -> Vec<[f32; 2]> {
        let mut voice = Voice::new(bank(), event);
        let mut out = Vec::new();
        loop {
            let mut frame = [0.; 2];
            let active = voice.sample(1., &mut frame);
            out.push(frame);
            if !active {
                break;
            }
            assert!(out.len() < RATE);
        }
        out
    }

    #[test]
    fn pulse_is_finite_bounded_and_audible_through_the_reflection() {
        for serial in 0..7 {
            for x in [-1., -0.4, 0., 0.4, 1.] {
                let pcm = render(Event::pulse(x, serial, false));
                assert!(pcm
                    .iter()
                    .flatten()
                    .all(|v| v.is_finite() && v.abs() <= 10f32.powf(-14. / 20.)));
                for (from, to) in [(0, 14), (14, 55), (55, 145), (150, 185)] {
                    let peak = pcm[from * 48..to * 48]
                        .iter()
                        .flatten()
                        .copied()
                        .map(f32::abs)
                        .fold(0., f32::max);
                    assert!(peak > 0.0001, "silent pulse at {from} ms");
                }
                assert!(pcm.last().unwrap().iter().all(|v| v.abs() < 1e-5));
            }
        }
    }

    #[test]
    fn spatial_delay_and_gain_mirror_at_both_edges_and_duck_during_playback() {
        let left = render(Event::pulse(-1., 0, false));
        let right = render(Event::pulse(1., 0, false));
        let quiet = render(Event::pulse(-1., 0, true));
        let mut power = [0.; 2];
        for ((l, r), q) in left.iter().zip(&right).zip(&quiet) {
            for ch in 0..2 {
                assert!((l[ch] - r[1 - ch]).abs() < 1e-6);
                assert!((q[ch] - 0.5 * l[ch]).abs() < 1e-6);
                power[ch] += l[ch] * l[ch];
            }
        }
        assert!(power[0] > power[1] && power[0] < 4. * power[1]);
        let onset = |ch: usize| {
            left.iter()
                .position(|frame| frame[ch].abs() > 1e-6)
                .unwrap()
        };
        assert!((7..=9).contains(&(onset(1) - onset(0))));
        assert_ne!(left, render(Event::pulse(-1., 1, false)));
        assert_eq!(left, render(Event::pulse(-1., 0, false)));
    }

    #[test]
    fn five_pulses_and_a_latch_share_a_bounded_bus_at_device_rates() {
        for rate in [44_100, 48_000, 96_000] {
            let bus = Bus::default();
            let mut mix = Mixer::new();
            for _ in 0..5 {
                assert!(bus.push(Event::pulse(1., 0, false)));
            }
            assert!(bus.push(Event::deck(DeckSfx::PlayLatch)));
            mix.sync(&bus, rate, false);
            assert_eq!(mix.taps.iter().flatten().count(), 5);
            assert_eq!(mix.deck.iter().flatten().count(), 1);
            let mut peak = 0f32;
            for _ in 0..rate / 4 {
                for v in mix.next(RATE as f64 / rate as f64) {
                    assert!(v.is_finite() && v.abs() < 0.73);
                    peak = peak.max(v.abs());
                }
            }
            assert!(peak > 0.42);
            mix.sync(&bus, rate, false);
            assert!(!mix.active() && !bus.busy());
        }
    }

    #[test]
    fn cancel_drops_queued_and_playing_voices_without_a_replay() {
        let bus = Bus::default();
        let mut mix = Mixer::new();
        for _ in 0..PENDING {
            assert!(bus.push(Event::pulse(0., 0, false)));
        }
        assert!(!bus.push(Event::pulse(0., 0, false)));
        mix.sync(&bus, 48_000, false);
        assert_eq!(mix.taps.iter().flatten().count(), 5);
        assert!(bus.push(Event::deck(DeckSfx::DoorClose)));
        mix.sync(&bus, 48_000, true);
        mix.sync(&bus, 48_000, false);
        assert!(!mix.active() && !bus.busy());
    }

    #[test]
    fn deck_clips_are_finite_distinct_and_below_minus_ten_dbfs() {
        let mut prev = Vec::new();
        for (i, cue) in DeckSfx::ALL.into_iter().enumerate() {
            let pcm = render(Event::deck(cue));
            let ms = [92, 72, 110, 98, 36, 39, 25, 24, 24, 10, 16, 8][i];
            assert_eq!(pcm.len(), ms * 48, "{cue:?}");
            assert!(
                pcm.iter()
                    .flatten()
                    .all(|v| v.is_finite() && v.abs() <= 10f32.powf(-10. / 20.)),
                "{cue:?}"
            );
            assert!(pcm.iter().flatten().any(|v| v.abs() > 0.04), "{cue:?}");
            assert!(
                pcm[0]
                    .iter()
                    .chain(pcm.last().unwrap())
                    .all(|v| v.abs() < 1e-5),
                "{cue:?} must start and finish at zero"
            );
            assert!(!prev.contains(&pcm), "duplicate {cue:?}");
            prev.push(pcm);
        }
    }

    #[test]
    fn stopped_motor_tracks_speed_and_releases_without_a_stuck_voice() {
        let mut mix = Mixer::new();
        let bus = Bus::default();
        let mut crossings = vec![];
        for speed in [3.5, 18.] {
            bus.set_motor(speed);
            mix.sync(&bus, 48_000, false);
            let mut last = 0.;
            let mut n = 0;
            for _ in 0..4800 {
                let value = mix.next(1.)[0];
                assert!(value.is_finite() && value.abs() < 0.32);
                if last < 0. && value >= 0. {
                    n += 1;
                }
                last = value;
            }
            crossings.push(n);
        }
        assert!(crossings[1] > crossings[0]);
        bus.set_motor(0.);
        mix.sync(&bus, 48_000, false);
        for _ in 0..200 {
            mix.next(1.);
        }
        mix.sync(&bus, 48_000, false);
        assert_eq!(mix.next(1.), [0.; 2]);
        assert!(!bus.busy());
    }

    #[test]
    fn independent_preferences_survive_library_save_and_reload() {
        use crate::library::Library;
        let dir = std::env::temp_dir().join(format!(
            "wm-sfx-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let load = || Library::load(dir.clone(), dir.clone());
        let mut library = load();
        assert_eq!(
            Settings::load(&library.settings),
            Settings {
                pulse: true,
                deck: true
            }
        );
        for (pulse, deck) in [(false, true), (true, false), (false, false), (true, true)] {
            let prefs = Settings { pulse, deck };
            prefs.save(&mut library.settings);
            library.settings["ambience"] = false.into();
            library.save();
            library = load();
            assert_eq!(Settings::load(&library.settings), prefs);
            assert_eq!(library.settings["ambience"], false);
        }
        drop(library);
        std::fs::remove_file(dir.join("library.json")).unwrap();
        let _ = std::fs::remove_dir(dir);
    }
}
