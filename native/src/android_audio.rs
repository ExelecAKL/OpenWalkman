//! Android deep-buffer AAudio output backend and RT thread priority helpers.
//!
//! Why this exists instead of relying on `cpal`'s minimal AAudio wrapper:
//! - `cpal 0.16.0` opens AAudio with `AAUDIO_PERFORMANCE_MODE_NONE` and never calls
//!   `AAudioStream_setBufferSizeInFrames()`, leaving Android's active hardware FIFO at
//!   only ~2 bursts (~10–20 ms), which underruns instantly when opening Chrome tabs or apps.
//! - This backend opens AAudio with `AudioPerformanceMode::PowerSaving` (AudioFlinger's
//!   deep-buffer media playback path), requests a 250 ms capacity, expands the active FIFO
//!   via `set_buffer_size_in_frames(...)`, and drains our lock-free `PcmRing` with zero
//!   mutexes and zero heap allocations inside the real-time AAudio callback.

use crate::audio_ring::{PcmRing, RenderKernel};
use ndk::audio::{
    AudioCallbackResult, AudioDirection, AudioFormat, AudioPerformanceMode, AudioSharingMode,
    AudioStream, AudioStreamBuilder,
};
use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering},
        Arc,
    },
};

/// Promotes the current thread to `ANDROID_PRIORITY_AUDIO` (`nice = -16`) so foreground
/// app launches and browser tab loads cannot starve Walkman's audio decoder/DSP thread.
pub fn boost_audio_thread() {
    unsafe {
        // PRIO_PROCESS = 0, pid = 0 (current Linux TID on Android Bionic), nice = -16.
        let _ = libc::setpriority(libc::PRIO_PROCESS, 0, -16);
    }
}

pub struct AndroidAudioStream {
    stream: AudioStream,
    pub ring: Arc<PcmRing>,
    pub count: Arc<AtomicU64>,
    pub failed: Arc<AtomicBool>,
    pub rate: u32,
}

impl Drop for AndroidAudioStream {
    fn drop(&mut self) {
        let _ = self.stream.request_stop();
    }
}

