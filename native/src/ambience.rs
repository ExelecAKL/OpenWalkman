//! Foreground-only UI sound. The decoder, queue, DSP, media session and exclusive
//! playback outputs never see these samples. Decode on the stream owner thread.
use crate::{audio_ring::volume_level, playback::Options};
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
const PAUSE_DELAY: f64 = 60.0;
const PULSE: u8 = 1;
const REVEAL: u8 = 2;
const IDLE: u8 = 4;
const SKIP: u8 = 8;
const STOP: u8 = 16;

// A transport command can come from a phone headset or SMTC with no UI frame.
static ACTIVE: Mutex<Weak<Output>> = Mutex::new(Weak::new());
static PLAY_SERIAL: AtomicU64 = AtomicU64::new(0);

pub(crate) fn interrupt() -> Option<Arc<Output>> {
    let out = ACTIVE.lock().ok()?.upgrade()?;
    out.stop();
    Some(out)
}

pub(crate) fn playback_starting() -> Option<Arc<Output>> {
    PLAY_SERIAL.fetch_add(1, Ordering::AcqRel);
    interrupt()
}

#[derive(Default)]
pub(crate) struct Output {
    flags: AtomicU8,
    ready: AtomicBool,
    silent: AtomicBool,
    released: AtomicBool,
    owner: OnceLock<thread::Thread>,
}

impl Output {
    fn stop(&self) {
        self.flags.fetch_or(STOP, Ordering::Release);
        if let Some(owner) = self.owner.get() {
            owner.unpark();
        }
    }

