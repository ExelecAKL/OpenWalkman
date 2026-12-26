//! Ambient UI & background music engine. The decoder, queue, DSP, media session and
//! exclusive playback outputs never see these samples. Decode on the stream owner thread.
use crate::{audio_ring::volume_level, playback::Options, sfx};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample, StreamConfig,
};
use std::{
    io::Cursor,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        Arc, Mutex, OnceLock, Weak,
    },
    thread,
    time::{Duration, Instant},
};

const RATE: usize = 48_000;
const PAUSE_RESUME_DELAY: f64 = 0.55;
const INTRO_FADE_IN_SECS: f64 = 3.0;
const LOOP_FADE_OUT_SECS: f64 = 2.8;
const LOOP_BREATH_SECS: f64 = 0.75;
const LOOP_FADE_IN_SECS: f64 = 2.6;
const RESUME_FADE_IN_SECS: f64 = 1.6;
const SHARED_STOP_FADE_SECS: f64 = 0.48;
const FAST_STOP_FADE_SECS: f64 = 0.045;
const GAIN_SLEW_SECS: f64 = 0.025;
const END_WRAP_MARGIN_SECS: f64 = 0.6;

const PULSE: u8 = 1;
const REVEAL: u8 = 2;
const IDLE: u8 = 4;
const SKIP: u8 = 8;
const STOP: u8 = 16;
const STOP_FAST: u8 = 32;

// A transport command can come from a phone headset or SMTC with no UI frame.
static ACTIVE: Mutex<Weak<Output>> = Mutex::new(Weak::new());
static PLAY_SERIAL: AtomicU64 = AtomicU64::new(0);
// Persisted fractional loop cursor (`f64::to_bits()`) for `idle.flac` across play/pause
// and mobile background/foreground transitions so it always resumes where it paused.
static IDLE_FRAME: AtomicU64 = AtomicU64::new(0);

#[inline]
fn smoothstep(t: f64) -> f32 {
    let x = t.clamp(0.0, 1.0) as f32;
    x * x * (3.0 - 2.0 * x)
}

fn saved_idle_frame(len: usize) -> f64 {
    let f = f64::from_bits(IDLE_FRAME.load(Ordering::Acquire));
    let limit = (len as f64 - END_WRAP_MARGIN_SECS * RATE as f64).max(0.0);
    if f.is_finite() && f > 0.0 && f < limit {
        f
    } else {
        0.0
    }
}

#[allow(dead_code)]
pub(crate) fn interrupt() -> Option<Arc<Output>> {
    interrupt_mode(false)
}

#[allow(dead_code)]
pub(crate) fn interrupt_fast() -> Option<Arc<Output>> {
    interrupt_mode(true)
}

fn interrupt_mode(fast: bool) -> Option<Arc<Output>> {
    let out = ACTIVE.lock().ok()?.upgrade()?;
    out.stop(fast);
    Some(out)
}

pub(crate) fn playback_starting(fast: bool) -> Option<Arc<Output>> {
    PLAY_SERIAL.fetch_add(1, Ordering::AcqRel);
    interrupt_mode(fast)
}

// The UI holds the only producer handle for an ambience output. Stream
// registration and teardown happen off the audio callback.
static BURST: Mutex<Weak<Output>> = Mutex::new(Weak::new());
#[cfg(target_os = "android")]
static LAST_BURST_CLOSE: Mutex<Option<Instant>> = Mutex::new(None);

pub(crate) fn stop_burst() -> Option<Arc<Output>> {
    let out = BURST.lock().ok()?.upgrade()?;
    out.stop(true);
    Some(out)
}

pub(crate) fn silence_for_protected_output() {
    let burst = stop_burst();
    let ambient = interrupt_fast();
    for out in [burst, ambient].into_iter().flatten() {
        out.wait_for_release();
    }
}

fn shared(opts: &Options) -> bool {
    !opts.exclusive && !opts.device.starts_with("ASIO · ") && sfx::allowed()
}

fn same_device(out: &Output, opts: &Options) -> bool {
    out.device == opts.device && !out.stopped() && !out.released.load(Ordering::Acquire)
}