impl AndroidAudioStream {
    /// Opens a deep-buffer Android AAudio output stream backed by a lock-free `PcmRing`.
    /// Tries `PCM_Float` first (lossless 32-bit float into AudioFlinger), then falls back to
    /// `PCM_I16` if the device rejects float output.
    pub fn open(
        requested_rate: u32,
        strict: bool,
        volume: Arc<AtomicU8>,
        mix: Option<Arc<AtomicU32>>,
        fade_from: Option<(Arc<AtomicU32>, f64)>,
        paused: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        // Try native requested rate in float first, then system-negotiated rate (0 = unspecified),
        // then PCM_I16 as universal fallback.
        let attempts: &[(i32, AudioFormat)] = if strict {
            &[
                (requested_rate as i32, AudioFormat::PCM_Float),
                (requested_rate as i32, AudioFormat::PCM_I16),
            ]
        } else {
            &[
                (requested_rate as i32, AudioFormat::PCM_Float),
                (0, AudioFormat::PCM_Float),
                (requested_rate as i32, AudioFormat::PCM_I16),
                (0, AudioFormat::PCM_I16),
            ]
        };

        let mut last_err = String::from("Unable to open Android AAudio stream");
        for &(rate_req, fmt) in attempts {
            match Self::try_open_one(
                rate_req,
                requested_rate,
                fmt,
                strict,
                volume.clone(),
                mix.clone(),
                fade_from.clone(),
                paused.clone(),
            ) {
                Ok(out) => return Ok(out),
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    #[allow(clippy::too_many_arguments)]
    fn try_open_one(
        rate_req: i32,
        requested_rate: u32,
        fmt: AudioFormat,
        strict: bool,
        volume: Arc<AtomicU8>,
        mix: Option<Arc<AtomicU32>>,
        fade_from: Option<(Arc<AtomicU32>, f64)>,
        paused: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let est_rate = if rate_req > 0 {
            rate_req as u32
        } else {
            requested_rate.max(48_000)
        };
        let ring = Arc::new(PcmRing::for_stereo_rate(est_rate));
        let count = Arc::new(AtomicU64::new(0));
        let failed = Arc::new(AtomicBool::new(false));

        // Request ~250 ms capacity so AudioFlinger allocates a deep media buffer.
        let desired_cap = ((est_rate as i32) / 4).clamp(4_096, 96_000);

        let mut builder = AudioStreamBuilder::new()
            .map_err(|e| format!("AAudio builder error: {e:?}"))?
            .direction(AudioDirection::Output)
            .sharing_mode(AudioSharingMode::Shared)
            .performance_mode(AudioPerformanceMode::PowerSaving)
            .channel_count(2)
            .format(fmt)
            .buffer_capacity_in_frames(desired_cap);

        if rate_req > 0 {
            builder = builder.sample_rate(rate_req);
        }

        // Lazy-initialize RenderKernel on the first callback using the stream's ACTUAL
        // negotiated sample rate and channel count (zero allocations on subsequent callbacks).
        let cb_ring = ring.clone();
        let cb_count = count.clone();
        let mut kernel: Option<RenderKernel> = None;

        let err_flag = failed.clone();
        let stream = builder
            .data_callback(Box::new(move |stream, data: *mut c_void, num_frames: i32| {
                if num_frames <= 0 || data.is_null() {
                    return AudioCallbackResult::Continue;
                }
                let ch = stream.channel_count().max(1) as usize;
                let sr = stream.sample_rate().max(8_000) as u32;
                let k = kernel.get_or_insert_with(|| {
                    RenderKernel::new(
                        cb_ring.clone(),
                        cb_count.clone(),
                        sr,
                        ch,
                        volume.clone(),
                        mix.clone(),
                        fade_from.clone(),
                        paused.clone(),
                    )
                });
                let sample_count = (num_frames as usize).saturating_mul(ch);
                match fmt {
                    AudioFormat::PCM_Float => {
                        let out = unsafe {
                            std::slice::from_raw_parts_mut(data.cast::<f32>(), sample_count)
                        };
                        k.render_into(out, 0.0f32, |x| x);
                    }
                    _ => {
                        let out = unsafe {
                            std::slice::from_raw_parts_mut(data.cast::<i16>(), sample_count)
                        };
                        k.render_into(out, 0i16, |x| {
                            (x.clamp(-1.0, 1.0) * 32767.0).round() as i16
                        });
                    }
                }
                AudioCallbackResult::Continue
            }))
            .error_callback(Box::new(move |_stream, _err| {
                err_flag.store(true, Ordering::Relaxed);
            }))
            .open_stream()
            .map_err(|e| format!("AAudio open error: {e:?}"))?;

        let actual_rate = stream.sample_rate().max(8_000) as u32;
        if strict && actual_rate != requested_rate {
            return Err(
                "Output format mismatch. Choose another device or disable strict matching.".into(),
            );
        }

        // CRITICAL: AAudio defaults active bufferSizeInFrames to only ~2 bursts (10–20 ms),
        // even when bufferCapacityInFrames is large! Expand active FIFO up to ~250 ms (capped
        // cleanly to the stream's actual capacity) so app launches / Chrome tabs never underrun.
        let cap = stream.buffer_capacity_in_frames();
        if cap > 0 {
            let target = ((actual_rate as i32) / 4).min(cap).max(1);
            let _ = stream.set_buffer_size_in_frames(target);
        }

        Ok(Self {
            stream,
            ring,
            count,
            failed,
            rate: actual_rate,
        })
    }

    pub fn play(&self) -> Result<(), String> {
        self.stream
            .request_start()
            .map_err(|e| format!("AAudio start error: {e:?}"))
    }

    pub fn pause(&self) {
        let _ = self.stream.request_pause();
    }
}
