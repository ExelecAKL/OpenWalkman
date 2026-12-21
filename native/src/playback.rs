use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SampleRate, SizedSample, StreamConfig,
};
use rubato::{FftFixedInOut, Resampler};
use std::{
    collections::VecDeque,
    fs::File,
    io::BufReader,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use wm_player::{
    audio::Stream,
    dsd::{self, RawDsd, NEAR_DSD_RATES},
};

pub use crate::dsp::HZ;

pub struct LiveDsp {
    rev: AtomicU64,
    cfg: Mutex<crate::dsp::LiveConfig>,
}
impl LiveDsp {
    pub fn new(cfg: crate::dsp::LiveConfig) -> Self {
        Self {
            rev: AtomicU64::new(1),
            cfg: Mutex::new(cfg),
        }
    }
    pub fn update(&self, cfg: crate::dsp::LiveConfig) {
        if let Ok(mut guard) = self.cfg.lock() {
            *guard = cfg;
        }
        self.rev.fetch_add(1, Ordering::Release);
    }
    fn rev(&self) -> u64 {
        self.rev.load(Ordering::Acquire)
    }
    fn snapshot(&self) -> crate::dsp::LiveConfig {
        self.cfg.lock().map(|g| *g).unwrap_or_default()
    }
}

#[cfg(test)]
#[test]
#[ignore = "Opens the default output for a short, silent stream"]
fn silent_device_probe() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../test-results/silence.wav");
    assert!(path.is_file());
    for (strict, exclusive) in [(false, false), (true, false), (true, true)] {
        let stream = Player::play(
            path.clone(),
            0.,
            24,
            Options {
                strict,
                exclusive,
                ..Default::default()
            },
        );
        for _ in 0..500 {
            let done = {
                let meter = stream.meter.lock().unwrap();
                meter.ended || meter.error.is_some()
            };
            if done {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let meter = stream.meter.lock().unwrap();
        println!(
            "strict={strict}, exclusive={exclusive} | {} | played {:.4}s | {:?}",
            meter.path, meter.seconds, meter.error
        );
        assert!(meter.ended || meter.error.is_some(), "Audio device stalled");
        if strict && meter.ended {
            assert!(meter.path.contains("192000 Hz"));
        }
    }
}

#[derive(Clone, Debug)]
pub struct NextTrack {
    pub id: usize,
    pub path: PathBuf,
    pub bits: u16,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum BgAction {
    Pause,
    Play,
    Toggle,
    Jump(NextTrack, f64),
    Wake,
}

#[derive(Clone, Default)]
pub struct Options {
    pub strict: bool,
    pub exclusive: bool,
    pub equalize: bool,
    pub iem_limited: bool,
    pub bands: [f32; 10],
    pub volume: Option<Arc<std::sync::atomic::AtomicU8>>,
    pub device: String,
    pub mix: Option<Arc<std::sync::atomic::AtomicU32>>,
    pub fade_from: Option<(Arc<std::sync::atomic::AtomicU32>, f64)>,
    pub fx: crate::dsp::Effects,
    pub track_id: usize,
    pub auto_advance: Option<Arc<dyn Fn() -> Option<NextTrack> + Send + Sync>>,
    pub on_track_live: Option<Arc<dyn Fn(usize) + Send + Sync>>,
    pub on_pause_changed: Option<Arc<dyn Fn(bool, f64) + Send + Sync>>,
}

#[derive(Default)]
pub struct Meter {
    pub seconds: f64,
    pub path: String,
    pub error: Option<String>,
    pub ended: bool,
    pub paused: bool,
    pub track_id: Option<usize>,
}

pub struct Player {
    stop: Arc<AtomicBool>,
    is_tail: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    pub meter: Arc<Mutex<Meter>>,
    mix: Arc<std::sync::atomic::AtomicU32>,
    dsp: Arc<LiveDsp>,
    cmd_tx: Sender<BgAction>,
    job: Option<thread::JoinHandle<()>>,
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(BgAction::Wake);
        if let Some(thread) = self.job.take() {
            let _ = thread.join();
        }
    }
}

impl Player {
    pub fn fader(&self) -> Arc<std::sync::atomic::AtomicU32> {
        self.mix.clone()
    }
    pub fn update_dsp(&self, cfg: crate::dsp::LiveConfig) {
        self.dsp.update(cfg);
    }
    #[allow(dead_code)]
    pub fn send_action(&self, act: BgAction) {
        let _ = self.cmd_tx.send(act);
    }
    /// Instant (< 5 ms), click-free in-place pause/resume without tearing down the audio pipeline.
    pub fn set_paused(&self, paused: bool) {
        self.paused_flag.store(paused, Ordering::Release);
        if let Ok(mut m) = self.meter.lock() {
            m.paused = paused;
        }
        let _ = self.cmd_tx.send(if paused {
            BgAction::Pause
        } else {
            BgAction::Play
        });
    }
    /// Marks this stream as a dying crossfade fade-out tail so it NEVER calls
    /// `auto_advance`, `on_track_live`, or `on_pause_changed`, and never chains another track.
    pub fn detach_as_tail(&self) {
        self.is_tail.store(true, Ordering::Release);
    }
    pub fn is_paused(&self) -> bool {
        self.paused_flag.load(Ordering::Acquire)
            || self.meter.lock().map(|m| m.paused).unwrap_or(false)
    }
    pub fn play(path: PathBuf, at: f64, bits: u16, mut opts: Options) -> Self {
        let mix = Arc::new(std::sync::atomic::AtomicU32::new(1f32.to_bits()));
        opts.mix = Some(mix.clone());
        let dsp = Arc::new(LiveDsp::new(crate::dsp::LiveConfig {
            direct: !opts.equalize || opts.exclusive,
            bands: opts.bands,
            fx: opts.fx,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let is_tail = Arc::new(AtomicBool::new(false));
        let paused_flag = Arc::new(AtomicBool::new(false));
        let meter = Arc::new(Mutex::new(Meter {
            seconds: at,
            track_id: Some(opts.track_id),
            ..Default::default()
        }));
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (s, tl, pf, m, d) = (
            stop.clone(),
            is_tail.clone(),
            paused_flag.clone(),
            meter.clone(),
            dsp.clone(),
        );
        let job = thread::spawn(move || {
            if let Err(msg) = run(path, at, bits, opts, &s, &tl, &pf, &m, &d, &cmd_rx) {
                m.lock().unwrap().error = Some(msg);
            }
        });
        Self {
            stop,
            is_tail,
            paused_flag,
            meter,
            job: Some(job),
            mix,
            dsp,
            cmd_tx,
        }
    }
}

// Time the envelope from delivered samples, independent of UI refresh.
fn fade_in(elapsed: u64, total: u64) -> f32 {
    let t = elapsed.min(total) as f64 / total.max(1) as f64;
    (t * t * (3. - 2. * t)) as f32
}

#[test]
fn fade_starts_silent_and_finishes_at_unity() {
    for hz in [44100, 48000, 192000] {
        for duration in [2, 4, 6] {
            let n = hz * duration;
            assert_eq!(fade_in(0, n), 0.);
            assert_eq!(fade_in(n / 2, n), 0.5);
            assert_eq!(fade_in(n, n), 1.);
            assert_eq!(fade_in(n + 1, n), 1.);
            let mut prev = 0.;
            for i in (0..n).step_by(17) {
                let value = fade_in(i, n);
                assert!(value >= prev && (0.0..=1.0).contains(&value));
                prev = value;
            }
        }
    }
}

struct Shared {
    _stream: cpal::Stream,
    queue: Arc<Mutex<VecDeque<Vec<f32>>>>,
    count: Arc<AtomicU64>,
    failed: Arc<AtomicBool>,
    rate: u32,
    #[cfg(windows)]
    device_name: Option<String>,
}

impl Shared {
    fn resolve_device(device_name: &str) -> Result<cpal::Device, String> {
        let host = cpal::default_host();
        if device_name.is_empty() {
            host.default_output_device()
        } else {
            host.output_devices()
                .map_err(|e| e.to_string())?
                .find(|d| d.name().ok().as_deref() == Some(device_name))
                .or_else(|| host.default_output_device())
        }
        .ok_or_else(|| "Audio output unavailable. Choose another device.".into())
    }

    /// Probes the highest exact integer-divisor Near-DSD rate (`352.8 / 176.4 / 88.2 kHz`)
    /// supported directly by the shared output endpoint.
    fn best_near_dsd_rate(device_name: &str) -> u32 {
        let Ok(dev) = Self::resolve_device(device_name) else {
            return dsd::PCM;
        };
        let Ok(configs) = dev.supported_output_configs() else {
            return dsd::PCM;
        };
        let ranges: Vec<(u32, u32)> = configs
            .filter(|c| c.channels() >= 2)
            .map(|c| (c.min_sample_rate().0, c.max_sample_rate().0))
            .collect();
        for &candidate in &NEAR_DSD_RATES {
            if ranges.iter().any(|&(lo, hi)| lo <= candidate && candidate <= hi) {
                return candidate;
            }
        }
        dsd::PCM
    }

    fn open(
        rate: u32,
        strict: bool,
        bits: u16,
        opts: &Options,
        paused: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let dev = Self::resolve_device(&opts.device)?;
        #[cfg(windows)]
        let opened_name = dev.name().ok();
        let volume = opts
            .volume
            .clone()
            .unwrap_or_else(|| Arc::new(std::sync::atomic::AtomicU8::new(120)));
        let default = dev.default_output_config().map_err(|e| e.to_string())?;
        let exact = dev
            .supported_output_configs()
            .map_err(|e| e.to_string())?
            .filter(|cfg| {
                cfg.channels() == 2
                    && cfg.min_sample_rate().0 <= rate
                    && rate <= cfg.max_sample_rate().0
            })
            .max_by_key(|cfg| match cfg.sample_format() {
                SampleFormat::F32 => 4,
                SampleFormat::I32 => 3,
                SampleFormat::I16 => 2,
                _ => 0,
            })
            .map(|cfg| cfg.with_sample_rate(SampleRate(rate)));
        let config = exact.unwrap_or(default);
        if strict
            && (config.sample_rate().0 != rate
                || config.channels() < 2
                || (bits > 16 && config.sample_format() == SampleFormat::I16))
        {
            return Err(
                "Output format mismatch. Choose another device or disable strict matching.".into(),
            );
        }
        let conf = config.config();
        #[allow(unused_mut)]
        let mut shared = match config.sample_format() {
            SampleFormat::F32 => Self::build::<f32>(
                &dev,
                &conf,
                volume,
                opts.mix.clone(),
                opts.fade_from.clone(),
                paused,
            ),
            SampleFormat::I32 => Self::build::<i32>(
                &dev,
                &conf,
                volume,
                opts.mix.clone(),
                opts.fade_from.clone(),
                paused,
            ),
            SampleFormat::I16 => Self::build::<i16>(
                &dev,
                &conf,
                volume,
                opts.mix.clone(),
                opts.fade_from.clone(),
                paused,
            ),
            _ => Err("Unsupported output sample format".into()),
        }?;
        #[cfg(windows)]
        {
            shared.device_name = opened_name;
        }
        Ok(shared)
    }

    fn build<T: SizedSample + FromSample<f32>>(
        device: &cpal::Device,
        cfg: &StreamConfig,
        volume: Arc<std::sync::atomic::AtomicU8>,
        mix: Option<Arc<std::sync::atomic::AtomicU32>>,
        fade_from: Option<(Arc<std::sync::atomic::AtomicU32>, f64)>,
        paused: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let queue = Arc::new(Mutex::new(VecDeque::<Vec<f32>>::new()));
        let count = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let (q, c, error) = (queue.clone(), count.clone(), failed.clone());
        let mut current = Vec::<f32>::new();
        let mut pos = 0;
        let stride = cfg.channels as usize;
        let target_level = move || {
            level(volume.load(Ordering::Relaxed))
                * mix
                    .as_ref()
                    .map_or(1., |g| f32::from_bits(g.load(Ordering::Relaxed)))
        };
        let mut gain = target_level();
        // Always start from 0.0 for a pop-free 6 ms anti-click ramp on stream open / route hot-swap.
        let mut pause_env = 0.0f32;
        let pause_slew = (1. / (0.006 * cfg.sample_rate.0 as f32)).min(1.);
        let mut fade = fade_from
            .map(|(out, seconds)| (out, (seconds * cfg.sample_rate.0 as f64).max(1.) as u64));
        let mut elapsed = 0u64;
        let slew = (1. / (0.008 * cfg.sample_rate.0 as f32)).min(1.);
        let stream = device
            .build_output_stream(
                cfg,
                move |buf: &mut [T], _| {
                    buf.fill(T::from_sample(0.0));
                    let want_paused = paused.load(Ordering::Acquire);
                    if want_paused && pause_env <= 0.0001 {
                        pause_env = 0.0;
                        return;
                    }
                    let target = target_level();
                    let p_target = if want_paused { 0.0f32 } else { 1.0f32 };
                    let mut frames = 0;
                    for frame in buf.chunks_exact_mut(stride) {
                        pause_env += (p_target - pause_env).clamp(-pause_slew, pause_slew);
                        if want_paused && pause_env <= 0.0001 {
                            pause_env = 0.0;
                            break;
                        }
                        if pos >= current.len() {
                            let Some(next) =
                                q.try_lock().ok().and_then(|mut blocks| blocks.pop_front())
                            else {
                                break;
                            };
                            current = next;
                            pos = 0;
                        }
                        gain += (target - gain).clamp(-slew, slew);
                        let eff_gain = if let Some((_, total)) = &fade {
                            let factor = fade_in(elapsed, *total);
                            elapsed += 1;
                            gain * factor * pause_env
                        } else {
                            gain * pause_env
                        };
                        if stride == 1 {
                            frame[0] =
                                T::from_sample((current[pos] + current[pos + 1]) * 0.5 * eff_gain);
                        } else {
                            frame[0] = T::from_sample(current[pos] * eff_gain);
                            frame[1] = T::from_sample(current[pos + 1] * eff_gain);
                        }
                        pos += 2;
                        frames += 1;
                    }
                    if let Some((old, total)) = &fade {
                        old.store((1. - fade_in(elapsed, *total)).to_bits(), Ordering::Relaxed);
                        if elapsed >= *total {
                            fade = None;
                        }
                    }
                    c.fetch_add(frames, Ordering::Relaxed);
                },
                move |_| error.store(true, Ordering::Relaxed),
                None,
            )
            .map_err(|e| e.to_string())?;

        Ok(Self {
            _stream: stream,
            queue,
            count,
            failed,
            rate: cfg.sample_rate.0,
            #[cfg(windows)]
            device_name: None,
        })
    }
}

enum Output {
    Shared(Shared),
    #[cfg(windows)]
    Exclusive(crate::exclusive::Output),
    #[cfg(windows)]
    AsioPcm(crate::asio::Output),
}

impl Output {
    fn position(&self) -> Result<u64, String> {
        match self {
            Self::Shared(x) if x.failed.load(Ordering::Relaxed) => {
                Err("Output device disconnected".into())
            }
            Self::Shared(x) => Ok(x.count.load(Ordering::Relaxed)),
            #[cfg(windows)]
            Self::Exclusive(x) => x.played(),
            #[cfg(windows)]
            Self::AsioPcm(x) => x.played(),
        }
    }
    fn send(&self, data: Vec<f32>) -> Result<(), String> {
        match self {
            Self::Shared(x) => {
                x.queue.lock().unwrap().push_back(data);
                Ok(())
            }
            #[cfg(windows)]
            Self::Exclusive(x) => x.push(&data),
            #[cfg(windows)]
            Self::AsioPcm(x) => {
                x.push_pcm_f32(&data);
                Ok(())
            }
        }
    }
    fn pause(&self) {
        match self {
            Self::Shared(x) => {
                let _ = x._stream.pause();
            }
            #[cfg(windows)]
            Self::Exclusive(x) => x.pause(),
            #[cfg(windows)]
            Self::AsioPcm(x) => x.pause(),
        }
    }
    fn resume(&self) {
        match self {
            Self::Shared(x) => {
                let _ = x._stream.play();
            }
            #[cfg(windows)]
            Self::Exclusive(x) => x.resume(),
            #[cfg(windows)]
            Self::AsioPcm(x) => x.resume(),
        }
    }
    fn flush(&self) {
        match self {
            Self::Shared(x) => {
                if let Ok(mut q) = x.queue.lock() {
                    q.clear();
                }
            }
            #[cfg(windows)]
            Self::Exclusive(x) => x.flush(),
            #[cfg(windows)]
            Self::AsioPcm(x) => x.flush(),
        }
    }
}

fn format_route_path(
    route: &str,
    output_rate: u32,
    bits: u16,
    dsd_mult: u16,
    resampled: bool,
    exclusive: bool,
    cfg: crate::dsp::LiveConfig,
) -> String {
    if bits == 1 {
        let rate_str = match output_rate {
            352_800 => "352.8 kHz DXD (Near-DSD)".to_owned(),
            176_400 => "176.4 kHz Near-DSD".to_owned(),
            88_200 => "88.2 kHz Near-DSD".to_owned(),
            r => format!("{:.1} kHz Near-DSD", r as f64 / 1000.0),
        };
        let suffix = if !exclusive && !cfg.direct && cfg.fx.any_dsp_enabled(cfg.bands) {
            " · DSP"
        } else {
            ""
        };
        return format!("DSD{dsd_mult} → {rate_str}{suffix}");
    }
    let mode = if exclusive {
        "Direct"
    } else if resampled {
        if !cfg.direct && cfg.fx.any_dsp_enabled(cfg.bands) {
            cfg.fx.active_mode_tag(false)
        } else {
            "Resampled"
        }
    } else if cfg.direct || !cfg.fx.any_dsp_enabled(cfg.bands) {
        "Direct"
    } else {
        cfg.fx.active_mode_tag(false)
    };
    format!("{route} · {output_rate} Hz · {mode}")
}

const ROUTE_RETRY_DELAYS_MS: [u64; 7] = [100, 160, 240, 340, 460, 600, 750];

fn is_recoverable_route_change(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("output device disconnected")
        || lower.contains("usb dac disconnected")
        || lower.contains("audio output unavailable")
        || lower.contains("device is no longer available")
        || lower.contains("device invalidated")
        || lower.contains("stream was disconnected")
        || lower.contains("aaudio_error_disconnected")
        || lower.contains("0x88890004") // AUDCLNT_E_DEVICE_INVALIDATED
        || lower.contains("0x8889000f") // AUDCLNT_E_ENDPOINT_CREATE_FAILED
        || lower.contains("0x88890010") // AUDCLNT_E_SERVICE_NOT_RUNNING
}

fn preserve_prefetched(
    prefetched: &mut Option<NextTrack>,
    pending_switches: &mut VecDeque<(u64, NextTrack)>,
    deferred_next: &mut Option<NextTrack>,
) {
    if prefetched.is_none() {
        if let Some((_, next)) = pending_switches.pop_front() {
            *prefetched = Some(next);
        } else if let Some(next) = deferred_next.take() {
            *prefetched = Some(next);
        }
    }
}

fn sleep_interruptible(
    stop: &AtomicBool,
    cmd_rx: &Receiver<BgAction>,
    total_ms: u64,
) -> Option<BgAction> {
    let deadline = Instant::now() + Duration::from_millis(total_ms);
    while !stop.load(Ordering::Acquire) {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return None;
        }
        match cmd_rx.recv_timeout(rem.min(Duration::from_millis(25))) {
            Ok(BgAction::Wake) => {}
            Ok(act) => return Some(act),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
        }
    }
    None
}

fn run(
    path: PathBuf,
    mut at: f64,
    bits: u16,
    mut opts: Options,
    stop: &AtomicBool,
    is_tail: &AtomicBool,
    paused_flag: &Arc<AtomicBool>,
    meter: &Mutex<Meter>,
    live_dsp: &LiveDsp,
    cmd_rx: &Receiver<BgAction>,
) -> Result<(), String> {
    let mut live_track = NextTrack {
        id: opts.track_id,
        path,
        bits,
    };
    let mut prefetched: Option<NextTrack> = None;
    let mut notify_live = false;
    let mut route_retries = 0usize;
    let mut start_paused = paused_flag.load(Ordering::Acquire);

    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        opts.track_id = live_track.id;
        if notify_live {
            if is_tail.load(Ordering::Acquire) {
                return Ok(());
            }
            if let Ok(mut m) = meter.lock() {
                m.track_id = Some(live_track.id);
                m.seconds = at;
                m.paused = false;
            }
            paused_flag.store(false, Ordering::Release);
            start_paused = false;
            if let Some(cb) = &opts.on_track_live {
                cb(live_track.id);
            }
        }
        let attempt_started = Instant::now();
        match run_single(
            &mut live_track,
            at,
            &mut prefetched,
            start_paused,
            &opts,
            stop,
            is_tail,
            paused_flag,
            meter,
            live_dsp,
            cmd_rx,
        ) {
            Ok(Some((next, seek_sec))) if !is_tail.load(Ordering::Acquire) => {
                let same_track = next.id == live_track.id && seek_sec > 0.0;
                live_track = next;
                at = seek_sec;
                opts.track_id = live_track.id;
                opts.fade_from = None;
                notify_live = !same_track;
                route_retries = 0;
                start_paused = false;
            }
            Ok(_) => return Ok(()),
            Err(msg) => {
                if stop.load(Ordering::Acquire) || is_tail.load(Ordering::Acquire) {
                    return Ok(());
                }
                if is_recoverable_route_change(&msg) {
                    if attempt_started.elapsed() >= Duration::from_millis(1500) {
                        route_retries = 0;
                    }
                    if route_retries < ROUTE_RETRY_DELAYS_MS.len() {
                        let wait_ms = ROUTE_RETRY_DELAYS_MS[route_retries];
                        route_retries += 1;
                        at = meter.lock().map(|m| m.seconds).unwrap_or(at);
                        opts.fade_from = None;
                        notify_live = false;
                        if let Some(act) = sleep_interruptible(stop, cmd_rx, wait_ms) {
                            match act {
                                BgAction::Jump(next, seek_sec) => {
                                    live_track = next;
                                    at = seek_sec;
                                    prefetched = None;
                                    paused_flag.store(false, Ordering::Release);
                                    if let Ok(mut m) = meter.lock() {
                                        m.paused = false;
                                    }
                                    notify_live = true;
                                    route_retries = 0;
                                }
                                BgAction::Pause => {
                                    paused_flag.store(true, Ordering::Release);
                                    if let Ok(mut m) = meter.lock() {
                                        m.paused = true;
                                    }
                                    if let Some(cb) = &opts.on_pause_changed {
                                        cb(true, at);
                                    }
                                }
                                BgAction::Play => {
                                    paused_flag.store(false, Ordering::Release);
                                    if let Ok(mut m) = meter.lock() {
                                        m.paused = false;
                                    }
                                    if let Some(cb) = &opts.on_pause_changed {
                                        cb(false, at);
                                    }
                                }
                                BgAction::Toggle => {
                                    let now_paused = !paused_flag.load(Ordering::Acquire);
                                    paused_flag.store(now_paused, Ordering::Release);
                                    if let Ok(mut m) = meter.lock() {
                                        m.paused = now_paused;
                                    }
                                    if let Some(cb) = &opts.on_pause_changed {
                                        cb(now_paused, at);
                                    }
                                }
                                BgAction::Wake => {}
                            }
                        }
                        // Preserve playing state across Bluetooth / 3.5mm / USB DAC route changes:
                        // never pause an actively playing song!
                        start_paused = paused_flag.load(Ordering::Acquire);
                        continue;
                    }
                }
                return Err(msg);
            }
        }
    }
}

/// Hardware transport for true zero-conversion 1-bit Native DSD.
enum NativeDsdOut {
    #[cfg(windows)]
    WasapiDop {
        out: crate::exclusive::Output,
        dop_rate: u32,
        channels: usize,
    },
    #[cfg(windows)]
    Asio {
        out: crate::asio::Output,
        dsd_rate: u32,
        dop_rate: u32,
    },
    #[cfg(target_os = "android")]
    AndroidBitPerfectDop {
        container_bytes: usize,
        dop_rate: u32,
        channels: usize,
    },
}

#[cfg(target_os = "android")]
impl Drop for NativeDsdOut {
    fn drop(&mut self) {
        if matches!(self, Self::AndroidBitPerfectDop { .. }) {
            crate::android_bt::close_bitperfect_dop();
        }
    }
}

impl NativeDsdOut {
    fn try_open(h: dsd::Header, opts: &Options) -> Option<Self> {
        let unity = opts
            .volume
            .as_ref()
            .map_or(true, |v| v.load(Ordering::Relaxed) == 120);
        let dsp_off = !opts.equalize || opts.exclusive;
        let can_native = unity && dsp_off && !opts.iem_limited;
        if !can_native {
            return None;
        }
        let ch = h.channels() as u16;
        #[cfg(windows)]
        {
            // Tier 1: Windows ASIO Native 1-bit DSD64–DSD512 -> ASIO DoP v1.1
            if let Some(drv) = crate::asio::find_driver(&opts.device) {
                if let Ok(out) = crate::asio::Output::open(
                    &drv,
                    crate::asio::OpenRequest::NativeDsd { dsd_rate: h.rate() },
                ) {
                    return Some(Self::Asio {
                        out,
                        dsd_rate: h.rate(),
                        dop_rate: h.dop_pcm_rate(),
                    });
                }
                if matches!(h.dop_pcm_rate(), 176_400 | 352_800 | 705_600) {
                    if let Ok(out) = crate::asio::Output::open(
                        &drv,
                        crate::asio::OpenRequest::Dop {
                            dop_rate: h.dop_pcm_rate(),
                        },
                    ) {
                        return Some(Self::Asio {
                            out,
                            dsd_rate: h.rate(),
                            dop_rate: h.dop_pcm_rate(),
                        });
                    }
                }
                return None;
            }
            // Tier 2: Windows WASAPI Exclusive DoP v1.1 (bit-exact DSD64/128/256)
            if matches!(h.dop_pcm_rate(), 176_400 | 352_800 | 705_600) {
                if let Ok(out) =
                    crate::exclusive::Output::open_dop(h.dop_pcm_rate(), ch, &opts.device)
                {
                    return Some(Self::WasapiDop {
                        out,
                        dop_rate: h.dop_pcm_rate(),
                        channels: ch as usize,
                    });
                }
            }
        }
        #[cfg(target_os = "android")]
        {
            // Tier 2 (Android 14+): Bit-Perfect USB DAC DoP v1.1
            if matches!(h.dop_pcm_rate(), 176_400 | 352_800 | 705_600) {
                let container = crate::android_bt::open_bitperfect_dop(h.dop_pcm_rate(), ch);
                if container == 3 || container == 4 {
                    return Some(Self::AndroidBitPerfectDop {
                        container_bytes: container,
                        dop_rate: h.dop_pcm_rate(),
                        channels: ch as usize,
                    });
                }
            }
        }
        let _ = ch;
        None
    }

    /// Probes the highest real-time Native 1-bit DSD rate supported by an attached DSD DAC
    /// for PCM -> Native DSD Remastering (`DSD256 -> DSD128 -> DSD64` on Windows, `DSD128 -> DSD64` on Android).
    fn try_open_remaster(opts: &Options) -> Option<(Self, crate::dsd_mod::DsdRate)> {
        use crate::dsd_mod::DsdRate;
        let unity = opts
            .volume
            .as_ref()
            .map_or(true, |v| v.load(Ordering::Relaxed) == 120);
        if !unity || opts.iem_limited {
            return None;
        }
        #[cfg(windows)]
        {
            if let Some(drv) = crate::asio::find_driver(&opts.device) {
                for rate in [DsdRate::Dsd256, DsdRate::Dsd128, DsdRate::Dsd64] {
                    if let Ok(out) = crate::asio::Output::open(
                        &drv,
                        crate::asio::OpenRequest::NativeDsd {
                            dsd_rate: rate.bit_rate_44k(),
                        },
                    ) {
                        return Some((
                            Self::Asio {
                                out,
                                dsd_rate: rate.bit_rate_44k(),
                                dop_rate: rate.dop_rate_44k(),
                            },
                            rate,
                        ));
                    }
                    if let Ok(out) = crate::asio::Output::open(
                        &drv,
                        crate::asio::OpenRequest::Dop {
                            dop_rate: rate.dop_rate_44k(),
                        },
                    ) {
                        return Some((
                            Self::Asio {
                                out,
                                dsd_rate: rate.bit_rate_44k(),
                                dop_rate: rate.dop_rate_44k(),
                            },
                            rate,
                        ));
                    }
                }
                return None;
            }
            for rate in [DsdRate::Dsd256, DsdRate::Dsd128, DsdRate::Dsd64] {
                if let Ok(out) =
                    crate::exclusive::Output::open_dop(rate.dop_rate_44k(), 2, &opts.device)
                {
                    return Some((
                        Self::WasapiDop {
                            out,
                            dop_rate: rate.dop_rate_44k(),
                            channels: 2,
                        },
                        rate,
                    ));
                }
            }
        }
        #[cfg(target_os = "android")]
        {
            for rate in [DsdRate::Dsd128, DsdRate::Dsd64] {
                let container = crate::android_bt::open_bitperfect_dop(rate.dop_rate_44k(), 2);
                if container == 3 || container == 4 {
                    return Some((
                        Self::AndroidBitPerfectDop {
                            container_bytes: container,
                            dop_rate: rate.dop_rate_44k(),
                            channels: 2,
                        },
                        rate,
                    ));
                }
            }
        }
        None
    }

    fn remaster_route_label(&self, rate: crate::dsd_mod::DsdRate) -> String {
        let lbl = rate.label();
        match self {
            #[cfg(windows)]
            Self::WasapiDop { dop_rate, .. } => format!(
                "PCM → Native {lbl} · DoP · {:.1} kHz",
                *dop_rate as f64 / 1000.0
            ),
            #[cfg(windows)]
            Self::Asio { out, dsd_rate, dop_rate } => match out.mode() {
                crate::asio::Mode::NativeDsd { .. } => format!(
                    "PCM → Native {lbl} · ASIO · {:.2} MHz (1-bit)",
                    *dsd_rate as f64 / 1_000_000.0
                ),
                _ => format!(
                    "PCM → Native {lbl} · ASIO DoP · {:.1} kHz",
                    *dop_rate as f64 / 1000.0
                ),
            },
            #[cfg(target_os = "android")]
            Self::AndroidBitPerfectDop { dop_rate, .. } => format!(
                "PCM → Native {lbl} · DoP · {:.1} kHz USB",
                *dop_rate as f64 / 1000.0
            ),
        }
    }

    fn send_silence_ms(&self, dsd_rate: u32, dop_rate: u32, ms: u32, marker_toggle: &mut bool) -> Result<u64, String> {
        let _ = dsd_rate;
        let pre_frames = ((dop_rate as u64 * ms as u64) / 1000).max(1) as usize;
        match self {
            #[cfg(windows)]
            Self::WasapiDop { out: w, channels, .. } => {
                let sil = dsd::dop_silence_bytes(*channels, w.container_bytes(), pre_frames, marker_toggle);
                w.push_raw(&sil)?;
                Ok(pre_frames as u64)
            }
            #[cfg(windows)]
            Self::Asio { out: a, .. } => match a.mode() {
                crate::asio::Mode::NativeDsd { .. } => {
                    let bytes = (((dsd_rate / 8) as u64 * ms as u64) / 1000).max(1) as usize;
                    let sil = vec![0x69u8; bytes];
                    a.push_dsd_planar(&sil, &sil);
                    Ok((bytes * 8) as u64)
                }
                crate::asio::Mode::Dop { container_bytes } => {
                    let sil = dsd::dop_silence_bytes(2, container_bytes, pre_frames, marker_toggle);
                    a.push_dop_interleaved(&sil, container_bytes);
                    Ok(pre_frames as u64)
                }
                _ => Ok(0),
            },
            #[cfg(target_os = "android")]
            Self::AndroidBitPerfectDop { container_bytes, channels, .. } => {
                let sil = dsd::dop_silence_bytes(*channels, *container_bytes, pre_frames, marker_toggle);
                let _ = crate::android_bt::write_bitperfect_dop(&sil);
                Ok(pre_frames as u64)
            }
        }
    }

    fn route_label(&self, h: dsd::Header) -> String {
        let mult = h.dsd_multiple();
        match self {
            #[cfg(windows)]
            Self::WasapiDop { dop_rate, .. } => format!(
                "Native DSD{mult} · DoP · {:.1} kHz",
                *dop_rate as f64 / 1000.0
            ),
            #[cfg(windows)]
            Self::Asio { out, dsd_rate, dop_rate } => match out.mode() {
                crate::asio::Mode::NativeDsd { .. } => format!(
                    "Native DSD{mult} · ASIO · {:.2} MHz (1-bit)",
                    *dsd_rate as f64 / 1_000_000.0
                ),
                _ => format!(
                    "Native DSD{mult} · ASIO DoP · {:.1} kHz",
                    *dop_rate as f64 / 1000.0
                ),
            },
            #[cfg(target_os = "android")]
            Self::AndroidBitPerfectDop { dop_rate, .. } => format!(
                "Native DSD{mult} · DoP · {:.1} kHz USB",
                *dop_rate as f64 / 1000.0
            ),
        }
    }

    fn pause(&self) {
        match self {
            #[cfg(windows)]
            Self::WasapiDop { out, .. } => out.pause(),
            #[cfg(windows)]
            Self::Asio { out, .. } => out.pause(),
            #[cfg(target_os = "android")]
            Self::AndroidBitPerfectDop { .. } => crate::android_bt::pause_bitperfect_dop(),
        }
    }

    fn resume(&self) {
        match self {
            #[cfg(windows)]
            Self::WasapiDop { out, .. } => out.resume(),
            #[cfg(windows)]
            Self::Asio { out, .. } => out.resume(),
            #[cfg(target_os = "android")]
            Self::AndroidBitPerfectDop { .. } => crate::android_bt::resume_bitperfect_dop(),
        }
    }

    fn flush(&self) {
        match self {
            #[cfg(windows)]
            Self::WasapiDop { out, .. } => out.flush(),
            #[cfg(windows)]
            Self::Asio { out, .. } => out.flush(),
            #[cfg(target_os = "android")]
            Self::AndroidBitPerfectDop { .. } => crate::android_bt::flush_bitperfect_dop(),
        }
    }
}

/// Runs the dedicated zero-conversion 1-bit Native DSD playback loop (ASIO / DoP v1.1).
#[allow(clippy::too_many_arguments)]
fn run_native_dsd(
    live_track: &mut NextTrack,
    mut raw: RawDsd<BufReader<File>>,
    mut h: dsd::Header,
    at: f64,
    prefetched: &mut Option<NextTrack>,
    start_paused: bool,
    out: NativeDsdOut,
    opts: &Options,
    stop: &AtomicBool,
    is_tail: &AtomicBool,
    paused_flag: &Arc<AtomicBool>,
    meter: &Mutex<Meter>,
    cmd_rx: &Receiver<BgAction>,
) -> Result<Option<(NextTrack, f64)>, String> {
    if let Ok(mut m) = meter.lock() {
        m.path = out.route_label(h);
    }
    let mut marker_toggle = false;
    let mut sent_units = 0u64; // DoP frames or ASIO DSD sample bits
    #[allow(unused_mut)]
    let mut unit_rate = h.dop_pcm_rate() as f64;
    #[cfg(windows)]
    if let NativeDsdOut::Asio { out: ref ao, dsd_rate, .. } = out {
        if matches!(ao.mode(), crate::asio::Mode::NativeDsd { .. }) {
            unit_rate = dsd_rate as f64;
        }
    }

    // Pop-free 20 ms DSD 0x69 silence preamble so DAC relays lock silently
    let pre_frames = (h.dop_pcm_rate() / 50) as usize;
    match &out {
        #[cfg(windows)]
        NativeDsdOut::WasapiDop { out: w, channels, .. } => {
            let sil = dsd::dop_silence_bytes(*channels, w.container_bytes(), pre_frames, &mut marker_toggle);
            w.push_raw(&sil)?;
            sent_units += pre_frames as u64;
        }
        #[cfg(windows)]
        NativeDsdOut::Asio { out: a, .. } => match a.mode() {
            crate::asio::Mode::NativeDsd { .. } => {
                let bytes = (h.rate() / 8 / 50) as usize;
                let sil = vec![0x69u8; bytes];
                a.push_dsd_planar(&sil, &sil);
                sent_units += (bytes * 8) as u64;
            }
            crate::asio::Mode::Dop { container_bytes } => {
                let sil = dsd::dop_silence_bytes(2, container_bytes, pre_frames, &mut marker_toggle);
                a.push_dop_interleaved(&sil, container_bytes);
                sent_units += pre_frames as u64;
            }
            _ => {}
        },
        #[cfg(target_os = "android")]
        NativeDsdOut::AndroidBitPerfectDop { container_bytes, channels, .. } => {
            let sil = dsd::dop_silence_bytes(*channels, *container_bytes, pre_frames, &mut marker_toggle);
            let _ = crate::android_bt::write_bitperfect_dop(&sil);
            sent_units += pre_frames as u64;
        }
    }

    let mut track_play_base = sent_units;
    let mut track_start_sec = at;
    let mut pending_switches: VecDeque<(u64, NextTrack)> = VecDeque::new();
    let mut deferred_next: Option<NextTrack> = None;
    let mut eof = false;
    let mut bg_paused = start_paused;
    if start_paused {
        out.pause();
    }
    let mut raw_buf = Vec::new();
    #[cfg(windows)]
    let mut left_planar = vec![0u8; 8192];
    #[cfg(windows)]
    let mut right_planar = vec![0u8; 8192];

    while !stop.load(Ordering::Acquire) {
        let act_opt = if bg_paused {
            match cmd_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(a) => Some(a),
                Err(_) => None,
            }
        } else {
            cmd_rx.try_recv().ok()
        };
        if let Some(act) = act_opt {
            let cur_sec = meter.lock().map(|m| m.seconds).unwrap_or(track_start_sec);
            match act {
                BgAction::Pause if !bg_paused => {
                    out.pause();
                    bg_paused = true;
                    paused_flag.store(true, Ordering::Release);
                    if let Ok(mut m) = meter.lock() {
                        m.paused = true;
                    }
                    if let Some(cb) = &opts.on_pause_changed {
                        cb(true, cur_sec);
                    }
                }
                BgAction::Play if bg_paused => {
                    out.resume();
                    bg_paused = false;
                    paused_flag.store(false, Ordering::Release);
                    if let Ok(mut m) = meter.lock() {
                        m.paused = false;
                    }
                    if let Some(cb) = &opts.on_pause_changed {
                        cb(false, cur_sec);
                    }
                }
                BgAction::Toggle => {
                    bg_paused = !bg_paused;
                    paused_flag.store(bg_paused, Ordering::Release);
                    if bg_paused {
                        out.pause();
                    } else {
                        out.resume();
                    }
                    if let Ok(mut m) = meter.lock() {
                        m.paused = bg_paused;
                    }
                    if let Some(cb) = &opts.on_pause_changed {
                        cb(bg_paused, cur_sec);
                    }
                }
                BgAction::Jump(next, seek_sec) => {
                    out.flush();
                    paused_flag.store(false, Ordering::Release);
                    if bg_paused {
                        out.resume();
                        if let Ok(mut m) = meter.lock() {
                            m.paused = false;
                        }
                    }
                    return Ok(Some((next, seek_sec)));
                }
                BgAction::Wake | BgAction::Pause | BgAction::Play => {}
            }
        }
        if bg_paused {
            continue;
        }
        let played = match &out {
            #[cfg(windows)]
            NativeDsdOut::WasapiDop { out: w, .. } => match w.played() {
                Ok(v) => v,
                Err(e) => {
                    preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                    return Err(e);
                }
            },
            #[cfg(windows)]
            NativeDsdOut::Asio { out: a, .. } => match a.played() {
                Ok(v) => v,
                Err(e) => {
                    preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                    return Err(e);
                }
            },
            #[cfg(target_os = "android")]
            NativeDsdOut::AndroidBitPerfectDop { .. } => {
                crate::android_bt::played_bitperfect_dop()
            }
        };
        while let Some(&(boundary, _)) = pending_switches.front() {
            if played >= boundary {
                let (_, next_track) = pending_switches.pop_front().unwrap();
                if is_tail.load(Ordering::Acquire) {
                    if let Ok(mut m) = meter.lock() {
                        m.ended = true;
                    }
                    return Ok(None);
                }
                *live_track = next_track;
                track_play_base = boundary;
                track_start_sec = 0.0;
                if let Ok(mut m) = meter.lock() {
                    m.track_id = Some(live_track.id);
                }
                if let Some(cb) = &opts.on_track_live {
                    cb(live_track.id);
                }
            } else {
                break;
            }
        }
        if let Ok(mut m) = meter.lock() {
            m.seconds = track_start_sec + played.saturating_sub(track_play_base) as f64 / unit_rate;
        }
        if eof && played >= sent_units {
            if !is_tail.load(Ordering::Acquire) {
                if let Some(next) = deferred_next.take() {
                    return Ok(Some((next, 0.0)));
                }
            }
            if let Ok(mut m) = meter.lock() {
                m.ended = true;
            }
            break;
        }
        let max_ahead = (unit_rate * 0.45) as u64;
        if eof || sent_units.saturating_sub(played) > max_ahead {
            thread::sleep(Duration::from_millis(8));
            continue;
        }

        let produced_units: u64 = match &out {
            #[cfg(windows)]
            NativeDsdOut::WasapiDop { out: w, channels, .. } => {
                raw_buf.clear();
                let frames = raw
                    .read_dop_frames(*channels, w.container_bytes(), &mut raw_buf, &mut marker_toggle, 4096)
                    .map_err(|e| e.to_string())?;
                if frames > 0 {
                    if let Err(e) = w.push_raw(&raw_buf) {
                        preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                        return Err(e);
                    }
                }
                frames as u64
            }
            #[cfg(windows)]
            NativeDsdOut::Asio { out: a, .. } => match a.mode() {
                crate::asio::Mode::NativeDsd { lsb_first } => {
                    let bytes = raw
                        .read_planar_bytes(&mut left_planar, &mut right_planar, lsb_first)
                        .map_err(|e| e.to_string())?;
                    if bytes > 0 {
                        a.push_dsd_planar(&left_planar[..bytes], &right_planar[..bytes]);
                    }
                    (bytes * 8) as u64
                }
                crate::asio::Mode::Dop { container_bytes } => {
                    raw_buf.clear();
                    let frames = raw
                        .read_dop_frames(2, container_bytes, &mut raw_buf, &mut marker_toggle, 4096)
                        .map_err(|e| e.to_string())?;
                    if frames > 0 {
                        a.push_dop_interleaved(&raw_buf, container_bytes);
                    }
                    frames as u64
                }
                _ => 0,
            },
            #[cfg(target_os = "android")]
            NativeDsdOut::AndroidBitPerfectDop { container_bytes, channels, .. } => {
                raw_buf.clear();
                let frames = raw
                    .read_dop_frames(*channels, *container_bytes, &mut raw_buf, &mut marker_toggle, 4096)
                    .map_err(|e| e.to_string())?;
                if frames > 0 {
                    let written = crate::android_bt::write_bitperfect_dop(&raw_buf);
                    if written < 0 {
                        preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                        return Err("USB DAC disconnected".into());
                    }
                }
                frames as u64
            }
        };

        if produced_units == 0 {
            eof = true;
            // Gapless chain if next track is same DSD rate & channel layout (never on a dying tail!)
            if deferred_next.is_none() && !is_tail.load(Ordering::Acquire) {
                let next_opt = prefetched
                    .take()
                    .or_else(|| opts.auto_advance.as_ref().and_then(|advance| advance()));
                if let Some(next) = next_opt {
                    let mut chained = false;
                    if next.bits == 1 {
                        if let Ok(mut nf) = File::open(&next.path) {
                            if let Some(nh) = dsd::Header::parse(&mut nf) {
                                if nh.rate() == h.rate() && nh.channels() == h.channels() {
                                    let br = BufReader::with_capacity(256 * 1024, nf);
                                    if let Some(nraw) = RawDsd::open(br, nh, 0.0) {
                                        raw = nraw;
                                        h = nh;
                                        pending_switches.push_back((sent_units, next.clone()));
                                        eof = false;
                                        chained = true;
                                    }
                                }
                            }
                        }
                    }
                    if !chained {
                        deferred_next = Some(next);
                    }
                }
            }
        } else {
            sent_units += produced_units;
        }
    }
    Ok(None)
}

/// Real-time PCM -> Native 1-bit DSD64/128/256 Remastering streaming loop for DSD-capable DACs.
/// Zero software PCM reconstruction: encodes PCM directly through our 5th-order 1-bit ΔΣ modulator
/// into ASIO Native DSD or DoP v1.1 frames with 20 ms DSD 0x69 safe mute transitions.
#[allow(clippy::too_many_arguments)]
fn run_native_dsd_remaster(
    live_track: &mut NextTrack,
    at: f64,
    prefetched: &mut Option<NextTrack>,
    start_paused: bool,
    mut decoder: Stream,
    mut src_rate: u32,
    mut channels: usize,
    out: NativeDsdOut,
    target: crate::dsd_mod::DsdRate,
    opts: &Options,
    stop: &AtomicBool,
    is_tail: &AtomicBool,
    paused_flag: &Arc<AtomicBool>,
    meter: &Mutex<Meter>,
    live_dsp: &LiveDsp,
    cmd_rx: &Receiver<BgAction>,
) -> Result<Option<(NextTrack, f64)>, String> {
    let pick_44k_rate = |r: u32| -> u32 {
        if matches!(r, 44_100 | 88_200 | 176_400 | 352_800) {
            r
        } else if r >= 300_000 {
            352_800
        } else if r >= 150_000 {
            176_400
        } else if r >= 70_000 {
            88_200
        } else {
            44_100
        }
    };
    let mut mod_rate = pick_44k_rate(src_rate);
    let mut convert = if src_rate == mod_rate {
        None
    } else {
        Some(
            FftFixedInOut::<f32>::new(src_rate as usize, mod_rate as usize, 2048, 2)
                .map_err(|e| e.to_string())?,
        )
    };
    let mut enc = crate::dsd_mod::NativeDsdRemaster::new(mod_rate, target);
    if let Ok(mut m) = meter.lock() {
        m.path = out.remaster_route_label(target);
    }

    let mut marker_toggle = false;
    let dsd_rate_hz = target.bit_rate_44k();
    let dop_rate_hz = target.dop_rate_44k();
    #[allow(unused_mut)]
    let mut unit_rate = dop_rate_hz as f64;
    #[cfg(windows)]
    if let NativeDsdOut::Asio { out: ref ao, dsd_rate, .. } = out {
        if matches!(ao.mode(), crate::asio::Mode::NativeDsd { .. }) {
            unit_rate = dsd_rate as f64;
        }
    }

    // Pop-free 20 ms DSD 0x69 safe silence preamble before first modulated bit
    let mut sent_units = out.send_silence_ms(dsd_rate_hz, dop_rate_hz, 20, &mut marker_toggle)?;
    let mut track_play_base = sent_units;
    let mut track_start_sec = at;
    let mut pending_switches: VecDeque<(u64, NextTrack)> = VecDeque::new();
    let mut deferred_next: Option<NextTrack> = None;
    let mut eof = false;
    let mut bg_paused = start_paused;
    if start_paused {
        out.pause();
    }
    let mut pending = [VecDeque::new(), VecDeque::new()];
    let mut delay = convert.as_ref().map_or(0, |r| r.output_delay());
    let mut source_frames = 0u64;
    let mut mod_sent_frames = 0u64;
    let mut left_dsd = Vec::<u8>::with_capacity(65_536);
    let mut right_dsd = Vec::<u8>::with_capacity(65_536);
    let mut raw_buf = Vec::<u8>::with_capacity(65_536);
    let mut last_rev = live_dsp.rev();

    while !stop.load(Ordering::Acquire) {
        let act_opt = if bg_paused {
            match cmd_rx.recv_timeout(Duration::from_millis(200)) {
                Ok(a) => Some(a),
                Err(_) => None,
            }
        } else {
            cmd_rx.try_recv().ok()
        };
        if let Some(act) = act_opt {
            let cur_sec = meter.lock().map(|m| m.seconds).unwrap_or(track_start_sec);
            match act {
                BgAction::Pause if !bg_paused => {
                    out.pause();
                    bg_paused = true;
                    paused_flag.store(true, Ordering::Release);
                    if let Ok(mut m) = meter.lock() {
                        m.paused = true;
                    }
                    if let Some(cb) = &opts.on_pause_changed {
                        cb(true, cur_sec);
                    }
                }
                BgAction::Play if bg_paused => {
                    out.resume();
                    bg_paused = false;
                    paused_flag.store(false, Ordering::Release);
                    if let Ok(mut m) = meter.lock() {
                        m.paused = false;
                    }
                    if let Some(cb) = &opts.on_pause_changed {
                        cb(false, cur_sec);
                    }
                }
                BgAction::Toggle => {
                    bg_paused = !bg_paused;
                    paused_flag.store(bg_paused, Ordering::Release);
                    if bg_paused {
                        out.pause();
                    } else {
                        out.resume();
                    }
                    if let Ok(mut m) = meter.lock() {
                        m.paused = bg_paused;
                    }
                    if let Some(cb) = &opts.on_pause_changed {
                        cb(bg_paused, cur_sec);
                    }
                }
                BgAction::Jump(next, seek_sec) => {
                    out.flush();
                    paused_flag.store(false, Ordering::Release);
                    if bg_paused {
                        out.resume();
                        if let Ok(mut m) = meter.lock() {
                            m.paused = false;
                        }
                    }
                    return Ok(Some((next, seek_sec)));
                }
                BgAction::Wake | BgAction::Pause | BgAction::Play => {}
            }
        }
        if bg_paused {
            continue;
        }
        // Watch live DSP toggle: if user turns DSD Remastering OFF mid-song, emit 20 ms 0x69 safe mute
        // and hand seamlessly back to PCM at exact current playback position.
        let rev = live_dsp.rev();
        if rev != last_rev {
            last_rev = rev;
            let snap = live_dsp.snapshot();
            if snap.direct || !snap.fx.dsd_remastering {
                let _ = out.send_silence_ms(dsd_rate_hz, dop_rate_hz, 20, &mut marker_toggle);
                preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                let cur_sec = meter.lock().map(|m| m.seconds).unwrap_or(track_start_sec);
                return Ok(Some((live_track.clone(), cur_sec)));
            }
        }

        let played = match &out {
            #[cfg(windows)]
            NativeDsdOut::WasapiDop { out: w, .. } => match w.played() {
                Ok(v) => v,
                Err(e) => {
                    preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                    return Err(e);
                }
            },
            #[cfg(windows)]
            NativeDsdOut::Asio { out: a, .. } => match a.played() {
                Ok(v) => v,
                Err(e) => {
                    preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                    return Err(e);
                }
            },
            #[cfg(target_os = "android")]
            NativeDsdOut::AndroidBitPerfectDop { .. } => {
                crate::android_bt::played_bitperfect_dop()
            }
        };
        while let Some(&(boundary, _)) = pending_switches.front() {
            if played >= boundary {
                let (_, next_track) = pending_switches.pop_front().unwrap();
                if is_tail.load(Ordering::Acquire) {
                    if let Ok(mut m) = meter.lock() {
                        m.ended = true;
                    }
                    return Ok(None);
                }
                *live_track = next_track;
                track_play_base = boundary;
                track_start_sec = 0.0;
                if let Ok(mut m) = meter.lock() {
                    m.track_id = Some(live_track.id);
                }
                if let Some(cb) = &opts.on_track_live {
                    cb(live_track.id);
                }
            } else {
                break;
            }
        }
        if let Ok(mut m) = meter.lock() {
            m.seconds = track_start_sec + played.saturating_sub(track_play_base) as f64 / unit_rate;
        }
        if eof && played >= sent_units {
            let _ = out.send_silence_ms(dsd_rate_hz, dop_rate_hz, 20, &mut marker_toggle);
            if !is_tail.load(Ordering::Acquire) {
                if let Some(next) = deferred_next.take() {
                    return Ok(Some((next, 0.0)));
                }
            }
            if let Ok(mut m) = meter.lock() {
                m.ended = true;
            }
            break;
        }
        let max_ahead = (unit_rate * 0.45) as u64;
        if eof || sent_units.saturating_sub(played) > max_ahead {
            thread::sleep(Duration::from_millis(8));
            continue;
        }

        let mut samples = vec![];
        decoder.decode(&mut samples)?;
        eof = samples.is_empty();
        source_frames += (samples.len() / channels) as u64;
        if channels == 1 {
            samples = samples.into_iter().flat_map(|v| [v, v]).collect();
        }
        if let Some(resampler) = &mut convert {
            for frame in samples.chunks_exact(2) {
                pending[0].push_back(frame[0]);
                pending[1].push_back(frame[1]);
            }
            let total = (source_frames * mod_rate as u64 / src_rate as u64) as usize;
            let mut converted = vec![];
            while pending[0].len() >= resampler.input_frames_next()
                || (eof && (mod_sent_frames as usize + converted.len() / 2) < total)
            {
                let n = resampler.input_frames_next();
                let data: Vec<Vec<f32>> = pending
                    .iter_mut()
                    .map(|p| {
                        let mut input: Vec<_> = p.drain(..n.min(p.len())).collect();
                        input.resize(n, 0.0);
                        input
                    })
                    .collect();
                let res = resampler.process(&data, None).map_err(|e| e.to_string())?;
                for (&l, &r) in res[0].iter().zip(&res[1]) {
                    if delay > 0 {
                        delay -= 1;
                        continue;
                    }
                    if eof && mod_sent_frames as usize + converted.len() / 2 >= total {
                        break;
                    }
                    converted.extend([l, r]);
                }
            }
            samples = converted;
        }
        if !samples.is_empty() {
            mod_sent_frames += (samples.len() / 2) as u64;
            enc.encode_stereo_bytes(&samples, &mut left_dsd, &mut right_dsd);
            let produced_units: u64 = match &out {
                #[cfg(windows)]
                NativeDsdOut::WasapiDop { out: w, .. } => {
                    let frames = crate::dsd_mod::pack_planar_to_dop(
                        &left_dsd,
                        &right_dsd,
                        w.container_bytes(),
                        &mut marker_toggle,
                        &mut raw_buf,
                    );
                    if frames > 0 {
                        if let Err(e) = w.push_raw(&raw_buf) {
                            preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                            return Err(e);
                        }
                    }
                    frames as u64
                }
                #[cfg(windows)]
                NativeDsdOut::Asio { out: a, .. } => match a.mode() {
                    crate::asio::Mode::NativeDsd { lsb_first } => {
                        if lsb_first {
                            for b in &mut left_dsd {
                                *b = b.reverse_bits();
                            }
                            for b in &mut right_dsd {
                                *b = b.reverse_bits();
                            }
                        }
                        a.push_dsd_planar(&left_dsd, &right_dsd);
                        (left_dsd.len() * 8) as u64
                    }
                    crate::asio::Mode::Dop { container_bytes } => {
                        let frames = crate::dsd_mod::pack_planar_to_dop(
                            &left_dsd,
                            &right_dsd,
                            container_bytes,
                            &mut marker_toggle,
                            &mut raw_buf,
                        );
                        if frames > 0 {
                            a.push_dop_interleaved(&raw_buf, container_bytes);
                        }
                        frames as u64
                    }
                    _ => 0,
                },
                #[cfg(target_os = "android")]
                NativeDsdOut::AndroidBitPerfectDop { container_bytes, .. } => {
                    let frames = crate::dsd_mod::pack_planar_to_dop(
                        &left_dsd,
                        &right_dsd,
                        *container_bytes,
                        &mut marker_toggle,
                        &mut raw_buf,
                    );
                    if frames > 0 {
                        let written = crate::android_bt::write_bitperfect_dop(&raw_buf);
                        if written < 0 {
                            preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                            return Err("USB DAC disconnected".into());
                        }
                    }
                    frames as u64
                }
            };
            sent_units += produced_units;
        }
        // Gapless chain to next PCM track on the exact same live DSD clock
        if eof && deferred_next.is_none() && !is_tail.load(Ordering::Acquire) {
            let next_opt = prefetched
                .take()
                .or_else(|| opts.auto_advance.as_ref().and_then(|advance| advance()));
            if let Some(next) = next_opt {
                if next.bits == 1 {
                    deferred_next = Some(next);
                } else if let Ok(nf) = File::open(&next.path) {
                    if let Ok((next_dec, next_info)) = Stream::new(nf, 0.0) {
                        let next_rate =
                            next_info["pcm"].as_u64().unwrap_or(src_rate as u64) as u32;
                        let next_ch = next_info["channels"].as_u64().unwrap_or(2) as usize;
                        let next_mod = pick_44k_rate(next_rate);
                        decoder = next_dec;
                        src_rate = next_rate;
                        channels = next_ch;
                        source_frames = 0;
                        mod_sent_frames = 0;
                        pending[0].clear();
                        pending[1].clear();
                        if next_mod != mod_rate {
                            mod_rate = next_mod;
                            enc = crate::dsd_mod::NativeDsdRemaster::new(mod_rate, target);
                        }
                        convert = if src_rate == mod_rate {
                            None
                        } else {
                            FftFixedInOut::<f32>::new(
                                src_rate as usize,
                                mod_rate as usize,
                                2048,
                                2,
                            )
                            .ok()
                        };
                        delay = convert.as_ref().map_or(0, |r| r.output_delay());
                        pending_switches.push_back((sent_units, next));
                        eof = false;
                    } else {
                        deferred_next = Some(next);
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Fast probe indicating whether a DSD-capable DAC can take Native DSD Remastering directly.
pub fn has_native_dsd_dac(opts: &Options) -> bool {
    NativeDsdOut::try_open_remaster(opts).is_some()
}

#[allow(clippy::too_many_arguments)]
fn run_single(
    live_track: &mut NextTrack,
    at: f64,
    prefetched: &mut Option<NextTrack>,
    start_paused: bool,
    opts: &Options,
    stop: &AtomicBool,
    is_tail: &AtomicBool,
    paused_flag: &Arc<AtomicBool>,
    meter: &Mutex<Meter>,
    live_dsp: &LiveDsp,
    cmd_rx: &Receiver<BgAction>,
) -> Result<Option<(NextTrack, f64)>, String> {
    let mut file = File::open(&live_track.path).map_err(|e| e.to_string())?;
    let dsd_header = dsd::Header::parse(&mut file);

    // Automatic Tier 1 & Tier 2: True Native 1-bit DSD (ASIO Native DSD / WASAPI Exclusive DoP / Android 14+ Bit-Perfect USB DoP)
    if let Some(h) = dsd_header {
        if let Some(native_out) = NativeDsdOut::try_open(h, opts) {
            let br = BufReader::with_capacity(256 * 1024, file);
            if let Some(raw) = RawDsd::open(br, h, at) {
                return run_native_dsd(
                    live_track,
                    raw,
                    h,
                    at,
                    prefetched,
                    start_paused,
                    native_out,
                    opts,
                    stop,
                    is_tail,
                    paused_flag,
                    meter,
                    cmd_rx,
                );
            }
            // Reopen file if RawDsd open failed unexpectedly
            file = File::open(&live_track.path).map_err(|e| e.to_string())?;
        }
    }

    // Automatic PCM -> Native 1-bit DSD Remastering when DSD Remastering is enabled and a DSD DAC is attached!
    let live_snap = live_dsp.snapshot();
    if dsd_header.is_none() && !live_snap.direct && live_snap.fx.dsd_remastering {
        if let Some((native_out, target_dsd)) = NativeDsdOut::try_open_remaster(opts) {
            if let Ok((dec, inf)) = Stream::new(file, at) {
                let rate = inf["pcm"].as_u64().unwrap_or(44_100) as u32;
                let ch = inf["channels"].as_u64().unwrap_or(2) as usize;
                return run_native_dsd_remaster(
                    live_track,
                    at,
                    prefetched,
                    start_paused,
                    dec,
                    rate,
                    ch,
                    native_out,
                    target_dsd,
                    opts,
                    stop,
                    is_tail,
                    paused_flag,
                    meter,
                    live_dsp,
                    cmd_rx,
                );
            }
            file = File::open(&live_track.path).map_err(|e| e.to_string())?;
        }
    }

    // Tier 3 (for DSD when hardware cannot take Native DSD): Automatic Near-DSD Multi-Rate DXD (352.8 -> 176.4 -> 88.2 kHz)
    let (mut decoder, info, mut cur_dsd_mult) = if let Some(h) = dsd_header {
        let best_pcm = if opts.exclusive {
            #[cfg(windows)]
            {
                crate::exclusive::Output::probe_best_rate(
                    &NEAR_DSD_RATES,
                    24,
                    h.channels() as u16,
                    &opts.device,
                )
                .unwrap_or(dsd::PCM)
            }
            #[cfg(not(windows))]
            {
                Shared::best_near_dsd_rate(&opts.device)
            }
        } else {
            Shared::best_near_dsd_rate(&opts.device)
        };
        let (dec, inf) = Stream::new_with_dsd_pcm(file, at, best_pcm, 6.0)?;
        (dec, inf, h.dsd_multiple())
    } else {
        let (dec, inf) = Stream::new(file, at)?;
        (dec, inf, 0u16)
    };

    let mut rate = info["pcm"].as_u64().ok_or("Invalid sample rate")? as u32;
    let mut channels = info["channels"].as_u64().unwrap_or(2) as usize;
    let mut cur_bits = live_track.bits;

    // For non-DSD >24-bit PCM sources in strict/exclusive mode, preserve strict warning
    if (opts.strict || opts.exclusive) && cur_bits > 24 {
        return Err(
            "This source requires conversion. Switch to shared output with strict matching off."
                .into(),
        );
    }
    let pcm_bits = if cur_bits == 1 { 24 } else { cur_bits };

    if opts.exclusive
        && opts
            .volume
            .as_ref()
            .is_some_and(|n| n.load(Ordering::Relaxed) != 120)
    {
        return Err("Exclusive output requires unity volume".into());
    }

    let output = {
        #[cfg(windows)]
        if let Some(drv) = crate::asio::find_driver(&opts.device) {
            Output::AsioPcm(crate::asio::Output::open(
                &drv,
                crate::asio::OpenRequest::Pcm { pcm_rate: rate },
            )?)
        } else if opts.exclusive {
            match crate::exclusive::Output::open_with_device(
                rate,
                pcm_bits,
                channels as u16,
                &opts.device,
            ) {
                Ok(ex) => Output::Exclusive(ex),
                Err(_) if cur_bits == 1 => {
                    // For DSD Near-DSD fallback, seamlessly use Shared output if exclusive rate wasn't supported
                    Output::Shared(Shared::open(rate, false, 24, opts, paused_flag.clone())?)
                }
                Err(e) => return Err(e),
            }
        } else {
            Output::Shared(Shared::open(
                rate,
                opts.strict && cur_bits != 1,
                pcm_bits,
                opts,
                paused_flag.clone(),
            )?)
        }
        #[cfg(not(windows))]
        {
            if opts.exclusive {
                return Err("Exclusive output is available on Windows".into());
            }
            Output::Shared(Shared::open(
                rate,
                opts.strict && cur_bits != 1,
                pcm_bits,
                opts,
                paused_flag.clone(),
            )?)
        }
    };

    let (output_rate, stride, route, is_exclusive_out) = match &output {
        Output::Shared(x) => (x.rate, 2, "Shared PCM", false),
        #[cfg(windows)]
        Output::Exclusive(_) => (rate, channels, "WASAPI exclusive", true),
        #[cfg(windows)]
        Output::AsioPcm(x) => (x.rate(), 2, "ASIO direct", true),
    };
    let mut convert = if rate == output_rate {
        None
    } else {
        Some(
            FftFixedInOut::<f32>::new(rate as usize, output_rate as usize, 2048, 2)
                .map_err(|e| e.to_string())?,
        )
    };
    let mut last_rev = live_dsp.rev();
    let initial_cfg = if is_exclusive_out {
        crate::dsp::LiveConfig {
            direct: true,
            ..Default::default()
        }
    } else {
        live_dsp.snapshot()
    };
    let mut fx = crate::dsp::Chain::new(rate, initial_cfg);
    let mut resampled = convert.is_some();
    meter.lock().unwrap().path = format_route_path(
        route,
        output_rate,
        cur_bits,
        cur_dsd_mult,
        resampled,
        is_exclusive_out,
        initial_cfg,
    );
    let mut sent = 0u64;
    let mut eof = false;
    let mut pending = [VecDeque::new(), VecDeque::new()];
    let mut delay = convert.as_ref().map_or(0, |r| r.output_delay());
    let mut source_frames = 0u64;
    let mut track_sent_base = 0u64;
    let mut track_play_base = 0u64;
    let mut track_start_sec = at;
    let mut pending_switches: VecDeque<(u64, NextTrack)> = VecDeque::new();
    let mut deferred_next: Option<NextTrack> = None;
    let mut prepared = false;
    let mut bg_paused = start_paused;
    let mut hw_paused = false;
    let mut pause_started: Option<Instant> = if start_paused {
        Some(Instant::now())
    } else {
        None
    };
    #[cfg(windows)]
    let mut last_route_check = Instant::now();

    while !stop.load(Ordering::Acquire) {
        let act_opt = if bg_paused {
            match cmd_rx.recv_timeout(Duration::from_millis(250)) {
                Ok(a) => Some(a),
                Err(_) => None,
            }
        } else {
            cmd_rx.try_recv().ok()
        };
        if let Some(act) = act_opt {
            let cur_sec = meter.lock().map(|m| m.seconds).unwrap_or(track_start_sec);
            match act {
                BgAction::Pause if !bg_paused => {
                    bg_paused = true;
                    paused_flag.store(true, Ordering::Release);
                    pause_started = Some(Instant::now());
                    if is_exclusive_out {
                        output.pause();
                        hw_paused = true;
                    }
                    if let Ok(mut m) = meter.lock() {
                        m.paused = true;
                    }
                    if let Some(cb) = &opts.on_pause_changed {
                        cb(true, cur_sec);
                    }
                }
                BgAction::Play if bg_paused => {
                    if hw_paused {
                        output.resume();
                        hw_paused = false;
                    }
                    paused_flag.store(false, Ordering::Release);
                    bg_paused = false;
                    pause_started = None;
                    if let Ok(mut m) = meter.lock() {
                        m.paused = false;
                    }
                    if let Some(cb) = &opts.on_pause_changed {
                        cb(false, cur_sec);
                    }
                }
                BgAction::Toggle => {
                    bg_paused = !bg_paused;
                    if bg_paused {
                        paused_flag.store(true, Ordering::Release);
                        pause_started = Some(Instant::now());
                        if is_exclusive_out {
                            output.pause();
                            hw_paused = true;
                        }
                    } else {
                        if hw_paused {
                            output.resume();
                            hw_paused = false;
                        }
                        paused_flag.store(false, Ordering::Release);
                        pause_started = None;
                    }
                    if let Ok(mut m) = meter.lock() {
                        m.paused = bg_paused;
                    }
                    if let Some(cb) = &opts.on_pause_changed {
                        cb(bg_paused, cur_sec);
                    }
                }
                BgAction::Jump(next, seek_sec) => {
                    output.flush();
                    paused_flag.store(false, Ordering::Release);
                    if hw_paused {
                        output.resume();
                    }
                    if bg_paused {
                        if let Ok(mut m) = meter.lock() {
                            m.paused = false;
                        }
                    }
                    return Ok(Some((next, seek_sec)));
                }
                BgAction::Wake | BgAction::Pause | BgAction::Play => {}
            }
        }
        if bg_paused {
            // Keep Shared audio stream warm for 15s for <5ms zero-delay instant resume;
            // sleep hardware stream cleanly after 15s idle to save battery & release OS focus.
            if !hw_paused
                && !is_exclusive_out
                && pause_started.is_some_and(|t| t.elapsed() >= Duration::from_secs(15))
            {
                output.pause();
                hw_paused = true;
            }
            continue;
        }
        if !prepared && (sent >= u64::from(output_rate) / 8 || eof) {
            match &output {
                Output::Shared(x) => {
                    if let Err(e) = x._stream.play() {
                        preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                        return Err(e.to_string());
                    }
                }
                #[cfg(windows)]
                Output::Exclusive(_) | Output::AsioPcm(_) => {}
            }
            prepared = true;
        }
        #[cfg(windows)]
        if opts.device.is_empty()
            && !is_exclusive_out
            && !is_tail.load(Ordering::Acquire)
            && last_route_check.elapsed() >= Duration::from_millis(500)
        {
            last_route_check = Instant::now();
            if let Output::Shared(ref s) = output {
                if let Some(ref opened) = s.device_name {
                    if let Some(cur) = cpal::default_host()
                        .default_output_device()
                        .and_then(|d| d.name().ok())
                    {
                        if cur != *opened {
                            preserve_prefetched(
                                prefetched,
                                &mut pending_switches,
                                &mut deferred_next,
                            );
                            return Err("Output device disconnected".into());
                        }
                    }
                }
            }
        }
        let played = match output.position() {
            Ok(v) => v,
            Err(e) => {
                preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                return Err(e);
            }
        };
        while let Some(&(boundary, _)) = pending_switches.front() {
            if played >= boundary {
                let (_, next_track) = pending_switches.pop_front().unwrap();
                if is_tail.load(Ordering::Acquire) {
                    // Dying crossfade tail reached the end of its own track: stop cleanly!
                    meter.lock().unwrap().ended = true;
                    return Ok(None);
                }
                *live_track = next_track;
                track_play_base = boundary;
                track_start_sec = 0.0;
                if let Ok(mut m) = meter.lock() {
                    m.track_id = Some(live_track.id);
                }
                if let Some(cb) = &opts.on_track_live {
                    cb(live_track.id);
                }
            } else {
                break;
            }
        }
        meter.lock().unwrap().seconds =
            track_start_sec + played.saturating_sub(track_play_base) as f64 / output_rate as f64;
        if eof && played >= sent {
            if !is_tail.load(Ordering::Acquire) {
                if let Some(next) = deferred_next.take() {
                    return Ok(Some((next, 0.0)));
                }
            }
            meter.lock().unwrap().ended = true;
            break;
        }
        if eof || sent.saturating_sub(played) > output_rate as u64 {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        let mut samples = vec![];
        decoder.decode(&mut samples)?;
        eof = samples.is_empty();
        source_frames += (samples.len() / channels) as u64;
        if channels == 1 && stride == 2 {
            samples = samples.into_iter().flat_map(|v| [v, v]).collect();
        }
        if !is_exclusive_out {
            let rev = live_dsp.rev();
            if rev != last_rev {
                last_rev = rev;
                let snap = live_dsp.snapshot();
                fx.reconfigure(snap);
                meter.lock().unwrap().path = format_route_path(
                    route,
                    output_rate,
                    cur_bits,
                    cur_dsd_mult,
                    resampled,
                    false,
                    snap,
                );
            }
            fx.process(&mut samples);
        }
        if let Some(resampler) = &mut convert {
            for frame in samples.chunks_exact(2) {
                pending[0].push_back(frame[0]);
                pending[1].push_back(frame[1]);
            }
            let total = (source_frames * output_rate as u64 / rate as u64) as usize;
            let track_sent = (sent - track_sent_base) as usize;
            let mut converted = vec![];
            while pending[0].len() >= resampler.input_frames_next()
                || (eof && (track_sent + converted.len() / 2) < total)
            {
                let n = resampler.input_frames_next();
                let data: Vec<Vec<f32>> = pending
                    .iter_mut()
                    .map(|p| {
                        let mut input: Vec<_> = p.drain(..n.min(p.len())).collect();
                        input.resize(n, 0.);
                        input
                    })
                    .collect();
                let out = resampler.process(&data, None).map_err(|e| e.to_string())?;
                for (&l, &r) in out[0].iter().zip(&out[1]) {
                    if delay > 0 {
                        delay -= 1;
                        continue;
                    }
                    if eof && track_sent + converted.len() / 2 >= total {
                        break;
                    }
                    converted.extend([l, r]);
                }
            }
            samples = converted;
        }
        if !samples.is_empty() {
            sent += (samples.len() / stride) as u64;
            if let Err(e) = output.send(samples) {
                preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                return Err(e);
            }
        }
        // Gapless same-stream next-track handoff (0 ms pause; never runs on a dying crossfade tail!)
        if eof && deferred_next.is_none() && !is_tail.load(Ordering::Acquire) {
            let next_opt = prefetched
                .take()
                .or_else(|| opts.auto_advance.as_ref().and_then(|advance| advance()));
            if let Some(next) = next_opt {
                if next.bits == 1 {
                    // Always reopen for DSD so Native DSD / DoP / DXD negotiates automatically!
                    deferred_next = Some(next);
                } else if let Ok(file) = File::open(&next.path) {
                    if let Ok((next_dec, next_info)) = Stream::new(file, 0.0) {
                        let next_rate =
                            next_info["pcm"].as_u64().unwrap_or(rate as u64) as u32;
                        let next_ch = next_info["channels"].as_u64().unwrap_or(2) as usize;
                        let can_chain = (!is_exclusive_out
                            && (cfg!(target_os = "android") || !opts.strict))
                            || (next_rate == output_rate && next_ch == channels);
                        if can_chain {
                            let prev_rate = rate;
                            decoder = next_dec;
                            rate = next_rate;
                            channels = next_ch;
                            cur_bits = next.bits;
                            cur_dsd_mult = 0;
                            source_frames = 0;
                            track_sent_base = sent;
                            pending[0].clear();
                            pending[1].clear();
                            if rate == output_rate {
                                convert = None;
                                delay = 0;
                            } else if convert.is_none() || rate != prev_rate {
                                convert = FftFixedInOut::<f32>::new(
                                    rate as usize,
                                    output_rate as usize,
                                    2048,
                                    2,
                                )
                                .ok();
                                delay = convert.as_ref().map_or(0, |r| r.output_delay());
                            }
                            resampled = convert.is_some();
                            if !is_exclusive_out && rate != prev_rate {
                                let snap = live_dsp.snapshot();
                                fx = crate::dsp::Chain::new(rate, snap);
                            }
                            let snap = live_dsp.snapshot();
                            if let Ok(mut m) = meter.lock() {
                                m.path = format_route_path(
                                    route,
                                    output_rate,
                                    cur_bits,
                                    cur_dsd_mult,
                                    resampled,
                                    is_exclusive_out,
                                    snap,
                                );
                            }
                            pending_switches.push_back((sent, next));
                            eof = false;
                        } else {
                            deferred_next = Some(next);
                        }
                    }
                }
            }
        }
    }
    Ok(None)
}

pub fn level(n: u8) -> f32 {
    if n == 0 {
        0.
    } else {
        10f32.powf((n.min(120) as f32 - 120.) / 40.)
    }
}

pub fn devices() -> Vec<String> {
    let host = cpal::default_host();
    #[allow(unused_mut)]
    let mut list: Vec<String> = host
        .output_devices()
        .into_iter()
        .flatten()
        .filter_map(|d| d.name().ok())
        .collect();
    #[cfg(windows)]
    {
        for drv in crate::asio::list_drivers() {
            let label = crate::asio::driver_label(&drv);
            if !list.contains(&label) {
                list.push(label);
            }
        }
    }
    list
}

pub fn default_device() -> String {
    cpal::default_host()
        .default_output_device()
        .and_then(|d| d.name().ok())
        .unwrap_or_else(|| "No output detected".into())
}

#[test]
fn transparent_unity() {
    assert_eq!(level(120), 1.);
    assert_eq!(level(0), 0.);
    assert!(level(90) < level(91));
}

#[test]
fn route_change_recovery_classifier() {
    for err in [
        "Output device disconnected",
        "USB DAC disconnected",
        "Audio output unavailable. Choose another device.",
        "The requested device is no longer available",
        "AAUDIO_ERROR_DISCONNECTED",
        "Exclusive output unavailable at 44100 Hz / 16 bit (0x88890004)",
    ] {
        assert!(is_recoverable_route_change(err), "expected recoverable: {err}");
    }
    for err in [
        "Output format mismatch. Choose another device or disable strict matching.",
        "Exclusive output requires unity volume",
        "No such file or directory",
    ] {
        assert!(!is_recoverable_route_change(err), "expected non-recoverable: {err}");
    }
}

#[test]
fn preserve_prefetched_keeps_earliest_queued_track_on_route_disconnect() {
    let track_b = NextTrack {
        id: 2,
        path: PathBuf::from("b.flac"),
        bits: 16,
    };
    let track_c = NextTrack {
        id: 3,
        path: PathBuf::from("c.flac"),
        bits: 24,
    };
    let mut prefetched = None;
    let mut pending = VecDeque::from([(44100, track_b.clone())]);
    let mut deferred = Some(track_c.clone());
    preserve_prefetched(&mut prefetched, &mut pending, &mut deferred);
    assert_eq!(prefetched.as_ref().map(|t| t.id), Some(2));

    let mut prefetched2 = None;
    let mut empty_pending = VecDeque::new();
    let mut deferred2 = Some(track_c);
    preserve_prefetched(&mut prefetched2, &mut empty_pending, &mut deferred2);
    assert_eq!(prefetched2.as_ref().map(|t| t.id), Some(3));
}