    // Only the decoder worker waits, never the UI or device callback. Avoid
    // racing a new exclusive stream against the closing shared UI stream.
    pub(crate) fn wait_for_release(&self) {
        let start = Instant::now();
        while !self.released.load(Ordering::Acquire) && start.elapsed() < Duration::from_millis(120)
        {
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn stopped(&self) -> bool {
        self.flags.load(Ordering::Acquire) & STOP != 0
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

    fn close(&mut self) {
        if let Some(out) = self.output.take() {
            out.stop();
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
        self.after = now + PAUSE_DELAY;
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
        let serial = PLAY_SERIAL.load(Ordering::Acquire);
        if self.serial != serial || busy {
            if self.serial != serial {
                self.asleep = false;
            }
            self.serial = serial;
            self.defer(now);
            return;
        }
        if !self.enabled
            || self.asleep
            || !visible
            || opts.exclusive
            || opts.device.starts_with("ASIO · ")
        {
            self.close();
            return;
        }
        if self.device != opts.device {
            self.close();
            self.device.clone_from(&opts.device);
        }
        if self
            .output
            .as_ref()
            .is_some_and(|o| o.released.load(Ordering::Acquire))
        {
            self.close();
            self.after = now + 5.;
        }
        if self.after > now {
            ctx.request_repaint_after(Duration::from_secs_f64(self.after - now));
            return;
        }
        if self.output.is_none() {
            let Some(volume) = opts.volume.clone() else {
                return;
            };
            let out = Arc::new(Output::default());
            {
                let Ok(mut slot) = ACTIVE.lock() else { return };
                if PLAY_SERIAL.load(Ordering::Acquire) != serial {
                    return;
                }
                if let Some(old) = slot.upgrade() {
                    old.stop();
                }
                *slot = Arc::downgrade(&out);
            }
            let worker = out.clone();
            let name = self.device.clone();
            let repaint = ctx.clone();
            if thread::Builder::new()
                .name("wm-ambience".into())
                .spawn(move || {
                    let _ = worker.owner.set(thread::current());
                    run(&worker, &name, volume);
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
        self.close();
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
    gain: f32,
    pulse_gain: f32,
}

impl Mix {
    fn load() -> Option<Self> {
        Some(Self {
            tracks: [
                decode(include_bytes!("../audio/pulse.flac"))?,
                decode(include_bytes!("../audio/reveal.flac"))?,
                decode(include_bytes!("../audio/idle.flac"))?,
            ],
            frame: [0.; 3],
            fade_in: 0.,
            gain: 0.,
            pulse_gain: 1.,
        })
    }

    // Source clock in fractional stereo frames. Interpolate across the wrap
    // as well, so 44.1 kHz devices have no duplicated sample or silent pad.
    fn next(&mut self, flags: u8, step: f64, level: f32) -> [f32; 2] {
        let mut pair = [0.; 2];
        let slew = step as f32 / (RATE as f32 * 0.018);
        self.gain += (level - self.gain).clamp(-slew, slew);
        if flags & SKIP != 0 {
            self.pulse_gain = (self.pulse_gain - slew).max(0.);
        }
        for (i, data) in self.tracks.iter().enumerate() {
            if flags & (1 << i) == 0 {
                continue;
            }
            let pos = &mut self.frame[i];
            let len = data.len() / 2;
            let j = *pos as usize;
            if j >= len {
                continue;
            }
            let k = if j + 1 < len {
                j + 1
            } else if i == 2 {
                0
            } else {
                j
            };
            let frac = (*pos - j as f64) as f32;
            let envelope = if i == 2 {
                let t = self.fade_in as f32;
                self.fade_in = (self.fade_in + step / (3 * RATE) as f64).min(1.);
                t * t * (3. - 2. * t)
            } else {
                self.pulse_gain
            };
            for ch in 0..2 {
                let a = data[j * 2 + ch];
                let b = data[k * 2 + ch];
                pair[ch] += (a + frac * (b - a)) * envelope * self.gain;
            }
            *pos += step;
            if i == 2 && *pos >= len as f64 {
                *pos -= len as f64;
            }
        }
        pair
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
    let step = RATE as f64 / config.sample_rate.0 as f64;
    let error = out.clone();
    device
        .build_output_stream(
            config,
            move |dst: &mut [T], _| {
                let flags = out.flags.load(Ordering::Acquire);
                let stopping = flags & STOP != 0;
                let target = if stopping {
                    0.
                } else {
                    volume_level(volume.load(Ordering::Relaxed))
                };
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
                if stopping && mix.gain == 0. {
                    out.silent.store(true, Ordering::Release);
                }
            },
            move |_| error.stop(),
            None,
        )
        .ok()
}

fn run(out: &Arc<Output>, name: &str, volume: Arc<AtomicU8>) -> Option<()> {
    #[cfg(target_os = "android")]
    if !crate::android_bt::can_start_ambience() {
        return None;
    }
    let mix = Mix::load()?;
    if out.stopped() {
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
        (default.config(), default.sample_format())
    };
    #[cfg(target_os = "android")]
    let (config, format) = (
        StreamConfig {
            channels: 2,
            sample_rate: cpal::SampleRate(RATE as u32),
            buffer_size: cpal::BufferSize::Default,
        },
        SampleFormat::F32,
    );
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &config, mix, out.clone(), volume),
        SampleFormat::I16 => build::<i16>(&device, &config, mix, out.clone(), volume),
        SampleFormat::I32 => build::<i32>(&device, &config, mix, out.clone(), volume),
        _ => None,
    }?;
    if out.stopped() {
        return None;
    }
    stream.play().ok()?;
    out.ready.store(true, Ordering::Release);
    while !out.stopped() {
        thread::park();
    }
    let started = Instant::now();
    while !out.silent.load(Ordering::Acquire) && started.elapsed() < Duration::from_millis(65) {
        thread::sleep(Duration::from_millis(1));
    }
    drop(stream);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(a.after, 72.);
        a.sleep();
        assert!(a.asleep);
        a.toggle();
        assert!(!a.enabled);
    }

    #[test]
    fn skipped_intro_and_focus_loss_never_start_a_delayed_reveal() {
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
        assert!(a.output.is_none());
        a.reveal();
        assert_eq!(out.flags.load(Ordering::Acquire) & REVEAL, 0);
    }

    #[test]
    #[ignore = "Opens the default shared device at zero volume"]
    fn silent_output_handoff() {
        let out = Arc::new(Output::default());
        let worker = out.clone();
        let job = thread::spawn(move || {
            let _ = worker.owner.set(thread::current());
            run(&worker, "", Arc::new(AtomicU8::new(0)))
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
        out.stop();
        assert!(job.join().unwrap().is_some());
        assert!(out.silent.load(Ordering::Acquire));
    }

    #[test]
    fn rendered_loop_wraps_at_full_level_and_fades_to_silence() {
        let mut mix = Mix::load().unwrap();
        assert_eq!(mix.tracks[2].len(), RATE * 60 * 2);
        for track in &mix.tracks {
            let peak = track.iter().map(|v| v.abs()).fold(0f32, f32::max);
            assert!((0.08..0.2).contains(&peak));
        }
        for _ in 0..RATE {
            assert_eq!(mix.next(0, 1., 1.), [0., 0.]);
        }
        for _ in 0..71040 {
            mix.next(PULSE, 1., 1.);
        }
        assert_eq!(mix.frame, [71040., 0., 0.]);
        mix.next(PULSE | REVEAL | IDLE, 1., 1.);
        assert_eq!(mix.frame, [71041., 1., 1.]);
        mix.fade_in = 1.;
        mix.frame[2] = (RATE * 60 - 1) as f64;
        let last = mix.next(IDLE, 1., 1.);
        let first = mix.next(IDLE, 1., 1.);
        for ch in 0..2 {
            assert!((last[ch] - first[ch]).abs() < 0.002);
            assert_eq!(first[ch], mix.tracks[2][ch]);
        }
        mix.frame[2] = (RATE * 60) as f64 - 0.5;
        let middle = mix.next(IDLE, 48000. / 44100., 1.);
        assert!((middle[0] - (last[0] + first[0]) / 2.).abs() < 1e-6);
        for _ in 0..1000 {
            mix.next(IDLE | STOP, 1., 0.);
        }
        assert_eq!(mix.next(IDLE | STOP, 1., 0.), [0., 0.]);
    }
}
