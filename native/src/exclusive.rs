//! Windows only. Exclusive event-independent WASAPI rendering on a dedicated
//! COM thread. Never open the shared endpoint as a fallback.

use std::{
    collections::VecDeque,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};
use windows::{
    core::GUID,
    Win32::{Media::Audio::*, System::Com::*},
};

#[derive(Default)]
struct Pipe {
    data: VecDeque<u8>,
    played: u64,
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
        self.pipe.lock().unwrap().close = true;
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}
impl Output {
    pub fn open(rate: u32, bits: u16, channels: u16) -> Result<Self, String> {
        if !matches!(bits, 16 | 24)
            || !(8000..=384000).contains(&rate)
            || !(1..=2).contains(&channels)
        {
            return Err("Exclusive output requires 16- or 24-bit mono or stereo PCM".into());
        }

        let pipe = Arc::new(Mutex::new(Pipe::default()));
        let worker = Arc::clone(&pipe);
        let (tx, rx) = mpsc::channel();
        let thread = thread::spawn(move || {
            // All COM interfaces live on this thread and are dropped before uninitializing.
            unsafe {
                let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                if !initialized {
                    return;
                }
                if let Err(err) = render(&worker, rate, bits, channels, &tx) {
                    let msg = format!(
                        "Exclusive output unavailable at {} Hz / {} bit ({})",
                        rate,
                        bits,
                        err.code()
                    );
                    worker.lock().unwrap().error = Some(msg.clone());
                    let _ = tx.send(Err(msg));
                }
                CoUninitialize();
            }
        });
        let container = rx.recv().map_err(|_| "Could not open Windows audio")??;
        Ok(Self {
            pipe,
            thread: Some(thread),
            bits,
            container,
        })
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
    pub fn played(&self) -> Result<u64, String> {
        let guard = self.pipe.lock().unwrap();
        if let Some(err) = &guard.error {
            return Err(err.clone());
        }
        Ok(guard.played)
    }
}
unsafe fn render(
    pipe: &Mutex<Pipe>,
    rate: u32,
    bits: u16,
    channels: u16,
    ready: &mpsc::Sender<Result<u16, String>>,
) -> windows::core::Result<()> {
    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
    let mut client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
    let mode = AUDCLNT_SHAREMODE_EXCLUSIVE;
    let mut chosen = None;
    for width in [bits, 32] {
        let stride = channels * (width / 8);
        let f = WAVEFORMATEXTENSIBLE {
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
        };
        if client.IsFormatSupported(mode, &f.Format, None).0 == 0 {
            chosen = Some((width, f));
            break;
        }
    }
    let (width, f) =
        chosen.ok_or_else(|| windows::core::Error::from_hresult(AUDCLNT_E_UNSUPPORTED_FORMAT))?;
    let init = client.Initialize(mode, 0, 1_000_000, 0, &f.Format, None);
    if let Err(e) = init {
        if e.code() != AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
            return Err(e);
        }
        let aligned = client.GetBufferSize()? as i64 * 10_000_000 / rate as i64;
        client = device.Activate(CLSCTX_ALL, None)?;
        client.Initialize(mode, 0, aligned, 0, &f.Format, None)?;
    }
    let capacity = client.GetBufferSize()?;
    let output: IAudioRenderClient = client.GetService()?;
    let bytes_per_frame = (channels * width / 8) as usize;
    if ready.send(Ok(width)).is_err() {
        return Ok(());
    }
    let mut sent = 0u64;
    let mut running = false;
    loop {
        let padding = client.GetCurrentPadding()?;
        let mut state = pipe.lock().unwrap();
        state.played = sent.saturating_sub(padding as u64);
        if state.close {
            break;
        }
        let frames =
            (state.data.len() / bytes_per_frame).min(capacity.saturating_sub(padding) as usize);
        if frames > 0 {
            // GetBuffer returns space for exactly this many whole PCM frames.
            let buffer = output.GetBuffer(frames as u32)?;
            let dst = std::slice::from_raw_parts_mut(buffer, frames * bytes_per_frame);
            let (a, b) = state.data.as_slices();
            let split = dst.len().min(a.len());
            dst[..split].copy_from_slice(&a[..split]);
            let rest = dst.len() - split;
            dst[split..].copy_from_slice(&b[..rest]);
            state.data.drain(..dst.len());
            output.ReleaseBuffer(frames as u32, 0)?;
            sent += frames as u64;
            if !running {
                client.Start()?;
                running = true;
            }
        }
        drop(state);
        thread::sleep(Duration::from_millis(4));
    }
    if running {
        client.Stop()?;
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