/// An output that carries no background track. Reuse the same device
/// selection, channel conversion, callback and master volume as ambience.
fn burst(opts: &Options, event: Option<sfx::Event>, motor: Option<f32>) {
    let Some(volume) = opts.volume.clone() else {
        return;
    };
    let Ok(mut slot) = BURST.lock() else { return };
    if !shared(opts) {
        return;
    }
    let old = slot.upgrade();
    if let Some(out) = &old {
        if same_device(out, opts) {
            if let Some(ev) = event {
                out.sfx.push(ev);
            }
            if let Some(speed) = motor {
                out.sfx.set_motor(speed);
            }
            return;
        }
        out.stop(true);
    }
    if event.is_none() && motor.unwrap_or_default() <= 0. {
        return;
    }
    let out = Arc::new(Output {
        burst: true,
        device: opts.device.clone(),
        ..Output::default()
    });
    if let Some(ev) = event {
        out.sfx.push(ev);
    }
    if let Some(speed) = motor {
        out.sfx.set_motor(speed);
    }
    *slot = Arc::downgrade(&out);
    let worker = out.clone();
    if thread::Builder::new()
        .name("wm-sfx".into())
        .spawn(move || {
            let _ = worker.owner.set(thread::current());
            run(&worker, old, &worker.device, volume);
            #[cfg(target_os = "android")]
            if worker.ready.load(Ordering::Acquire) {
                if let Ok(mut last) = LAST_BURST_CLOSE.lock() {
                    *last = Some(Instant::now());
                }
            }
            worker.released.store(true, Ordering::Release);
        })
        .is_err()
    {
        out.released.store(true, Ordering::Release);
    }
}

pub fn wind(opts: &Options, speed: f32) {
    if speed > 0. && sfx::deck_enabled() {
        burst(opts, None, Some(speed));
    } else if let Some(out) = BURST.lock().ok().and_then(|slot| slot.upgrade()) {
        out.sfx.set_motor(0.);
    }
}

fn run_until_idle(out: &Output) {
    let linger = Duration::from_millis(if cfg!(target_os = "android") {
        180
    } else {
        1800
    });
    let mut last = Instant::now();
    while !out.stopped() {
        if !sfx::allowed() {
            break;
        }
        if out.sfx.busy() {
            last = Instant::now();
        } else if last.elapsed() >= linger || out.retire.load(Ordering::Acquire) {
            // Serialize the last idle check with UI submissions so a tap
            // arriving just as the timeout expires always has an owner.
            let Ok(_slot) = BURST.lock() else { break };
            if !out.sfx.busy() {
                out.stop(true);
                break;
            }
        }
        thread::park_timeout(Duration::from_millis(10));
    }
}

#[derive(Default)]
pub(crate) struct Output {
    flags: AtomicU8,
    ready: AtomicBool,
    silent: AtomicBool,
    released: AtomicBool,
    owner: OnceLock<thread::Thread>,
    sfx: sfx::Bus,
    device: String,
    burst: bool,
    retire: AtomicBool,
}

impl Output {
    fn stop(&self, fast: bool) {
        let bits = if fast { STOP | STOP_FAST } else { STOP };
        self.flags.fetch_or(bits, Ordering::Release);
        if let Some(owner) = self.owner.get() {
            owner.unpark();
        }
    }

    // Only worker threads wait, never the UI or audio device callback. Avoid
    // racing a new exclusive stream against the closing shared UI stream.
    pub(crate) fn wait_for_release(&self) {
        self.wait_for_release_timeout(Duration::from_millis(120));
    }

    fn wait_for_release_timeout(&self, timeout: Duration) {
        let start = Instant::now();
        while !self.released.load(Ordering::Acquire) && start.elapsed() < timeout {
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn stopped(&self) -> bool {
        self.flags.load(Ordering::Acquire) & STOP != 0
    }

    fn fast_stopped(&self) -> bool {
        self.flags.load(Ordering::Acquire) & STOP_FAST != 0
    }
}

pub(crate) struct Ambience {
    pub enabled: bool,
    asleep: bool,
    after: f64,
    serial: u64,
    device: String,
    output: Option<Arc<Output>>,
}

impl Ambience {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            asleep: false,
            after: 0.,
            serial: PLAY_SERIAL.load(Ordering::Acquire),
            device: String::new(),
            output: None,
        }
    }

    pub fn try_mix_sfx(&self, opts: &Options, event: sfx::Event, independent: bool) {
        if !event.enabled() || !shared(opts) {
            return;
        }
        if !independent {
            if let Some(out) = self
                .output
                .as_ref()
                .filter(|o| same_device(o, opts) && o.ready.load(Ordering::Acquire))
            {
                // A saturated input queue should never open a competing stream.
                out.sfx.push(event);
                return;
            }
        }
        burst(opts, Some(event), None);
    }

    fn close(&mut self) {
        if let Some(out) = self.output.take() {
            out.stop(false);
        }
    }

