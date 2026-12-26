use crate::audio_ring::{PcmRing, RenderKernel};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    BufferSize, FromSample, SampleFormat, SampleRate, SizedSample, StreamConfig,
};
use rubato::{FftFixedInOut, Resampler};
use std::{
    collections::VecDeque,
    fs::File,
    io::{BufReader, Seek, SeekFrom},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicI8, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use wm_player::{
    audio::{ReadSeek, SeekableMedia, Stream},
    dsd::{self, RawDsd, NEAR_DSD_RATES},
};

pub use crate::dsp::HZ;

static APP_BACKGROUNDED: AtomicBool = AtomicBool::new(false);

/// Updates whether the desktop window is minimized/hidden so the playback engine automatically
/// expands its lock-free PCM ring cushion from 0.60 s (foreground) to 1.50 s (background/minimized).
#[allow(dead_code)]
pub fn set_app_backgrounded(backgrounded: bool) {
    APP_BACKGROUNDED.store(backgrounded, Ordering::Relaxed);
}

fn is_app_backgrounded() -> bool {
    #[cfg(target_os = "android")]
    if crate::android_bt::ui_is_backgrounded() {
        return true;
    }
    APP_BACKGROUNDED.load(Ordering::Relaxed)
}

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

/// Thread-safe factory opening a bit-perfect seekable byte stream (used for zero-storage LAN streaming).
pub type StreamOpener =
    Arc<dyn Fn() -> Result<(Box<dyn ReadSeek>, u64), String> + Send + Sync>;

#[derive(Clone)]
pub enum AudioSource {
    File(PathBuf),
    Remote(StreamOpener),
}

impl std::fmt::Debug for AudioSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(p) => f.debug_tuple("File").field(p).finish(),
            Self::Remote(_) => f.write_str("Remote(<lan-stream>)"),
        }
    }
}

