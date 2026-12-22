//! Windows only. Exclusive WASAPI rendering on a dedicated COM thread.
//! Supports:
//! - Bit-exact 16/24-bit integer PCM (8 kHz – 768 kHz, including 352.8 kHz DXD)
//! - Bit-exact DoP v1.1 (DSD over PCM: DSD64 @ 176.4 kHz, DSD128 @ 352.8 kHz, DSD256 @ 705.6 kHz)
//! - Real pause/resume/flush (`IAudioClient::Stop` / `Start` / `Reset`) for background/lock-screen controls
//! Never opens a shared endpoint as a silent fallback.

use std::{
    collections::VecDeque,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};
use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, HANDLE, PROPERTYKEY, WAIT_OBJECT_0},
        Media::Audio::*,
        System::{
            Com::*,
            Threading::{CreateEventW, WaitForSingleObject},
        },
    },
};

const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

#[derive(Default)]
struct Pipe {
    data: VecDeque<u8>,
    played: u64,
    paused: bool,
    flush: bool,
    close: bool,
    error: Option<String>,
}

pub struct Output {
    pipe: Arc<Mutex<Pipe>>,
    thread: Option<thread::JoinHandle<()>>,
    bits: u16,
    container: u16,
}

impl Drop for Output {
    fn drop(&mut self) {
        if let Ok(mut p) = self.pipe.lock() {
            p.close = true;
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Output {
    #[allow(dead_code)]
    pub fn open(rate: u32, bits: u16, channels: u16) -> Result<Self, String> {
        Self::open_with_device(rate, bits, channels, "")
    }

    pub fn open_with_device(
        rate: u32,
        bits: u16,
        channels: u16,
        device_name: &str,
    ) -> Result<Self, String> {
        if !matches!(bits, 16 | 24)
            || !(8_000..=768_000).contains(&rate)
            || !(1..=2).contains(&channels)
        {
            return Err("Exclusive output requires 16- or 24-bit mono or stereo PCM".into());
        }
        Self::spawn(rate, bits, channels, device_name.to_owned())
    }

    /// Opens a strict 24-bit WASAPI Exclusive stream for bit-exact DoP v1.1 transport
    /// (`176.4 kHz` DSD64, `352.8 kHz` DSD128, `705.6 kHz` DSD256).
    pub fn open_dop(dop_rate: u32, channels: u16, device_name: &str) -> Result<Self, String> {
        if !matches!(dop_rate, 176_400 | 352_800 | 705_600) || !(1..=2).contains(&channels) {
            return Err("Unsupported DoP carrier rate for WASAPI Exclusive".into());
        }
        Self::spawn(dop_rate, 24, channels, device_name.to_owned())
    }

    /// Non-destructively probes whether the target WASAPI endpoint supports 24-bit Exclusive DoP at `dop_rate`.
    #[allow(dead_code)]
    pub fn probe_dop(dop_rate: u32, channels: u16, device_name: &str) -> bool {
        if !matches!(dop_rate, 176_400 | 352_800 | 705_600) || !(1..=2).contains(&channels) {
            return false;
        }
        let dev = device_name.to_owned();
        thread::spawn(move || unsafe {
            let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let ok = probe_format_exclusive(dop_rate, 24, channels, &dev);
            if init {
                CoUninitialize();
            }
            ok
        })
        .join()
        .unwrap_or(false)
    }

    /// Probes the highest supported exclusive PCM rate from `candidates` on the target endpoint.
    pub fn probe_best_rate(candidates: &[u32], bits: u16, channels: u16, device_name: &str) -> Option<u32> {
        let list = candidates.to_vec();
        let dev = device_name.to_owned();
        thread::spawn(move || unsafe {
            let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let found = list
                .into_iter()
                .find(|&r| probe_format_exclusive(r, bits, channels, &dev));
            if init {
                CoUninitialize();
            }
            found
        })
        .join()
        .ok()
        .flatten()
    }

    fn spawn(rate: u32, bits: u16, channels: u16, device_name: String) -> Result<Self, String> {
        let pipe = Arc::new(Mutex::new(Pipe {
            data: VecDeque::with_capacity((rate as usize) * (channels as usize) * 4),
            ..Default::default()
        }));
        let worker = Arc::clone(&pipe);
        let (tx, rx) = mpsc::channel();
        let thread = thread::spawn(move || unsafe {
            let _rt_guard = crate::win_rt::promote_realtime_audio_thread();
            let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            if !initialized {
                let _ = tx.send(Err("Could not initialize Windows COM audio".into()));
                return;
            }
            if let Err(err) = render(&worker, rate, bits, channels, &device_name, &tx) {
                let msg = if err.code() == AUDCLNT_E_DEVICE_INVALIDATED {
                    "Output device disconnected".to_owned()
                } else {
                    format!(
                        "Exclusive output unavailable at {} Hz / {} bit ({})",
                        rate,
                        bits,
                        err.code()
                    )
                };
                worker.lock().unwrap().error = Some(msg.clone());
                let _ = tx.send(Err(msg));
            }
            CoUninitialize();
        });
        let container = rx.recv().map_err(|_| "Could not open Windows audio")??;
        Ok(Self {
            pipe,
            thread: Some(thread),
            bits,
            container,
        })
    }

    pub fn container_bytes(&self) -> usize {
        (self.container / 8) as usize
    }

    pub fn push(&self, block: &[f32]) -> Result<(), String> {
        // The source is interleaved float32 on little-endian Windows.
        let bytes = unsafe {
            std::slice::from_raw_parts(block.as_ptr().cast::<u8>(), std::mem::size_of_val(block))
        };
        let data = pack(bytes, self.bits, self.container)?;
        self.pipe.lock().unwrap().data.extend(data);
        Ok(())
    }

    /// Enqueues pre-packed raw hardware bytes (used by DoP v1.1 for 100% bit-exact 1-bit DSD).
    pub fn push_raw(&self, bytes: &[u8]) -> Result<(), String> {
        let mut guard = self.pipe.lock().unwrap();
        if let Some(err) = &guard.error {
            return Err(err.clone());
        }
        guard.data.extend(bytes);
        Ok(())
    }

    pub fn pause(&self) {
        if let Ok(mut guard) = self.pipe.lock() {
            guard.paused = true;
        }
    }

    pub fn resume(&self) {
        if let Ok(mut guard) = self.pipe.lock() {
            guard.paused = false;
        }
    }

    pub fn flush(&self) {
        if let Ok(mut guard) = self.pipe.lock() {
            guard.data.clear();
            guard.flush = true;
        }
    }

    pub fn played(&self) -> Result<u64, String> {
        let guard = self.pipe.lock().unwrap();
        if let Some(err) = &guard.error {
            return Err(err.clone());
        }
        Ok(guard.played)
    }
}

unsafe fn find_endpoint(
    enumerator: &IMMDeviceEnumerator,
    device_name: &str,
) -> windows::core::Result<IMMDevice> {
    if !device_name.is_empty() {
        if let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
            let count = collection.GetCount().unwrap_or(0);
            for i in 0..count {
                if let Ok(dev) = collection.Item(i) {
                    if let Ok(store) = dev.OpenPropertyStore(STGM_READ) {
                        if let Ok(val) = store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME) {
                            let label = val.to_string();
                            if label == device_name {
                                return Ok(dev);
                            }
                        }
                    }
                }
            }
        }
    }
    enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)
}