    fn close_fast(&mut self) {
        if let Some(out) = self.output.take() {
            out.stop(true);
        }
    }

    pub fn sleep(&mut self) {
        self.asleep = true;
        self.close();
    }

    pub fn toggle(&mut self) {
        self.enabled = !self.enabled;
        self.asleep = false;
        self.close();
    }

    pub fn defer(&mut self, now: f64) {
        self.after = now + PAUSE_RESUME_DELAY;
        self.close();
    }

    pub fn update(
        &mut self,
        ctx: &eframe::egui::Context,
        now: f64,
        visible: bool,
        busy: bool,
        intro: bool,
        opts: &Options,
    ) {
        if !visible || !shared(opts) || self.device != opts.device {
            stop_burst();
        }
        if self.device != opts.device {
            self.close_fast();
            self.device.clone_from(&opts.device);
        }
        let serial = PLAY_SERIAL.load(Ordering::Acquire);
        if self.serial != serial || busy {
            if self.serial != serial {
                self.asleep = false;
            }
            self.serial = serial;
            self.defer(now);
            return;
        }
        if !visible || !shared(opts) {
            self.close_fast();
            return;
        }
        if !self.enabled || self.asleep {
            self.close();
            return;
        }
        if self
            .output
            .as_ref()
            .is_some_and(|o| o.released.load(Ordering::Acquire))
        {
            let intentional = self.output.as_ref().is_some_and(|o| o.stopped());
            self.output = None;
            if !intentional {
                self.after = now + 5.;
            }
        }
        if self.after > now {
            ctx.request_repaint_after(Duration::from_secs_f64(self.after - now));
            return;
        }
        if self.output.is_none() {
            let Some(volume) = opts.volume.clone() else {
                return;
            };
            #[cfg(target_os = "android")]
            if let Some(burst) = BURST.lock().ok().and_then(|w| w.upgrade()) {
                if !burst.released.load(Ordering::Acquire) {
                    burst.retire.store(true, Ordering::Release);
                    ctx.request_repaint_after(Duration::from_millis(16));
                    return;
                }
            }
            let out = Arc::new(Output {
                device: opts.device.clone(),
                ..Output::default()
            });
            let prev = {
                let Ok(mut slot) = ACTIVE.lock() else { return };
                if PLAY_SERIAL.load(Ordering::Acquire) != serial || !shared(opts) {
                    return;
                }
                let old = slot.upgrade();
                if let Some(ref prev_out) = old {
                    prev_out.stop(false);
                }
                *slot = Arc::downgrade(&out);
                old
            };
            let worker = out.clone();
            let name = self.device.clone();
            let repaint = ctx.clone();
            if thread::Builder::new()
                .name("wm-ambience".into())
                .spawn(move || {
                    let _ = worker.owner.set(thread::current());
                    run(&worker, prev, &name, volume);
                    worker.released.store(true, Ordering::Release);
                    repaint.request_repaint();
                })
                .is_err()
            {
                self.after = now + 5.;
                ctx.request_repaint_after(Duration::from_secs(5));
                return;
            }
            self.output = Some(out);
        }
        if !intro {
            self.idle();
        }
    }

    // Never enqueue a late chime if opening the device took longer than the animation.
    fn cue(&self, flag: u8) {
        if let Some(out) = &self.output {
            if out.ready.load(Ordering::Acquire) {
                out.flags.fetch_or(flag, Ordering::Release);
            }
        }
    }

    pub fn pulse(&self) {
        self.cue(PULSE);
    }

    pub fn reveal(&self) {
        self.cue(REVEAL);
        self.idle();
    }

    pub fn skip(&self) {
        self.cue(SKIP);
        self.idle();
    }

    pub fn idle(&self) {
        if let Some(out) = &self.output {
            if out.flags.load(Ordering::Relaxed) & IDLE == 0 {
                out.flags.fetch_or(IDLE, Ordering::Release);
            }
        }
    }
}

impl Drop for Ambience {
    fn drop(&mut self) {
        stop_burst();
        self.close_fast();
    }
}

fn decode(bytes: &'static [u8]) -> Option<Vec<f32>> {
    let (mut stream, _) = wm_player::audio::Stream::new(Cursor::new(bytes), 0.).ok()?;
    if stream.channels() != 2 || stream.rate() != RATE as u32 {
        return None;
    }
    let mut pcm = Vec::new();
    let mut packet = Vec::new();
    loop {
        packet.clear();
        stream.decode(&mut packet).ok()?;
        if packet.is_empty() {
            return (pcm.len() >= 4).then_some(pcm);
        }
        pcm.extend_from_slice(&packet);
    }
}