impl AudioSource {
    pub fn open(&self) -> Result<(Box<dyn ReadSeek>, u64), String> {
        match self {
            Self::File(path) => {
                let file = File::open(path).map_err(|e| e.to_string())?;
                let len = file.metadata().map(|m| m.len()).unwrap_or(0);
                Ok((Box::new(file), len))
            }
            Self::Remote(opener) => opener(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct NextTrack {
    pub id: usize,
    pub source: AudioSource,
    pub bits: u16,
}

impl NextTrack {
    pub fn file(id: usize, path: PathBuf, bits: u16) -> Self {
        Self {
            id,
            source: AudioSource::File(path),
            bits,
        }
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum BgAction {
    Pause,
    Play,
    Toggle,
    Jump(NextTrack, f64),
    SeekInPlace(f64),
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

/// Lock-free bridge driving real-time TPS-L2 cassette Cue/Review FF & REW inside the open stream.
#[derive(Default)]
struct TapeScrubControl {
    dir: AtomicI8,          // 0 = normal playback, +1 = FF Cue, -1 = REW Review
    speed_x100: AtomicU32,  // live wind multiplier * 100 (e.g. 450 = 4.5x .. 1800 = 18.0x)
    duration_ms: AtomicU64, // current track duration in milliseconds
    hit_boundary: AtomicI8, // -1 = hit 0:00 tape start, +1 = hit tape end, 0 = none
}

pub struct Player {
    stop: Arc<AtomicBool>,
    is_tail: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    exclusive_mode: bool,
    tape_scrub: Arc<TapeScrubControl>,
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
        if !paused {
            crate::ambience::playback_starting(self.exclusive_mode);
        }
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
    /// Engages or updates real-time in-stream TPS-L2 cassette Cue/Review scrubbing (`dir`: -1/0/+1)
    /// without tearing down or reopening the audio output stream.
    pub fn set_tape_scrub(&self, dir: i8, speed_x: f32, duration_sec: f64) {
        let clamped_dir = dir.clamp(-1, 1);
        self.tape_scrub
            .duration_ms
            .store((duration_sec.max(0.0) * 1000.0).round() as u64, Ordering::Relaxed);
        self.tape_scrub.speed_x100.store(
            (speed_x.clamp(2.0, 22.0) * 100.0).round() as u32,
            Ordering::Relaxed,
        );
        let prev = self.tape_scrub.dir.swap(clamped_dir, Ordering::AcqRel);
        if prev != clamped_dir {
            let _ = self.cmd_tx.send(BgAction::Wake);
        }
    }
    /// Returns `-1` if REW hit `0:00` tape leader, `+1` if FF hit end of tape, or `0` otherwise.
    pub fn take_tape_boundary(&self) -> i8 {
        self.tape_scrub.hit_boundary.swap(0, Ordering::AcqRel)
    }
    /// Seeks in-place inside the currently open decoder & audio stream without reconnecting TCP or reopening WASAPI/AAudio.
    pub fn seek_in_place(&self, seconds: f64) {
        let _ = self.cmd_tx.send(BgAction::SeekInPlace(seconds.max(0.0)));
    }
    pub fn play(path: PathBuf, at: f64, bits: u16, opts: Options) -> Self {
        Self::play_source(AudioSource::File(path), at, bits, opts)
    }
    pub fn play_source(source: AudioSource, at: f64, bits: u16, mut opts: Options) -> Self {
        let exclusive_mode = opts.exclusive || opts.device.starts_with("ASIO · ");
        let retiring = crate::ambience::playback_starting(exclusive_mode);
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
        let tape_scrub = Arc::new(TapeScrubControl::default());
        let meter = Arc::new(Mutex::new(Meter {
            seconds: at,
            track_id: Some(opts.track_id),
            ..Default::default()
        }));
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (s, tl, pf, ts, m, d) = (
            stop.clone(),
            is_tail.clone(),
            paused_flag.clone(),
            tape_scrub.clone(),
            meter.clone(),
            dsp.clone(),
        );
        let job = thread::Builder::new()
            .name("wm-audio-decode".into())
            .spawn(move || {
                if exclusive_mode {
                    if let Some(output) = retiring {
                        output.wait_for_release();
                    }
                }
                #[cfg(windows)]
                crate::win_rt::promote_decoder_thread();
                #[cfg(target_os = "android")]
                crate::android_audio::boost_audio_thread();
                if let Err(msg) = run(source, at, bits, opts, &s, &tl, &pf, &ts, &m, &d, &cmd_rx) {
                    m.lock().unwrap().error = Some(friendly_audio_error(msg));
                }
            })
            .expect("spawn audio decoder thread");
        Self {
            stop,
            is_tail,
            paused_flag,
            exclusive_mode,
            tape_scrub,
            meter,
            job: Some(job),
            mix,
            dsp,
            cmd_tx,
        }
    }
}

// Time the envelope from delivered samples, independent of UI refresh.
#[cfg(test)]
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

enum SharedBackend {
    Cpal(cpal::Stream),
    #[cfg(target_os = "android")]
    Android(crate::android_audio::AndroidAudioStream),
}

impl SharedBackend {
    fn play(&self) -> Result<(), String> {
        match self {
            Self::Cpal(s) => s.play().map_err(|e| e.to_string()),
            #[cfg(target_os = "android")]
            Self::Android(s) => s.play(),
        }
    }
    fn pause(&self) {
        match self {
            Self::Cpal(s) => {
                let _ = s.pause();
            }
            #[cfg(target_os = "android")]
            Self::Android(s) => s.pause(),
        }
    }
}

struct Shared {
    backend: SharedBackend,
    ring: Arc<PcmRing>,
    count: Arc<AtomicU64>,
    failed: Arc<AtomicBool>,
    rate: u32,
    #[cfg(windows)]
    endpoint_epoch: u64,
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
        let volume = opts
            .volume
            .clone()
            .unwrap_or_else(|| Arc::new(std::sync::atomic::AtomicU8::new(120)));

        // On Android, prefer our direct deep-buffer AAudio PowerSaving backend (AudioFlinger
        // deep-buffer media path + expanded active FIFO + lock-free PcmRing) when using default routing.
        #[cfg(target_os = "android")]
        if opts.device.is_empty() {
            if let Ok(stream) = crate::android_audio::AndroidAudioStream::open(
                rate,
                strict,
                volume.clone(),
                opts.mix.clone(),
                opts.fade_from.clone(),
                paused.clone(),
            ) {
                let ring = stream.ring.clone();
                let count = stream.count.clone();
                let failed = stream.failed.clone();
                let actual_rate = stream.rate;
                return Ok(Self {
                    backend: SharedBackend::Android(stream),
                    ring,
                    count,
                    failed,
                    rate: actual_rate,
                });
            }
        }

        #[cfg(windows)]
        let endpoint_epoch = crate::win_rt::default_endpoint_epoch();
        let dev = Self::resolve_device(&opts.device)?;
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
        let base_conf = config.config();
        // Request a generous ~100 ms OS hardware buffer in audiodg.exe / CoreAudio / PipeWire
        // instead of `BufferSize::Default` (~10 ms on Windows WASAPI Shared), falling back
        // gracefully to `Default` if a quirky driver rejects `Fixed`.
        let mut buffered_conf = base_conf.clone();
        buffered_conf.buffer_size =
            BufferSize::Fixed((base_conf.sample_rate.0 / 10).clamp(2_048, 38_400));

        let try_open = |c: &StreamConfig| match config.sample_format() {
            SampleFormat::F32 => Self::build::<f32>(
                &dev,
                c,
                volume.clone(),
                opts.mix.clone(),
                opts.fade_from.clone(),
                paused.clone(),
            ),
            SampleFormat::I32 => Self::build::<i32>(
                &dev,
                c,
                volume.clone(),
                opts.mix.clone(),
                opts.fade_from.clone(),
                paused.clone(),
            ),
            SampleFormat::I16 => Self::build::<i16>(
                &dev,
                c,
                volume.clone(),
                opts.mix.clone(),
                opts.fade_from.clone(),
                paused.clone(),
            ),
            _ => Err("Unsupported output sample format".into()),
        };

        #[allow(unused_mut)]
        let mut shared = try_open(&buffered_conf).or_else(|_| try_open(&base_conf))?;
        #[cfg(windows)]
        {
            shared.endpoint_epoch = endpoint_epoch;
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
        let ring = Arc::new(PcmRing::for_stereo_rate(cfg.sample_rate.0));
        let count = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let error = failed.clone();
        let mut kernel = RenderKernel::new(
            ring.clone(),
            count.clone(),
            cfg.sample_rate.0,
            cfg.channels as usize,
            volume,
            mix,
            fade_from,
            paused,
        );
        #[cfg(windows)]
        let mut rt_guard: Option<crate::win_rt::ProAudioGuard> = None;

        let stream = device
            .build_output_stream(
                cfg,
                move |buf: &mut [T], _| {
                    // Promote `cpal_wasapi_out` on its first callback to MMCSS "Pro Audio" +
                    // THREAD_PRIORITY_TIME_CRITICAL + EcoQoS opt-out, bypassing upstream
                    // `cpal 0.16.0`'s broken `GetCurrentThreadId()` priority call.
                    #[cfg(windows)]
                    if rt_guard.is_none() {
                        rt_guard = Some(crate::win_rt::promote_realtime_audio_thread());
                    }
                    kernel.render_into(buf, T::from_sample(0.0), T::from_sample);
                },
                move |_| error.store(true, Ordering::Relaxed),
                None,
            )
            .map_err(|e| e.to_string())?;

        Ok(Self {
            backend: SharedBackend::Cpal(stream),
            ring,
            count,
            failed,
            rate: cfg.sample_rate.0,
            #[cfg(windows)]
            endpoint_epoch: 0,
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
    fn send(&self, data: &[f32], stop: &AtomicBool, paused: &AtomicBool) -> Result<usize, String> {
        match self {
            Self::Shared(x) => {
                let mut offset = 0usize;
                while offset < data.len() {
                    if x.failed.load(Ordering::Relaxed) {
                        return Err("Output device disconnected".into());
                    }
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let wrote = x.ring.push_slice(&data[offset..]);
                    offset += wrote;
                    if wrote == 0 {
                        if paused.load(Ordering::Acquire) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(2));
                    }
                }
                Ok(offset)
            }
            #[cfg(windows)]
            Self::Exclusive(x) => {
                x.push(data)?;
                Ok(data.len())
            }
            #[cfg(windows)]
            Self::AsioPcm(x) => {
                x.push_pcm_f32(data);
                Ok(data.len())
            }
        }
    }
    fn pause(&self) {
        match self {
            Self::Shared(x) => x.backend.pause(),
            #[cfg(windows)]
            Self::Exclusive(x) => x.pause(),
            #[cfg(windows)]
            Self::AsioPcm(x) => x.pause(),
        }
    }
    fn resume(&self) {
        match self {
            Self::Shared(x) => {
                let _ = x.backend.play();
            }
            #[cfg(windows)]
            Self::Exclusive(x) => x.resume(),
            #[cfg(windows)]
            Self::AsioPcm(x) => x.resume(),
        }
    }
    fn free_frames(&self) -> usize {
        match self {
            Self::Shared(x) => x.ring.available_write() / 2,
            #[cfg(windows)]
            Self::Exclusive(_) | Self::AsioPcm(_) => usize::MAX,
        }
    }
    fn flush(&self) {
        match self {
            Self::Shared(x) => x.ring.request_flush(),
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
        || lower.contains("device in use")
        || lower.contains("0x88890004") // AUDCLNT_E_DEVICE_INVALIDATED
        || lower.contains("0x8889000a") // AUDCLNT_E_DEVICE_IN_USE (transient exclusive / Discord / BT HFP lock)
        || lower.contains("0x8889000f") // AUDCLNT_E_ENDPOINT_CREATE_FAILED
        || lower.contains("0x88890010") // AUDCLNT_E_SERVICE_NOT_RUNNING
        || lower.contains("0x88890019") // AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED
}

fn friendly_audio_error(err: String) -> String {
    let lower = err.to_ascii_lowercase();
    if lower.contains("0x8889000a") || lower.contains("device in use") {
        return "Audio output is in exclusive use by another app (e.g., Discord or another player)."
            .into();
    }
    if lower.contains("0x88890004") || lower.contains("device invalidated") {
        return "Audio output device was disconnected.".into();
    }
    if lower.contains("0x88890008") {
        return "Selected audio format is not supported by this device.".into();
    }
    err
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

#[allow(clippy::too_many_arguments)]
fn run(
    source: AudioSource,
    mut at: f64,
    bits: u16,
    mut opts: Options,
    stop: &AtomicBool,
    is_tail: &AtomicBool,
    paused_flag: &Arc<AtomicBool>,
    tape_scrub: &TapeScrubControl,
    meter: &Mutex<Meter>,
    live_dsp: &LiveDsp,
    cmd_rx: &Receiver<BgAction>,
) -> Result<(), String> {
    let mut live_track = NextTrack {
        id: opts.track_id,
        source,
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
            tape_scrub,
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
                                BgAction::SeekInPlace(seek_sec) => {
                                    at = seek_sec;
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
    mut raw: RawDsd<BufReader<Box<dyn ReadSeek>>>,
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
                BgAction::SeekInPlace(seek_sec) => {
                    out.flush();
                    return Ok(Some((live_track.clone(), seek_sec)));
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
                        if let Ok((mut nf, _)) = next.source.open() {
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
                BgAction::SeekInPlace(seek_sec) => {
                    out.flush();
                    return Ok(Some((live_track.clone(), seek_sec)));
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
                } else if let Ok((nf, nlen)) = next.source.open() {
                    let media = SeekableMedia::new(nf, (nlen > 0).then_some(nlen));
                    if let Ok((next_dec, next_info)) = Stream::new(media, 0.0) {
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
    // A capability probe actually opens the DAC.
    let _isolation = crate::sfx::ProtectedRoute::enter();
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
    tape_scrub: &TapeScrubControl,
    meter: &Mutex<Meter>,
    live_dsp: &LiveDsp,
    cmd_rx: &Receiver<BgAction>,
) -> Result<Option<(NextTrack, f64)>, String> {
    let (mut reader, mut byte_len) = live_track.source.open()?;
    let dsd_header = dsd::Header::parse(&mut reader);
    // Own the exclusion for the lifetime of the output, even when paused
    // or retrying. A DSD source can open DoP with the Exclusive switch off.
    let _isolation = (opts.exclusive || opts.device.starts_with("ASIO · ") || dsd_header.is_some())
        .then(crate::sfx::ProtectedRoute::enter);

    // Automatic Tier 1 & Tier 2: True Native 1-bit DSD (ASIO Native DSD / WASAPI Exclusive DoP / Android 14+ Bit-Perfect USB DoP)
    if let Some(h) = dsd_header {
        if let Some(native_out) = NativeDsdOut::try_open(h, opts) {
            let br = BufReader::with_capacity(256 * 1024, reader);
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
            // Reopen source if RawDsd open failed unexpectedly
            let reopened = live_track.source.open()?;
            reader = reopened.0;
            byte_len = reopened.1;
        }
    }

    // Automatic PCM -> Native 1-bit DSD Remastering when DSD Remastering is enabled and a DSD DAC is attached!
    let live_snap = live_dsp.snapshot();
    if dsd_header.is_none() && !live_snap.direct && live_snap.fx.dsd_remastering {
        let _remaster = crate::sfx::ProtectedRoute::enter();
        if let Some((native_out, target_dsd)) = NativeDsdOut::try_open_remaster(opts) {
            let _ = reader.seek(SeekFrom::Start(0));
            let media = SeekableMedia::new(reader, (byte_len > 0).then_some(byte_len));
            if let Ok((dec, inf)) = Stream::new(media, at) {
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
            let reopened = live_track.source.open()?;
            reader = reopened.0;
            byte_len = reopened.1;
        }
    }

    // Tier 3 (for DSD when hardware cannot take Native DSD): Automatic Near-DSD Multi-Rate DXD (352.8 -> 176.4 -> 88.2 kHz)
    let _ = reader.seek(SeekFrom::Start(0));
    let media = SeekableMedia::new(reader, (byte_len > 0).then_some(byte_len));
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
        let (dec, inf) = Stream::new_with_dsd_pcm(media, at, best_pcm, 6.0)?;
        (dec, inf, h.dsd_multiple())
    } else {
        let (dec, inf) = Stream::new(media, at)?;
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
    // Persistent scratch buffers eliminate per-iteration heap allocations on the hot decode path.
    let mut samples_buf: Vec<f32> = Vec::with_capacity((rate as usize * 2 / 8).max(8192));
    let mut mono_buf: Vec<f32> = Vec::new();
    let mut converted_buf: Vec<f32> = Vec::new();
    let mut resamp_in: Vec<Vec<f32>> = vec![Vec::with_capacity(4096), Vec::with_capacity(4096)];
    let mut pending_cmd: Option<BgAction> = None;
    let mut tape_dsp = crate::tape_sfx::TapeTransportDsp::default();
    let mut tape_scrub_active = false;
    let mut tape_scrub_sec = at;
    let mut tape_scrub_was_paused = false;
    let mut tape_scrub_hit_end = false;
    let mut tape_sfx_buf: Vec<f32> = Vec::new();
    let mut tape_raw_buf: Vec<f32> = Vec::new();

    while !stop.load(Ordering::Acquire) {
        let act_opt = pending_cmd.take().or_else(|| {
            if bg_paused && !tape_scrub_active {
                cmd_rx.recv_timeout(Duration::from_millis(250)).ok()
            } else {
                cmd_rx.try_recv().ok()
            }
        });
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
                BgAction::SeekInPlace(seek_sec) => {
                    output.flush();
                    let played_now = output.position().unwrap_or(sent);
                    sent = played_now;
                    pending[0].clear();
                    pending[1].clear();
                    source_frames = 0;
                    track_sent_base = sent;
                    track_play_base = played_now;
                    track_start_sec = seek_sec;
                    eof = false;
                    if decoder.seek(seek_sec).is_err() {
                        return Ok(Some((live_track.clone(), seek_sec)));
                    }
                    if let Ok(mut m) = meter.lock() {
                        m.seconds = seek_sec;
                    }
                }
                BgAction::Wake | BgAction::Pause | BgAction::Play => {}
            }
        }
        // Real-world Sony TPS-L2 Cue/Review FF & REW engine (runs directly inside the open stream
        // with zero WASAPI/AAudio teardown: pitched forward/reverse tape audio when playing, pure
        // DC transport motor whirr when stopped, plus mechanical latch/release/end-stop clicks).
        let want_scrub = if !is_exclusive_out && !is_tail.load(Ordering::Acquire) {
            tape_scrub.dir.load(Ordering::Acquire)
        } else {
            0
        };
        if want_scrub != 0 {
            tape_dsp.mechanical = crate::sfx::deck_enabled();
            if !tape_scrub_active {
                tape_scrub_active = true;
                tape_scrub_was_paused = bg_paused;
                tape_scrub_hit_end = false;
                tape_scrub.hit_boundary.store(0, Ordering::Release);
                tape_scrub_sec = meter.lock().map(|m| m.seconds).unwrap_or(track_start_sec);
                pending_switches.clear();
                deferred_next = None;
                output.flush();
                let played_now = output.position().unwrap_or(sent);
                sent = played_now;
                if hw_paused {
                    output.resume();
                    hw_paused = false;
                }
                if !prepared {
                    output.resume();
                    prepared = true;
                }
                paused_flag.store(false, Ordering::Release);
                tape_dsp.reset_filters();
                tape_sfx_buf.clear();
                tape_dsp.emit_clack(
                    output_rate,
                    crate::tape_sfx::ClackKind::Press,
                    &mut tape_sfx_buf,
                );
                if let Ok(w) = output.send(&tape_sfx_buf, stop, paused_flag) {
                    sent += (w / stride) as u64;
                }
            }
            let played = match output.position() {
                Ok(v) => v,
                Err(e) => {
                    preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                    return Err(e);
                }
            };
            // Keep scrub latency crisp (~65 ms ahead of speaker) so finger release feels instant.
            if sent.saturating_sub(played) > (output_rate as u64 / 15).max(1024) {
                if let Ok(act) = cmd_rx.recv_timeout(Duration::from_millis(6)) {
                    pending_cmd = Some(act);
                }
                continue;
            }
            let speed_x = (tape_scrub.speed_x100.load(Ordering::Relaxed) as f32 / 100.0)
                .clamp(2.5, 22.0);
            let dur = (tape_scrub.duration_ms.load(Ordering::Relaxed) as f64 / 1000.0).max(0.1);
            let grain_frames = ((output_rate as usize) / 22).clamp(1024, 8192);
            let step_sec = (want_scrub as f64)
                * (speed_x as f64)
                * (grain_frames as f64 / output_rate as f64);
            let next_sec = (tape_scrub_sec + step_sec).clamp(0.0, dur);
            let at_start = want_scrub < 0 && next_sec <= 0.005;
            let at_end = want_scrub > 0 && next_sec >= (dur - 0.06).max(0.0);
            if at_start || at_end {
                tape_scrub_sec = if at_start { 0.0 } else { dur };
                if let Ok(mut m) = meter.lock() {
                    m.seconds = tape_scrub_sec;
                }
                if !tape_scrub_hit_end {
                    tape_scrub_hit_end = true;
                    tape_scrub.hit_boundary.store(want_scrub, Ordering::Release);
                    tape_sfx_buf.clear();
                    tape_dsp.emit_clack(
                        output_rate,
                        crate::tape_sfx::ClackKind::TapeEnd,
                        &mut tape_sfx_buf,
                    );
                    if let Ok(w) = output.send(&tape_sfx_buf, stop, paused_flag) {
                        sent += (w / stride) as u64;
                    }
                } else if let Ok(act) = cmd_rx.recv_timeout(Duration::from_millis(12)) {
                    pending_cmd = Some(act);
                }
                continue;
            }
            tape_scrub_hit_end = false;
            tape_scrub_sec = next_sec;
            if let Ok(mut m) = meter.lock() {
                m.seconds = tape_scrub_sec;
            }
            if !tape_scrub_was_paused {
                let read_at = if want_scrub < 0 {
                    (tape_scrub_sec - 0.12).max(0.0)
                } else {
                    tape_scrub_sec
                };
                tape_raw_buf.clear();
                if decoder.seek(read_at).is_ok() {
                    let snippet_frames = ((rate as usize) / 8).clamp(2048, 24_000);
                    let _ = decoder.decode_frames(&mut tape_raw_buf, snippet_frames);
                }
                tape_dsp.build_cue_chunk(
                    &tape_raw_buf,
                    channels,
                    rate,
                    output_rate,
                    want_scrub,
                    speed_x,
                    grain_frames,
                    &mut tape_sfx_buf,
                );
            } else {
                tape_dsp.emit_motor_wind(output_rate, speed_x, grain_frames, &mut tape_sfx_buf);
            }
            if let Ok(w) = output.send(&tape_sfx_buf, stop, paused_flag) {
                sent += (w / stride) as u64;
            }
            continue;
        } else if tape_scrub_active {
            tape_dsp.mechanical = crate::sfx::deck_enabled();
            // Released FF/REW: crisp mechanical release clack, seek seamlessly in-place, restore state!
            tape_scrub_active = false;
            output.flush();
            let played_now = output.position().unwrap_or(sent);
            sent = played_now;
            tape_sfx_buf.clear();
            tape_dsp.emit_clack(
                output_rate,
                crate::tape_sfx::ClackKind::Release,
                &mut tape_sfx_buf,
            );
            let mut clack_frames = 0u64;
            if let Ok(w) = output.send(&tape_sfx_buf, stop, paused_flag) {
                clack_frames = (w / stride) as u64;
                sent += clack_frames;
            }
            pending[0].clear();
            pending[1].clear();
            source_frames = 0;
            track_sent_base = sent;
            track_play_base = played_now + clack_frames;
            track_start_sec = tape_scrub_sec;
            eof = false;
            let _ = decoder.seek(tape_scrub_sec);
            if let Ok(mut m) = meter.lock() {
                m.seconds = tape_scrub_sec;
            }
            if tape_scrub_was_paused {
                // Allow the 8 ms release click to sound cleanly before re-engaging silent pause.
                thread::sleep(Duration::from_millis(16));
                paused_flag.store(true, Ordering::Release);
                bg_paused = true;
                pause_started = Some(Instant::now());
            } else {
                paused_flag.store(false, Ordering::Release);
                bg_paused = false;
                pause_started = None;
            }
        }
        if bg_paused {
            // On Desktop keep the Shared audio stream warm for 15s for <5ms instant resume;
            // on Android release AudioTrack after 250ms so AudioManager.isMusicActive() clears
            // cleanly for persistent ambient music resume while still respecting external apps.
            #[cfg(target_os = "android")]
            let idle_pause_grace = Duration::from_millis(250);
            #[cfg(not(target_os = "android"))]
            let idle_pause_grace = Duration::from_secs(15);
            if !hw_paused
                && !is_exclusive_out
                && pause_started.is_some_and(|t| t.elapsed() >= idle_pause_grace)
            {
                output.pause();
                hw_paused = true;
            }
            continue;
        }
        if !prepared && (sent >= u64::from(output_rate) / 8 || eof) {
            match &output {
                Output::Shared(x) => {
                    if let Err(e) = x.backend.play() {
                        preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                        return Err(e);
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
        {
            if let Output::Shared(ref s) = output {
                if s.endpoint_epoch != 0
                    && crate::win_rt::default_endpoint_epoch() != s.endpoint_epoch
                {
                    preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                    return Err("Output device disconnected".into());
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
        // Adaptive software cushion: 0.60 s foreground (snappy live EQ/DSP response) expanding
        // automatically to 1.50 s when minimized (Windows) or backgrounded (Android), layered on
        // top of the 100–250 ms OS hardware buffer for ~1.6–1.75 s total stutter immunity.
        let min_slice_frames = ((output_rate as usize) / 6).max(8_192);
        let max_cushion = match &output {
            Output::Shared(x) => (x.ring.capacity() / 2).saturating_sub(min_slice_frames) as u64,
            #[cfg(windows)]
            Output::Exclusive(_) | Output::AsioPcm(_) => output_rate as u64 * 2,
        };
        let target_cushion = if is_app_backgrounded() {
            (output_rate as u64 * 3) / 2
        } else {
            (output_rate as u64 * 3) / 5
        }
        .min(max_cushion.max(u64::from(output_rate) / 2));

        if eof
            || sent.saturating_sub(played) > target_cushion
            || output.free_frames() < min_slice_frames
        {
            if let Ok(act) = cmd_rx.recv_timeout(Duration::from_millis(6)) {
                pending_cmd = Some(act);
            }
            continue;
        }
        samples_buf.clear();
        decoder.decode(&mut samples_buf)?;
        eof = samples_buf.is_empty();
        source_frames += (samples_buf.len() / channels) as u64;
        if channels == 1 && stride == 2 {
            mono_buf.clear();
            mono_buf.reserve(samples_buf.len() * 2);
            for &v in &samples_buf {
                mono_buf.push(v);
                mono_buf.push(v);
            }
            std::mem::swap(&mut samples_buf, &mut mono_buf);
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
            fx.process(&mut samples_buf);
        }
        if let Some(resampler) = &mut convert {
            for frame in samples_buf.chunks_exact(2) {
                pending[0].push_back(frame[0]);
                pending[1].push_back(frame[1]);
            }
            let total = (source_frames * output_rate as u64 / rate as u64) as usize;
            let track_sent = (sent - track_sent_base) as usize;
            converted_buf.clear();
            while pending[0].len() >= resampler.input_frames_next()
                || (eof && (track_sent + converted_buf.len() / 2) < total)
            {
                let n = resampler.input_frames_next();
                for ch in 0..2 {
                    resamp_in[ch].clear();
                    let take = n.min(pending[ch].len());
                    resamp_in[ch].extend(pending[ch].drain(..take));
                    resamp_in[ch].resize(n, 0.);
                }
                let out = resampler
                    .process(&resamp_in, None)
                    .map_err(|e| e.to_string())?;
                for (&l, &r) in out[0].iter().zip(&out[1]) {
                    if delay > 0 {
                        delay -= 1;
                        continue;
                    }
                    if eof && track_sent + converted_buf.len() / 2 >= total {
                        break;
                    }
                    converted_buf.push(l);
                    converted_buf.push(r);
                }
            }
            std::mem::swap(&mut samples_buf, &mut converted_buf);
        }
        if !samples_buf.is_empty() {
            match output.send(&samples_buf, stop, paused_flag) {
                Ok(written) => {
                    sent += (written / stride) as u64;
                }
                Err(e) => {
                    preserve_prefetched(prefetched, &mut pending_switches, &mut deferred_next);
                    return Err(e);
                }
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
                } else if let Ok((nf, nlen)) = next.source.open() {
                    let media = SeekableMedia::new(nf, (nlen > 0).then_some(nlen));
                    if let Ok((next_dec, next_info)) = Stream::new(media, 0.0) {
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

#[allow(dead_code)]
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
        "A backend-specific error has occurred: 0x8889000A",
        "A backend-specific error has occurred: 0x88890019",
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
    assert!(friendly_audio_error("A backend-specific error has occurred: 0x8889000A".into())
        .contains("exclusive use by another app"));
    assert!(friendly_audio_error("A backend-specific error has occurred: 0x88890004".into())
        .contains("disconnected"));
}

#[test]
fn preserve_prefetched_keeps_earliest_queued_track_on_route_disconnect() {
    let track_b = NextTrack::file(2, PathBuf::from("b.flac"), 16);
    let track_c = NextTrack::file(3, PathBuf::from("c.flac"), 24);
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