unsafe fn make_wave_format(rate: u32, bits: u16, width: u16, channels: u16) -> WAVEFORMATEXTENSIBLE {
    let stride = channels * (width / 8);
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: 0xfffe,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * stride as u32,
            nBlockAlign: stride,
            wBitsPerSample: width,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: bits,
        },
        dwChannelMask: if channels == 2 { 3 } else { 4 },
        SubFormat: GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71),
    }
}

unsafe fn probe_format_exclusive(rate: u32, bits: u16, channels: u16, device_name: &str) -> bool {
    let Ok(enumerator): windows::core::Result<IMMDeviceEnumerator> =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    else {
        return false;
    };
    let Ok(device) = find_endpoint(&enumerator, device_name) else {
        return false;
    };
    let Ok(client): windows::core::Result<IAudioClient> = device.Activate(CLSCTX_ALL, None) else {
        return false;
    };
    for width in [bits, 32] {
        let f = make_wave_format(rate, bits, width, channels);
        if client
            .IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &f.Format, None)
            .0
            == 0
        {
            return true;
        }
    }
    false
}

unsafe fn render(
    pipe: &Mutex<Pipe>,
    rate: u32,
    bits: u16,
    channels: u16,
    device_name: &str,
    ready: &mpsc::Sender<Result<u16, String>>,
) -> windows::core::Result<()> {
    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = find_endpoint(&enumerator, device_name)?;
    let mut client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    let mode = AUDCLNT_SHAREMODE_EXCLUSIVE;
    let mut chosen = None;
    for width in [bits, 32] {
        let f = make_wave_format(rate, bits, width, channels);
        if client.IsFormatSupported(mode, &f.Format, None).0 == 0 {
            chosen = Some((width, f));
            break;
        }
    }
    let (width, f) =
        chosen.ok_or_else(|| windows::core::Error::from_hresult(AUDCLNT_E_UNSUPPORTED_FORMAT))?;

    // Try event-driven WASAPI Exclusive first so audio wakeups are hardware-interrupt driven
    // instead of relying on Windows sleep timers (which coalesce when minimized).
    // Fall back cleanly to pull-mode + 1 ms multimedia timer if the DAC driver declines events.
    let mut event_handle: Option<HANDLE> = None;
    let mut event_initialized = false;
    let mut def_period: i64 = 0;
    let mut min_period: i64 = 0;
    let _ = client.GetDevicePeriod(Some(&mut def_period), Some(&mut min_period));
    if def_period > 0 {
        let period = def_period.clamp(100_000, 400_000);
        let ev_init = client.Initialize(
            mode,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            period,
            period,
            &f.Format,
            None,
        );
        let ev_ok = match ev_init {
            Ok(()) => true,
            Err(e) if e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED => {
                if let Ok(frames) = client.GetBufferSize() {
                    let aligned =
                        ((frames as f64 * 10_000_000.0 / rate as f64) + 0.5) as i64;
                    if let Ok(fresh) = device.Activate::<IAudioClient>(CLSCTX_ALL, None) {
                        client = fresh;
                        client
                            .Initialize(
                                mode,
                                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                                aligned,
                                aligned,
                                &f.Format,
                                None,
                            )
                            .is_ok()
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            Err(_) => false,
        };
        if ev_ok {
            if let Ok(ev) = CreateEventW(None, false, false, PCWSTR::null()) {
                if client.SetEventHandle(ev).is_ok() {
                    event_handle = Some(ev);
                    event_initialized = true;
                } else {
                    let _ = CloseHandle(ev);
                }
            }
        }
    }

    let _timer_guard = if !event_initialized {
        client = device.Activate(CLSCTX_ALL, None)?;
        let init = client.Initialize(mode, 0, 1_000_000, 0, &f.Format, None);
        if let Err(e) = init {
            if e.code() != AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
                return Err(e);
            }
            let aligned = client.GetBufferSize()? as i64 * 10_000_000 / rate as i64;
            client = device.Activate(CLSCTX_ALL, None)?;
            client.Initialize(mode, 0, aligned, 0, &f.Format, None)?;
        }
        Some(crate::win_rt::TimerResolutionGuard::request(1))
    } else {
        None
    };

    struct EventDrop(Option<HANDLE>);
    impl Drop for EventDrop {
        fn drop(&mut self) {
            if let Some(h) = self.0.take() {
                unsafe {
                    let _ = CloseHandle(h);
                }
            }
        }
    }
    let _event_drop = EventDrop(event_handle);

    let capacity = client.GetBufferSize()?;
    let output: IAudioRenderClient = client.GetService()?;
    let bytes_per_frame = (channels * width / 8) as usize;
    if ready.send(Ok(width)).is_err() {
        return Ok(());
    }
    let mut sent = 0u64;
    let mut running = false;
    loop {
        if let Some(ev) = event_handle {
            // Event-driven WASAPI Exclusive: every GetBuffer() call must request exactly `capacity`
            // frames (Microsoft WASAPI spec), woken directly by hardware DMA interrupts.
            if running {
                let wait = WaitForSingleObject(ev, 20);
                let (want_close, want_pause, want_flush) = {
                    let mut state = pipe.lock().unwrap();
                    state.played = sent.saturating_sub(capacity as u64);
                    let f = state.flush;
                    state.flush = false;
                    (state.close, state.paused, f)
                };
                if want_close {
                    break;
                }
                if want_flush {
                    let _ = client.Stop();
                    running = false;
                    let _ = client.Reset();
                    sent = 0;
                    if let Ok(mut state) = pipe.lock() {
                        state.played = 0;
                    }
                    continue;
                }
                if want_pause {
                    let _ = client.Stop();
                    running = false;
                    thread::sleep(Duration::from_millis(12));
                    continue;
                }
                if wait != WAIT_OBJECT_0 {
                    continue;
                }
            } else {
                let (want_close, want_pause, want_flush, ready_bytes) = {
                    let mut state = pipe.lock().unwrap();
                    let f = state.flush;
                    state.flush = false;
                    (state.close, state.paused, f, state.data.len())
                };
                if want_close {
                    break;
                }
                if want_flush {
                    let _ = client.Reset();
                    sent = 0;
                    if let Ok(mut state) = pipe.lock() {
                        state.played = 0;
                    }
                    continue;
                }
                if want_pause {
                    thread::sleep(Duration::from_millis(12));
                    continue;
                }
                if ready_bytes < bytes_per_frame {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                }
            }
            let cap_frames = capacity as usize;
            let buffer = output.GetBuffer(capacity)?;
            let dst = std::slice::from_raw_parts_mut(buffer, cap_frames * bytes_per_frame);
            {
                let mut state = pipe.lock().unwrap();
                let copy_bytes = dst.len().min(state.data.len());
                let (a, b) = state.data.as_slices();
                let split = copy_bytes.min(a.len());
                dst[..split].copy_from_slice(&a[..split]);
                let rest = copy_bytes - split;
                if rest > 0 {
                    dst[split..copy_bytes].copy_from_slice(&b[..rest]);
                }
                if copy_bytes < dst.len() {
                    dst[copy_bytes..].fill(0);
                }
                state.data.drain(..copy_bytes);
            }
            output.ReleaseBuffer(capacity, 0)?;
            sent += capacity as u64;
            if !running {
                client.Start()?;
                running = true;
            }
            continue;
        }

        // Pull-mode Exclusive fallback (protected by MMCSS "Pro Audio" + 1 ms multimedia timer).
        let padding = client.GetCurrentPadding()?;
        let (want_close, want_pause, want_flush, frames_to_write) = {
            let mut state = pipe.lock().unwrap();
            state.played = sent.saturating_sub(padding as u64);
            let f = state.flush;
            state.flush = false;
            let avail = if state.close || state.paused || f {
                0
            } else {
                (state.data.len() / bytes_per_frame)
                    .min(capacity.saturating_sub(padding) as usize)
            };
            (state.close, state.paused, f, avail)
        };
        if want_close {
            break;
        }
        if want_flush {
            if running {
                let _ = client.Stop();
                running = false;
            }
            let _ = client.Reset();
            sent = 0;
            if let Ok(mut state) = pipe.lock() {
                state.played = 0;
            }
            thread::sleep(Duration::from_millis(4));
            continue;
        }
        if want_pause {
            if running {
                let _ = client.Stop();
                running = false;
            }
            thread::sleep(Duration::from_millis(12));
            continue;
        }
        if frames_to_write > 0 {
            let buffer = output.GetBuffer(frames_to_write as u32)?;
            let dst = std::slice::from_raw_parts_mut(buffer, frames_to_write * bytes_per_frame);
            {
                let mut state = pipe.lock().unwrap();
                let copy_bytes = dst.len().min(state.data.len());
                let (a, b) = state.data.as_slices();
                let split = copy_bytes.min(a.len());
                dst[..split].copy_from_slice(&a[..split]);
                let rest = copy_bytes - split;
                if rest > 0 {
                    dst[split..copy_bytes].copy_from_slice(&b[..rest]);
                }
                if copy_bytes < dst.len() {
                    dst[copy_bytes..].fill(0);
                }
                state.data.drain(..copy_bytes);
            }
            output.ReleaseBuffer(frames_to_write as u32, 0)?;
            sent += frames_to_write as u64;
            if !running {
                client.Start()?;
                running = true;
            }
        } else if !running && padding > 0 {
            client.Start()?;
            running = true;
        }
        thread::sleep(Duration::from_millis(4));
    }
    if running {
        let _ = client.Stop();
    }
    Ok(())
}

// Interleaved float32 is exact for signed 16/24-bit samples. Left-align
// the valid bits when a DAC requires padded 32-bit containers.
fn pack(input: &[u8], bits: u16, container: u16) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(input.len());
    for chunk in input.chunks_exact(4) {
        let sample = f32::from_le_bytes(chunk.try_into().unwrap());
        let integer = sample * (1u32 << (bits - 1)) as f32;
        if !sample.is_finite() || !(-1.0..1.0).contains(&sample) || integer.fract() != 0. {
            return Err("Source precision does not match the selected output.".into());
        }
        let padded = (integer as i32) << (container - bits);
        bytes.extend_from_slice(&padded.to_le_bytes()[..(container / 8) as usize]);
    }
    Ok(bytes)
}

#[test]
fn packing_is_exact() {
    for sample in [-8388608i32, -16, -1, 0, 1, 65537, 8388607] {
        let bytes = (sample as f32 / 8388608.).to_le_bytes();
        assert_eq!(pack(&bytes, 24, 24).unwrap(), &sample.to_le_bytes()[..3]);
        assert_eq!(pack(&bytes, 24, 32).unwrap(), (sample << 8).to_le_bytes());
    }
    assert!(pack(&(1f32 / 8388608.).to_le_bytes(), 16, 16).is_err());
}