struct Mix {
    tracks: [Vec<f32>; 3],
    frame: [f64; 3],
    fade_in: f64,
    fade_in_secs: f64,
    idle_breath: f64,
    stop_env: f64,
    gain: f32,
    pulse_gain: f32,
    idle_touched: bool,
    sfx: sfx::Mixer,
}

impl Mix {
    fn load() -> Option<Self> {
        let tracks = [
            decode(include_bytes!("../audio/pulse.flac"))?,
            decode(include_bytes!("../audio/reveal.flac"))?,
            decode(include_bytes!("../audio/idle.flac"))?,
        ];
        let idle_len = tracks[2].len() / 2;
        let resume_at = saved_idle_frame(idle_len);
        Some(Self::from_tracks(tracks, resume_at))
    }

    fn from_tracks(tracks: [Vec<f32>; 3], resume_at: f64) -> Self {
        let idle_len = tracks[2].len() / 2;
        let start_idle = if resume_at.is_finite() && resume_at > 0.0 && resume_at < idle_len as f64
        {
            resume_at
        } else {
            0.0
        };
        let fade_in_secs = if start_idle > 0.0 {
            RESUME_FADE_IN_SECS
        } else {
            INTRO_FADE_IN_SECS
        };
        Self {
            tracks,
            frame: [0., 0., start_idle],
            fade_in: 0.,
            fade_in_secs,
            idle_breath: 0.,
            stop_env: 1.,
            gain: 0.,
            pulse_gain: 1.,
            idle_touched: false,
            sfx: sfx::Mixer::new(),
        }
    }

    fn sync_sfx(&mut self, out: &Output, rate: u32) {
        self.sfx
            .sync(&out.sfx, rate, out.fast_stopped() || !sfx::allowed());
    }

    // Source clock in fractional stereo frames. Handles PlayStation-style loop-end
    // fade-out -> silent breath -> fade-in, smooth Play/Pause cross-dissolves, and
    // zero-allocation polyphonic one-shot SFX mixing.
    fn next(&mut self, flags: u8, step: f64, level: f32) -> [f32; 2] {
        let mut pair = [0.; 2];
        let slew = step as f32 / (RATE as f32 * GAIN_SLEW_SECS as f32);
        self.gain += (level - self.gain).clamp(-slew, slew);

        let stopping = flags & STOP != 0;
        let stop_mult = if stopping {
            let fade_secs = if flags & STOP_FAST != 0 {
                FAST_STOP_FADE_SECS
            } else {
                SHARED_STOP_FADE_SECS
            };
            self.stop_env = (self.stop_env - step / (fade_secs * RATE as f64)).max(0.0);
            smoothstep(self.stop_env)
        } else {
            1.0
        };
        if stopping && stop_mult <= 0.0 {
            return [0., 0.];
        }

        if flags & SKIP != 0 {
            self.pulse_gain = (self.pulse_gain - slew).max(0.);
        }

        for (i, data) in self.tracks.iter().enumerate() {
            if flags & (1 << i) == 0 {
                continue;
            }
            let len = data.len() / 2;
            if i == 2 {
                self.idle_touched = true;
                if self.idle_breath > 0.0 {
                    self.idle_breath = (self.idle_breath - step).max(0.0);
                    continue;
                }
            }
            let pos = &mut self.frame[i];
            let j = *pos as usize;
            if j >= len {
                continue;
            }
            let k = if j + 1 < len { j + 1 } else { j };
            let frac = (*pos - j as f64) as f32;
            let envelope = if i == 2 {
                let fade_in_env = smoothstep(self.fade_in);
                self.fade_in = (self.fade_in + step / (self.fade_in_secs * RATE as f64)).min(1.0);
                let remaining = (len as f64 - *pos).max(0.0);
                let fade_out_frames = LOOP_FADE_OUT_SECS * RATE as f64;
                let fade_out_env = if remaining < fade_out_frames {
                    smoothstep(remaining / fade_out_frames)
                } else {
                    1.0
                };
                fade_in_env * fade_out_env
            } else {
                self.pulse_gain
            };
            let amp = envelope * self.gain * stop_mult;
            for ch in 0..2 {
                let a = data[j * 2 + ch];
                let b = data[k * 2 + ch];
                pair[ch] += (a + frac * (b - a)) * amp;
            }
            *pos += step;
            if i == 2 && *pos >= len as f64 {
                *pos = 0.0;
                self.idle_breath = LOOP_BREATH_SECS * RATE as f64;
                self.fade_in = 0.0;
                self.fade_in_secs = LOOP_FADE_IN_SECS;
            }
        }

        if self.sfx.active() {
            let [left, right] = self.sfx.next(step);
            pair[0] += left * self.gain * stop_mult;
            pair[1] += right * self.gain * stop_mult;
        }

        pair[0] = pair[0].clamp(-0.96, 0.96);
        pair[1] = pair[1].clamp(-0.96, 0.96);
        pair
    }

