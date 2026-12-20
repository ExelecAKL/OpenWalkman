use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SampleRate, SizedSample, StreamConfig,
};
use rubato::{FftFixedInOut, Resampler};
use std::{
    collections::VecDeque,
    fs::File,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};
use wm_player::audio::Stream;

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
}

#[derive(Clone, Default)]
pub struct Options {
    pub strict: bool,
    pub exclusive: bool,
    pub equalize: bool,
    pub bands: [f32; 10],
    pub volume: Option<Arc<std::sync::atomic::AtomicU8>>,
    pub device: String,
    pub mix: Option<Arc<std::sync::atomic::AtomicU32>>,
    pub fade_from: Option<(Arc<std::sync::atomic::AtomicU32>, f64)>,
    pub fx: crate::dsp::Effects,
    pub track_id: usize,
    pub auto_advance: Option<Arc<dyn Fn() -> Option<NextTrack> + Send + Sync>>,
    pub on_track_live: Option<Arc<dyn Fn(usize) + Send + Sync>>,
    pub bg_command: Option<Arc<dyn Fn(f64) -> Option<BgAction> + Send + Sync>>,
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
    pub meter: Arc<Mutex<Meter>>,
    mix: Arc<std::sync::atomic::AtomicU32>,
    dsp: Arc<LiveDsp>,
    job: Option<thread::JoinHandle<()>>,
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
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
    pub fn play(path: PathBuf, at: f64, bits: u16, mut opts: Options) -> Self {
        let mix = Arc::new(std::sync::atomic::AtomicU32::new(1f32.to_bits()));
        opts.mix = Some(mix.clone());
        let dsp = Arc::new(LiveDsp::new(crate::dsp::LiveConfig {
            direct: !opts.equalize || opts.exclusive,
            bands: opts.bands,
            fx: opts.fx,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let meter = Arc::new(Mutex::new(Meter {
            seconds: at,
            track_id: Some(opts.track_id),
            ..Default::default()
        }));
        let (s, m, d) = (stop.clone(), meter.clone(), dsp.clone());
        let job = thread::spawn(move || {
            if let Err(msg) = run(path, at, bits, opts, &s, &m, &d) {
                m.lock().unwrap().error = Some(msg);
            }
        });
        Self {
            stop,
            meter,
            job: Some(job),
            mix,
            dsp,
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
}
impl Shared {
    fn open(rate: u32, strict: bool, bits: u16, opts: &Options) -> Result<Self, String> {
        let host = cpal::default_host();
        let dev = if opts.device.is_empty() {
            host.default_output_device()
        } else {
            host.output_devices()
                .map_err(|e| e.to_string())?
                .find(|d| d.name().ok().as_ref() == Some(&opts.device))
        }
        .ok_or("Audio output unavailable. Choose another device.")?;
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
        match config.sample_format() {
            SampleFormat::F32 => Self::build::<f32>(
                &dev,
                &conf,
                volume,
                opts.mix.clone(),
                opts.fade_from.clone(),
            ),
            SampleFormat::I32 => Self::build::<i32>(
                &dev,
                &conf,
                volume,
                opts.mix.clone(),
                opts.fade_from.clone(),
            ),
            SampleFormat::I16 => Self::build::<i16>(
                &dev,
                &conf,
                volume,
                opts.mix.clone(),
                opts.fade_from.clone(),
            ),
            _ => Err("Unsupported output sample format".into()),
        }
    }
    fn build<T: SizedSample + FromSample<f32>>(
        device: &cpal::Device,
        cfg: &StreamConfig,
        volume: Arc<std::sync::atomic::AtomicU8>,
        mix: Option<Arc<std::sync::atomic::AtomicU32>>,
        fade_from: Option<(Arc<std::sync::atomic::AtomicU32>, f64)>,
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
        let mut fade = fade_from
            .map(|(out, seconds)| (out, (seconds * cfg.sample_rate.0 as f64).max(1.) as u64));
        let mut elapsed = 0u64;
        let slew = (1. / (0.008 * cfg.sample_rate.0 as f32)).min(1.);
        let stream = device
            .build_output_stream(
                cfg,
                move |buf: &mut [T], _| {
                    // No decoder, resampler, filesystem work or UI calls on the audio thread.
                    buf.fill(T::from_sample(0.0));
                    let target = target_level();
                    let mut frames = 0;
                    for frame in buf.chunks_exact_mut(stride) {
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
                        let gain = if let Some((_, total)) = &fade {
                            let factor = fade_in(elapsed, *total);
                            elapsed += 1;
                            gain * factor
                        } else {
                            gain
                        };
                        if stride == 1 {
                            frame[0] =
                                T::from_sample((current[pos] + current[pos + 1]) * 0.5 * gain);
                        } else {
                            frame[0] = T::from_sample(current[pos] * gain);
                            frame[1] = T::from_sample(current[pos + 1] * gain);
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
        })
    }
}

enum Output {
    Shared(Shared),
    #[cfg(windows)]
    Exclusive(crate::exclusive::Output),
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
        }
    }
    fn pause(&self) {
        match self {
            Self::Shared(x) => {
                let _ = x._stream.pause();
            }
            #[cfg(windows)]
            Self::Exclusive(_) => {}
        }
    }
    fn resume(&self) {
        match self {
            Self::Shared(x) => {
                let _ = x._stream.play();
            }
            #[cfg(windows)]
            Self::Exclusive(_) => {}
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
            Self::Exclusive(_) => {}
        }
    }
}

fn format_route_path(
    route: &str,
    output_rate: u32,
    bits: u16,
    resampled: bool,
    exclusive: bool,
    cfg: crate::dsp::LiveConfig,
) -> String {
    let mode = if bits == 1 {
        if !exclusive && !cfg.direct && cfg.fx.any_dsp_enabled(cfg.bands) {
            "DSD to PCM · DSP"
        } else {
            "DSD to PCM"
        }
    } else if exclusive {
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

fn run(
    mut path: PathBuf,
    mut at: f64,
    mut bits: u16,
    mut opts: Options,
    stop: &AtomicBool,
    meter: &Mutex<Meter>,
    live_dsp: &LiveDsp,
) -> Result<(), String> {
    let mut notify_live = false;
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if notify_live {
            if let Ok(mut m) = meter.lock() {
                m.track_id = Some(opts.track_id);
                m.seconds = at;
                m.paused = false;
            }
            if let Some(cb) = &opts.on_track_live {
                cb(opts.track_id);
            }
        }
        match run_single(path, at, bits, &opts, stop, meter, live_dsp)? {
            Some((next, seek_sec)) => {
                path = next.path;
                at = seek_sec;
                bits = next.bits;
                opts.track_id = next.id;
                opts.fade_from = None;
                notify_live = true;
            }
            None => return Ok(()),
        }
    }
}

fn run_single(
    path: PathBuf,
    at: f64,
    bits: u16,
    opts: &Options,
    stop: &AtomicBool,
    meter: &Mutex<Meter>,
    live_dsp: &LiveDsp,
) -> Result<Option<(NextTrack, f64)>, String> {
    let (mut decoder, info) = Stream::new(File::open(path).map_err(|e| e.to_string())?, at)?;
    let mut rate = info["pcm"].as_u64().ok_or("Invalid sample rate")? as u32;
    let mut channels = info["channels"].as_u64().unwrap_or(2) as usize;
    let mut cur_bits = bits;
    if (opts.strict || opts.exclusive) && (cur_bits == 1 || cur_bits > 24) {
        return Err(
            "This source requires conversion. Switch to shared output with strict matching off."
                .into(),
        );
    }
    if opts.exclusive
        && opts
            .volume
            .as_ref()
            .is_some_and(|n| n.load(Ordering::Relaxed) != 120)
    {
        return Err("Exclusive output requires unity volume".into());
    }
    if opts.exclusive && !opts.device.is_empty() {
        return Err("Exclusive output requires the default device".into());
    }
    let output = if opts.exclusive {
        #[cfg(windows)]
        {
            Output::Exclusive(crate::exclusive::Output::open(rate, cur_bits, channels as u16)?)
        }
        #[cfg(not(windows))]
        {
            return Err("Exclusive output is available on Windows".into());
        }
    } else {
        Output::Shared(Shared::open(rate, opts.strict, cur_bits, &opts)?)
    };
    let (output_rate, stride, route) = match &output {
        Output::Shared(x) => (x.rate, 2, "Shared PCM"),
        #[cfg(windows)]
        Output::Exclusive(_) => (rate, channels, "WASAPI exclusive"),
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
    let initial_cfg = if opts.exclusive {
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
        resampled,
        opts.exclusive,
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
    let mut pending_switches: VecDeque<(u64, usize)> = VecDeque::new();
    let mut deferred_next: Option<NextTrack> = None;
    let mut prepared = false;
    let mut bg_paused = false;
    while !stop.load(Ordering::Acquire) {
        // Handle background OS media controls (Android notification / widget / lock screen)
        // immediately while UI is suspended, without tearing down the persistent audio thread.
        if let Some(poll_bg) = &opts.bg_command {
            let cur_sec = meter.lock().map(|m| m.seconds).unwrap_or(track_start_sec);
            if let Some(act) = poll_bg(cur_sec) {
                match act {
                    BgAction::Pause if !bg_paused => {
                        output.pause();
                        bg_paused = true;
                        if let Ok(mut m) = meter.lock() {
                            m.paused = true;
                        }
                        if let Some(cb) = &opts.on_pause_changed {
                            cb(true, cur_sec);
                        }
                    }
                    BgAction::Play if bg_paused => {
                        output.resume();
                        bg_paused = false;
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
                            output.pause();
                        } else {
                            output.resume();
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
                        if bg_paused {
                            output.resume();
                            if let Ok(mut m) = meter.lock() {
                                m.paused = false;
                            }
                        }
                        return Ok(Some((next, seek_sec)));
                    }
                    _ => {}
                }
            }
        }
        if bg_paused {
            thread::sleep(Duration::from_millis(25));
            continue;
        }
        // Prime shared output before unpausing. Exclusive output has its own
        // event-driven startup. Short streams can start as soon as EOF is known.
        if !prepared && (sent >= u64::from(output_rate) / 8 || eof) {
            match &output {
                Output::Shared(x) => x._stream.play().map_err(|e| e.to_string())?,
                #[cfg(windows)]
                Output::Exclusive(_) => {}
            }
            prepared = true;
        }
        let played = output.position()?;
        while let Some(&(boundary, next_id)) = pending_switches.front() {
            if played >= boundary {
                pending_switches.pop_front();
                track_play_base = boundary;
                track_start_sec = 0.0;
                if let Ok(mut m) = meter.lock() {
                    m.track_id = Some(next_id);
                }
                if let Some(cb) = &opts.on_track_live {
                    cb(next_id);
                }
            } else {
                break;
            }
        }
        meter.lock().unwrap().seconds =
            track_start_sec + played.saturating_sub(track_play_base) as f64 / output_rate as f64;
        if eof && played >= sent {
            if let Some(next) = deferred_next.take() {
                return Ok(Some((next, 0.0)));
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
        if !opts.exclusive {
            let rev = live_dsp.rev();
            if rev != last_rev {
                last_rev = rev;
                let snap = live_dsp.snapshot();
                fx.reconfigure(snap);
                meter.lock().unwrap().path =
                    format_route_path(route, output_rate, cur_bits, resampled, false, snap);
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
            output.send(samples)?;
        }
        // Gapless same-stream next-track handoff (0 ms pause, works even when Android UI is suspended!)
        if eof && deferred_next.is_none() {
            if let Some(advance) = &opts.auto_advance {
                if let Some(next) = advance() {
                    if let Ok(file) = File::open(&next.path) {
                        if let Ok((next_dec, next_info)) = Stream::new(file, 0.0) {
                            let next_rate =
                                next_info["pcm"].as_u64().unwrap_or(rate as u64) as u32;
                            let next_ch = next_info["channels"].as_u64().unwrap_or(2) as usize;
                            let can_chain = (!opts.exclusive
                                && (cfg!(target_os = "android") || !opts.strict))
                                || (next_rate == output_rate && next_ch == channels);
                            if can_chain {
                                let prev_rate = rate;
                                decoder = next_dec;
                                rate = next_rate;
                                channels = next_ch;
                                cur_bits = next.bits;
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
                                if !opts.exclusive && rate != prev_rate {
                                    let snap = live_dsp.snapshot();
                                    fx = crate::dsp::Chain::new(rate, snap);
                                }
                                let snap = live_dsp.snapshot();
                                if let Ok(mut m) = meter.lock() {
                                    m.path = format_route_path(
                                        route,
                                        output_rate,
                                        cur_bits,
                                        resampled,
                                        opts.exclusive,
                                        snap,
                                    );
                                }
                                pending_switches.push_back((sent, next.id));
                                eof = false;
                            } else {
                                // Strict/Exclusive rate change: finish draining then reopen seamlessly!
                                deferred_next = Some(next);
                            }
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
    host.output_devices()
        .into_iter()
        .flatten()
        .filter_map(|d| d.name().ok())
        .collect()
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