    fn is_stopped_silent(&self, stopping: bool) -> bool {
        stopping && (self.stop_env <= 0.0 || self.gain == 0.0)
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut mix: Mix,
    out: Arc<Output>,
    volume: Arc<AtomicU8>,
) -> Option<cpal::Stream> {
    let channels = config.channels as usize;
    let rate = config.sample_rate.0;
    let step = RATE as f64 / rate as f64;
    let error = out.clone();
    device
        .build_output_stream(
            config,
            move |dst: &mut [T], _| {
                mix.sync_sfx(&out, rate);
                let flags = out.flags.load(Ordering::Acquire);
                let stopping = flags & STOP != 0;
                let target = volume_level(volume.load(Ordering::Relaxed));
                for frame in dst.chunks_exact_mut(channels) {
                    let [l, r] = mix.next(flags, step, target);
                    if channels == 1 {
                        frame[0] = T::from_sample((l + r) * 0.5);
                    } else {
                        frame[0] = T::from_sample(l);
                        frame[1] = T::from_sample(r);
                        frame[2..].fill(T::from_sample(0.));
                    }
                }
                if mix.idle_touched {
                    IDLE_FRAME.store(mix.frame[2].to_bits(), Ordering::Release);
                }
                if mix.is_stopped_silent(stopping) {
                    out.silent.store(true, Ordering::Release);
                }
            },
            move |_| error.stop(true),
            None,
        )
        .ok()
}

fn run(
    out: &Arc<Output>,
    prev: Option<Arc<Output>>,
    name: &str,
    volume: Arc<AtomicU8>,
) -> Option<()> {
    if let Some(old) = prev {
        old.wait_for_release_timeout(Duration::from_millis(650));
    }
    if out.stopped() {
        return None;
    }
    #[cfg(target_os = "android")]
    if !out.burst {
        // A tap can race the UI's idle check while the previous output
        // retires. Do not count our own AudioTrack as an external player.
        while !crate::android_bt::can_start_ambience() {
            if out.stopped() || !crate::android_bt::is_activity_foreground() {
                out.stop(true);
                return None;
            }
            if let Some(burst) = BURST.lock().ok().and_then(|w| w.upgrade()) {
                if !burst.released.load(Ordering::Acquire) {
                    burst.retire.store(true, Ordering::Release);
                    out.stop(true);
                    return None;
                }
            }
            let recent = LAST_BURST_CLOSE
                .lock()
                .ok()
                .and_then(|last| *last)
                .is_some_and(|t| t.elapsed() < Duration::from_millis(550));
            if !recent {
                return None;
            }
            thread::sleep(Duration::from_millis(16));
        }
    }
    if out.stopped() || !sfx::allowed() {
        return None;
    }
    let host = cpal::default_host();
    let device = if name.is_empty() {
        host.default_output_device()?
    } else {
        host.output_devices()
            .ok()?
            .find(|d| d.name().ok().as_deref() == Some(name))?
    };
    #[cfg(not(target_os = "android"))]
    let (config, format) = {
        let default = device.default_output_config().ok()?;
        let mut config = default.config();
        if let cpal::SupportedBufferSize::Range { min, max } = *default.buffer_size() {
            // Ask for a 5 ms callback where the driver advertises support.
            // Keep the native default on backends without a known size range.
            let frames = config.sample_rate.0 / 200;
            if (min..=max).contains(&frames) {
                config.buffer_size = cpal::BufferSize::Fixed(frames);
            }
        }
        (config, default.sample_format())
    };
    #[cfg(target_os = "android")]
    let (config, format) = (
        StreamConfig {
            channels: 2,
            sample_rate: cpal::SampleRate(RATE as u32),
            buffer_size: cpal::BufferSize::Fixed((RATE / 200) as u32),
        },
        SampleFormat::F32,
    );
    let open = |config: &StreamConfig| {
        let mix = if out.burst {
            let mut m = Mix::from_tracks(Default::default(), 0.);
            // No ambience ramp on a short burst: preserve the first transient.
            m.gain = volume_level(volume.load(Ordering::Relaxed));
            m
        } else {
            Mix::load()?
        };
        if out.stopped() || !sfx::allowed() {
            return None;
        }
        match format {
            SampleFormat::F32 => build::<f32>(&device, config, mix, out.clone(), volume.clone()),
            SampleFormat::I16 => build::<i16>(&device, config, mix, out.clone(), volume.clone()),
            SampleFormat::I32 => build::<i32>(&device, config, mix, out.clone(), volume.clone()),
            _ => None,
        }
    };
    let stream = open(&config).or_else(|| {
        if out.stopped() || matches!(config.buffer_size, cpal::BufferSize::Default) {
            return None;
        }
        open(&StreamConfig {
            buffer_size: cpal::BufferSize::Default,
            ..config
        })
    })?;
    if out.stopped() || !sfx::allowed() {
        return None;
    }
    stream.play().ok()?;
    out.ready.store(true, Ordering::Release);
    if out.burst {
        run_until_idle(out);
        drop(stream);
        return Some(());
    }
    while !out.stopped() {
        thread::park();
    }
    let started = Instant::now();
    loop {
        if out.silent.load(Ordering::Acquire) {
            break;
        }
        let max_wait = if out.fast_stopped() {
            Duration::from_millis(90)
        } else {
            Duration::from_millis(650)
        };
        if started.elapsed() >= max_wait {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    drop(stream);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_CURSOR_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn animation_drives_both_cues_without_replaying_late_events() {
        let mut a = Ambience::new(true);
        let out = Arc::new(Output::default());
        a.output = Some(out.clone());
        a.pulse();
        assert_eq!(out.flags.load(Ordering::Acquire), 0);
        out.ready.store(true, Ordering::Release);
        a.pulse();
        assert_eq!(out.flags.load(Ordering::Acquire), PULSE);
        a.reveal();
        a.idle();
        assert_eq!(out.flags.load(Ordering::Acquire), PULSE | REVEAL | IDLE);
        a.defer(12.);
        assert!(out.stopped());
        assert!(!out.fast_stopped());
        assert!((a.after - (12. + PAUSE_RESUME_DELAY)).abs() < 1e-6);
        a.sleep();
        assert!(a.asleep);
        a.toggle();
        assert!(!a.enabled);
    }

    #[test]
    fn skipped_intro_and_invisibility_never_start_a_delayed_reveal() {
        let mut a = Ambience::new(true);
        let out = Arc::new(Output::default());
        out.ready.store(true, Ordering::Release);
        a.output = Some(out.clone());
        a.pulse();
        a.skip();
        assert_eq!(out.flags.load(Ordering::Acquire), PULSE | SKIP | IDLE);
        let ctx = eframe::egui::Context::default();
        a.update(&ctx, 4., false, false, false, &Options::default());
        assert!(out.stopped());
        assert!(out.fast_stopped());
        assert!(a.output.is_none());
        a.reveal();
        assert_eq!(out.flags.load(Ordering::Acquire) & REVEAL, 0);
    }

    #[test]
    fn intentional_stop_skips_five_second_error_backoff() {
        let mut a = Ambience::new(true);
        let out = Arc::new(Output::default());
        out.stop(true);
        out.released.store(true, Ordering::Release);
        a.output = Some(out);
        let ctx = eframe::egui::Context::default();
        a.update(&ctx, 10., true, false, false, &Options::default());
        assert!(
            a.after <= 10.,
            "Expected no 5s backoff after intentional stop, got {}",
            a.after
        );

        // Unexpected stream exit without STOP flag still applies 5s retry backoff.
        let mut b = Ambience::new(true);
        let crashed = Arc::new(Output::default());
        crashed.released.store(true, Ordering::Release);
        b.output = Some(crashed);
        b.update(&ctx, 10., true, false, false, &Options::default());
        assert_eq!(b.after, 15.);
    }

    #[test]
    #[ignore = "Opens the default shared device at zero volume"]
    fn silent_burst_handoff() {
        let opts = Options {
            volume: Some(Arc::new(AtomicU8::new(0))),
            ..Default::default()
        };
        let ambience = Ambience::new(false);
        let _cache = sfx::Mixer::new();
        let mut previous = None;
        for i in 0..6 {
            let start = Instant::now();
            ambience.try_mix_sfx(&opts, sfx::Event::pulse(0., i, false), false);
            let out = BURST.lock().unwrap().upgrade().expect("burst stream");
            if let Some(ref prev) = previous {
                assert!(Arc::ptr_eq(&out, prev), "reopened a warm stream");
            }
            while out.sfx.pending() && start.elapsed() < Duration::from_secs(3) {
                assert!(!out.released.load(Ordering::Acquire), "device open failed");
                thread::sleep(Duration::from_micros(100));
            }
            assert!(!out.sfx.pending() && out.sfx.busy());
            eprintln!("tap {i} accepted by callback after {:?}", start.elapsed());
            previous = Some(out);
            thread::sleep(Duration::from_millis(63));
        }
        let out = previous.unwrap();
        let start = Instant::now();
        while !out.released.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(4) {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(out.released.load(Ordering::Acquire));
        assert!(!out.sfx.busy());
        eprintln!("burst released after {:?}", start.elapsed());
    }

    #[test]
    #[ignore = "Opens the default shared device at zero volume"]
    fn silent_output_handoff() {
        let out = Arc::new(Output::default());
        let worker = out.clone();
        let job = thread::spawn(move || {
            let _ = worker.owner.set(thread::current());
            run(&worker, None, "", Arc::new(AtomicU8::new(0)))
        });
        let start = Instant::now();
        while !out.ready.load(Ordering::Acquire)
            && !job.is_finished()
            && start.elapsed() < Duration::from_secs(5)
        {
            thread::sleep(Duration::from_millis(5));
        }
        out.flags.fetch_or(PULSE | IDLE, Ordering::Release);
        thread::sleep(Duration::from_millis(80));
        out.stop(true);
        assert!(job.join().unwrap().is_some());
        assert!(out.silent.load(Ordering::Acquire));
    }

    #[test]
    fn playstation_loop_fades_out_breathes_and_fades_in() {
        let _guard = TEST_CURSOR_LOCK.lock().unwrap();
        IDLE_FRAME.store(0, Ordering::Release);
        let mut mix = Mix::load().unwrap();
        let len = RATE * 60;
        assert_eq!(mix.tracks[2].len(), len * 2);
        for track in &mix.tracks {
            let peak = track.iter().map(|v| v.abs()).fold(0f32, f32::max);
            assert!((0.08..0.2).contains(&peak));
        }

        // Jump cleanly into mid-track at full steady-state gain & fade-in.
        mix.gain = 1.0;
        mix.fade_in = 1.0;
        let fade_out_start = len - (LOOP_FADE_OUT_SECS * RATE as f64) as usize;
        mix.frame[2] = (fade_out_start - 10) as f64;
        let before = mix.next(IDLE, 1., 1.);
        let expected_before = mix.tracks[2][(fade_out_start - 10) * 2];
        assert!((before[0] - expected_before).abs() < 1e-6);

        // Advance near end of loop -> smoothly fades toward silence.
        mix.frame[2] = (len - 2) as f64;
        let tail_1 = mix.next(IDLE, 1., 1.);
        let tail_2 = mix.next(IDLE, 1., 1.);
        assert!(tail_1[0].abs() < 1e-4 && tail_2[0].abs() < 1e-4);

        // Wrapped into the serene PlayStation breath -> strictly silent for LOOP_BREATH_SECS.
        assert_eq!(mix.frame[2], 0.0);
        assert!(mix.idle_breath > 0.0);
        let breath_frames = (LOOP_BREATH_SECS * RATE as f64) as usize;
        for _ in 0..breath_frames {
            assert_eq!(mix.next(IDLE, 1., 1.), [0.0, 0.0]);
        }
        assert_eq!(mix.idle_breath, 0.0);
        assert_eq!(mix.fade_in, 0.0);
        assert_eq!(mix.fade_in_secs, LOOP_FADE_IN_SECS);

        // Fresh cycle blooms smoothly from 0 -> 1 over LOOP_FADE_IN_SECS.
        let first_bloom = mix.next(IDLE, 1., 1.);
        assert_eq!(first_bloom, [0.0, 0.0]);
        for _ in 0..(RATE * 3) {
            mix.next(IDLE, 1., 1.);
        }
        assert_eq!(mix.fade_in, 1.0);
    }

    #[test]
    fn idle_cursor_resumes_exact_position_with_smooth_fades() {
        let _guard = TEST_CURSOR_LOCK.lock().unwrap();
        let len = RATE * 60;
        IDLE_FRAME.store(0, Ordering::Release);
        let mut first = Mix::load().unwrap();
        assert_eq!(first.frame[2], 0.0);
        assert_eq!(first.fade_in_secs, INTRO_FADE_IN_SECS);

        // Advance 14.5 seconds into idle.flac, then perform PlayStation shared fade-out (480 ms).
        first.gain = 1.0;
        first.fade_in = 1.0;
        first.frame[2] = (RATE as f64) * 14.5;
        let stop_frames = (SHARED_STOP_FADE_SECS * RATE as f64) as usize;
        for _ in 0..(stop_frames / 2) {
            first.next(IDLE | STOP, 1., 1.);
        }
        assert!(
            first.stop_env > 0.45 && first.stop_env < 0.55,
            "Shared stop should still be smoothly dissolving halfway through 480ms"
        );
        for _ in 0..(stop_frames + 100) {
            first.next(IDLE | STOP, 1., 1.);
        }
        assert!(first.is_stopped_silent(true));
        assert_eq!(first.next(IDLE | STOP, 1., 1.), [0.0, 0.0]);

        // Persist exact cursor and load a brand-new Mix (simulating pause -> play -> pause).
        let paused_at = first.frame[2];
        assert!(paused_at > (RATE as f64) * 14.9 && paused_at < (len as f64));
        IDLE_FRAME.store(paused_at.to_bits(), Ordering::Release);

        let mut resumed = Mix::load().unwrap();
        assert_eq!(resumed.frame[2], paused_at);
        assert_eq!(resumed.fade_in, 0.0);
        assert_eq!(resumed.fade_in_secs, RESUME_FADE_IN_SECS);

        // Fast stop finishes cleanly within 45ms.
        resumed.gain = 1.0;
        let fast_frames = (FAST_STOP_FADE_SECS * RATE as f64) as usize + 16;
        for _ in 0..fast_frames {
            resumed.next(IDLE | STOP | STOP_FAST, 1., 1.);
        }
        assert!(resumed.is_stopped_silent(true));

        // Reset global static so parallel tests remain isolated.
        IDLE_FRAME.store(0, Ordering::Release);
    }

    #[test]
    fn eligible_taps_use_the_ready_output_without_a_second_stream() {
        let mut ambience = Ambience::new(true);
        let output = Arc::new(Output::default());
        output.ready.store(true, Ordering::Release);
        ambience.output = Some(output.clone());
        let mut opts = Options::default();
        let event = sfx::Event::pulse(0., 0, false);
        opts.exclusive = true;
        ambience.try_mix_sfx(&opts, event, false);
        assert!(!output.sfx.busy());
        opts.exclusive = false;
        opts.device = "ASIO · DAC".into();
        assert!(!shared(&opts));
        opts.device.clear();
        ambience.try_mix_sfx(&opts, event, false);
        assert!(output.sfx.busy());
    }

    #[test]
    fn play_latch_survives_a_shared_fade_without_moving_the_idle_cursor() {
        let out = Output::default();
        let mut burst = Mix::from_tracks(Default::default(), 0.);
        burst.gain = 1.;
        out.sfx
            .push(sfx::Event::deck(crate::tape_sfx::DeckSfx::PlayLatch));
        burst.sync_sfx(&out, RATE as u32);
        let mut ambient = Mix::from_tracks([vec![0.; 2], vec![0.; 2], vec![0.; RATE * 2]], 0.);
        let mut last = 0;
        for i in 0..RATE / 10 {
            ambient.next(IDLE | STOP, 1., 1.);
            if burst.next(0, 1., 1.)[0].abs() > 1e-5 {
                last = i;
            }
        }
        assert!(last > 48 * 88 && last < 48 * 92);
        assert_eq!(burst.frame[2], 0.);
        assert!(ambient.stop_env < 1. && ambient.frame[2] > 0.);
    }

    #[test]
    fn injected_sfx_mixes_bounded_and_completes() {
        let mut mix =
            Mix::from_tracks([vec![0.0; 16], vec![0.0; 16], vec![0.0; RATE * 4 * 2]], 0.0);
        mix.gain = 1.0;
        let out = Arc::new(Output::default());
        assert!(out
            .sfx
            .push(sfx::Event::deck(crate::tape_sfx::DeckSfx::Key)));
        mix.sync_sfx(&out, RATE as u32);
        assert!(mix.sfx.active());
        let mut peak = 0.0f32;
        for _ in 0..(RATE / 30) {
            let [l, r] = mix.next(IDLE, 1., 1.);
            peak = peak.max(l.abs()).max(r.abs());
        }
        assert!(
            (peak - 0.22).abs() < 0.01,
            "Expected SFX peak ~0.22, got {peak}"
        );
        mix.sync_sfx(&out, RATE as u32);
        assert!(!mix.sfx.active());
    }
}
