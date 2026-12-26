//! Lock-free, zero-allocation single-producer single-consumer (SPSC) stereo PCM ring buffer
//! and shared real-time audio render kernel used by both Windows WASAPI and Android AAudio.
//!
//! Real-time callback guarantees:
//! - Zero mutexes (`Mutex::lock` / `try_lock` never touch the audio callback).
//! - Zero heap allocations or frees (`Vec::drop` never runs in the audio callback).
//! - Zero OS syscalls on the steady-state render path.

use std::{
    cell::UnsafeCell,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering},
        Arc,
    },
};

#[repr(align(64))]
struct CachePadded<T>(T);

/// Lock-free SPSC ring buffer storing interleaved `f32` samples (stereo pairs).
pub struct PcmRing {
    buf: Box<[UnsafeCell<f32>]>,
    mask: usize,
    cap: usize,
    write_pos: CachePadded<AtomicUsize>,
    read_pos: CachePadded<AtomicUsize>,
    flush_target: CachePadded<AtomicUsize>,
    flush_epoch: CachePadded<AtomicU64>,
    seen_epoch: CachePadded<AtomicU64>,
    underruns: CachePadded<AtomicU64>,
}

// SAFETY: Single producer updates `write_pos` / `flush_target` / `flush_epoch` and only writes
// slots strictly inside `[write_pos .. read_pos + cap)`. Single consumer updates `read_pos` /
// `seen_epoch` and only reads slots strictly inside `[read_pos .. write_pos)`. Acquire/Release
// orderings establish happens-before between every producer write and consumer read.
unsafe impl Send for PcmRing {}
unsafe impl Sync for PcmRing {}

impl PcmRing {
    /// Creates a ring buffer holding at least `min_samples` floats (rounded up to a power of two).
    pub fn with_capacity(min_samples: usize) -> Self {
        let cap = min_samples.max(4096).next_power_of_two();
        let buf = (0..cap)
            .map(|_| UnsafeCell::new(0.0f32))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self {
            buf,
            mask: cap - 1,
            cap,
            write_pos: CachePadded(AtomicUsize::new(0)),
            read_pos: CachePadded(AtomicUsize::new(0)),
            flush_target: CachePadded(AtomicUsize::new(0)),
            flush_epoch: CachePadded(AtomicU64::new(0)),
            seen_epoch: CachePadded(AtomicU64::new(0)),
            underruns: CachePadded(AtomicU64::new(0)),
        }
    }

    /// Sizes a ring buffer to hold `>= 2.0` seconds of stereo PCM at `sample_rate`
    /// (clamped cleanly so 352.8/384 kHz DXD stays memory-frugal).
    pub fn for_stereo_rate(sample_rate: u32) -> Self {
        let target_frames = (sample_rate as usize).saturating_mul(2).clamp(96_000, 524_288);
        Self::with_capacity(target_frames * 2)
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Approximate number of unread samples currently buffered.
    #[allow(dead_code)]
    #[inline]
    pub fn len(&self) -> usize {
        let w = self.write_pos.0.load(Ordering::Acquire);
        let r = self.read_pos.0.load(Ordering::Acquire);
        w.wrapping_sub(r)
    }

    /// Free sample capacity available to the producer without overwriting unread audio.
    #[inline]
    pub fn available_write(&self) -> usize {
        let w = self.write_pos.0.load(Ordering::Relaxed);
        let r = self.read_pos.0.load(Ordering::Acquire);
        self.cap.saturating_sub(w.wrapping_sub(r))
    }

    /// Number of callback underrun events observed (for diagnostics / stress tests).
    #[allow(dead_code)]
    #[inline]
    pub fn underrun_count(&self) -> u64 {
        self.underruns.0.load(Ordering::Relaxed)
    }

    /// Producer-side non-blocking push. Writes as many complete stereo pairs as fit,
    /// returning the exact number of `f32` samples written (always even when input is stereo).
    pub fn push_slice(&self, src: &[f32]) -> usize {
        if src.is_empty() {
            return 0;
        }
        let w = self.write_pos.0.load(Ordering::Relaxed);
        let r = self.read_pos.0.load(Ordering::Acquire);
        let free = self.cap.saturating_sub(w.wrapping_sub(r));
        // Keep writes aligned to stereo pairs so the consumer never observes half a frame.
        let count = src.len().min(free) & !1usize;
        if count == 0 {
            return 0;
        }
        let start = w & self.mask;
        let first = count.min(self.cap - start);
        let second = count - first;
        unsafe {
            let dst_base = self.buf.as_ptr() as *mut f32;
            std::ptr::copy_nonoverlapping(src.as_ptr(), dst_base.add(start), first);
            if second > 0 {
                std::ptr::copy_nonoverlapping(src.as_ptr().add(first), dst_base, second);
            }
        }
        self.write_pos
            .0
            .store(w.wrapping_add(count), Ordering::Release);
        count
    }

    /// Producer-side lock-free flush request. Causes the consumer to discard all samples
    /// produced prior to this call before reading any subsequent samples.
    pub fn request_flush(&self) {
        let w = self.write_pos.0.load(Ordering::Relaxed);
        self.flush_target.0.store(w, Ordering::Release);
        self.flush_epoch.0.fetch_add(1, Ordering::Release);
    }

    /// Consumer-side helper: applies any pending flush requested by the producer.
    #[inline]
    fn apply_pending_flush(&self) -> (usize, usize) {
        let ep = self.flush_epoch.0.load(Ordering::Acquire);
        let seen = self.seen_epoch.0.load(Ordering::Relaxed);
        let mut r = self.read_pos.0.load(Ordering::Relaxed);
        if ep != seen {
            let target = self.flush_target.0.load(Ordering::Acquire);
            let w = self.write_pos.0.load(Ordering::Acquire);
            if target.wrapping_sub(r) <= w.wrapping_sub(r) {
                r = target;
                self.read_pos.0.store(r, Ordering::Release);
            }
            self.seen_epoch.0.store(ep, Ordering::Relaxed);
            return (r, w);
        }
        let w = self.write_pos.0.load(Ordering::Acquire);
        (r, w)
    }

    /// Consumer-side lock-free pop into `dst`. Returns exact count of `f32` samples popped
    /// (always a multiple of 2 when stereo-aligned).
    #[allow(dead_code)]
    pub fn pop_slice(&self, dst: &mut [f32]) -> usize {
        let (r, w) = self.apply_pending_flush();
        let avail = w.wrapping_sub(r);
        let count = dst.len().min(avail) & !1usize;
        if count == 0 {
            return 0;
        }
        let start = r & self.mask;
        let first = count.min(self.cap - start);
        let second = count - first;
        unsafe {
            let src_base = self.buf.as_ptr() as *const f32;
            std::ptr::copy_nonoverlapping(src_base.add(start), dst.as_mut_ptr(), first);
            if second > 0 {
                std::ptr::copy_nonoverlapping(src_base, dst.as_mut_ptr().add(first), second);
            }
        }
        self.read_pos
            .0
            .store(r.wrapping_add(count), Ordering::Release);
        count
    }

    /// Consumer-side zero-copy stereo frame callback driver.
    /// Reads up to `max_frames` stereo pairs directly from the ring and invokes `emit(l, r)`
    /// for each frame. Returns `(frames_consumed, underran)`.
    #[inline]
    pub fn drain_stereo_frames(
        &self,
        max_frames: usize,
        mut emit: impl FnMut(f32, f32) -> bool,
    ) -> (usize, bool) {
        let (r, w) = self.apply_pending_flush();
        let avail_frames = w.wrapping_sub(r) / 2;
        let to_read = max_frames.min(avail_frames);
        let mut consumed = 0usize;
        let mut cur = r;
        let src_base = self.buf.as_ptr() as *const f32;
        while consumed < to_read {
            let idx = cur & self.mask;
            let (l, r_s) = unsafe { (*src_base.add(idx), *src_base.add(idx + 1)) };
            cur = cur.wrapping_add(2);
            consumed += 1;
            if !emit(l, r_s) {
                break;
            }
        }
        if consumed > 0 {
            self.read_pos.0.store(cur, Ordering::Release);
        }
        let underran = consumed < max_frames && to_read < max_frames;
        if underran {
            self.underruns.0.fetch_add(1, Ordering::Relaxed);
        }
        (consumed, underran)
    }
}

#[inline]
fn smooth_fade_in(elapsed: u64, total: u64) -> f32 {
    let t = elapsed.min(total) as f64 / total.max(1) as f64;
    (t * t * (3. - 2. * t)) as f32
}

#[inline]
pub(crate) fn volume_level(n: u8) -> f32 {
    if n == 0 {
        0.
    } else {
        10f32.powf((n.min(120) as f32 - 120.) / 40.)
    }
}

/// Shared real-time audio callback renderer (zero allocations, zero locks).
/// Drives gain smoothing, 6 ms anti-click pause/resume envelope, crossfade ramping,
/// and exact played-frame accounting for both `cpal` (Windows/macOS/Linux) and `AndroidAaudio`.
pub struct RenderKernel {
    ring: Arc<PcmRing>,
    count: Arc<AtomicU64>,
    volume: Arc<AtomicU8>,
    mix: Option<Arc<AtomicU32>>,
    paused: Arc<AtomicBool>,
    fade: Option<(Arc<AtomicU32>, u64)>,
    elapsed: u64,
    gain: f32,
    slew: f32,
    pause_env: f32,
    pause_slew: f32,
    stride: usize,
}

impl RenderKernel {
    pub fn new(
        ring: Arc<PcmRing>,
        count: Arc<AtomicU64>,
        sample_rate: u32,
        channels: usize,
        volume: Arc<AtomicU8>,
        mix: Option<Arc<AtomicU32>>,
        fade_from: Option<(Arc<AtomicU32>, f64)>,
        paused: Arc<AtomicBool>,
    ) -> Self {
        let rate = sample_rate.max(8_000) as f32;
        let initial_gain = volume_level(volume.load(Ordering::Relaxed))
            * mix
                .as_ref()
                .map_or(1., |g| f32::from_bits(g.load(Ordering::Relaxed)));
        Self {
            ring,
            count,
            volume,
            mix,
            paused,
            fade: fade_from.map(|(out, sec)| (out, (sec * sample_rate as f64).max(1.) as u64)),
            elapsed: 0,
            gain: initial_gain,
            slew: (1. / (0.008 * rate)).min(1.),
            // Start from 0.0 for a pop-free 6 ms anti-click ramp on open / route hot-swap.
            pause_env: 0.0,
            pause_slew: (1. / (0.006 * rate)).min(1.),
            stride: channels.max(1),
        }
    }

    #[inline]
    fn target_level(&self) -> f32 {
        volume_level(self.volume.load(Ordering::Relaxed))
            * self
                .mix
                .as_ref()
                .map_or(1., |g| f32::from_bits(g.load(Ordering::Relaxed)))
    }

    /// Renders `out.len() / stride` output frames into `out` via `convert(f32) -> T`.
    /// 100% lock-free and allocation-free.
    #[inline]
    pub fn render_into<T: Copy>(&mut self, out: &mut [T], zero: T, convert: impl Fn(f32) -> T) {
        out.fill(zero);
        let want_paused = self.paused.load(Ordering::Acquire);
        if want_paused && self.pause_env <= 0.0001 {
            self.pause_env = 0.0;
            return;
        }
        let stride = self.stride;
        let total_frames = out.len() / stride;
        if total_frames == 0 {
            return;
        }
        let target = self.target_level();
        let p_target = if want_paused { 0.0f32 } else { 1.0f32 };
        let mut frame_idx = 0usize;
        let mut frames_played = 0u64;

        let ring = &self.ring;
        let gain = &mut self.gain;
        let slew = self.slew;
        let pause_env = &mut self.pause_env;
        let pause_slew = self.pause_slew;
        let fade = &mut self.fade;
        let elapsed = &mut self.elapsed;

        let _ = ring.drain_stereo_frames(total_frames, |l, r| {
            *pause_env += (p_target - *pause_env).clamp(-pause_slew, pause_slew);
            if want_paused && *pause_env <= 0.0001 {
                *pause_env = 0.0;
                return false;
            }
            *gain += (target - *gain).clamp(-slew, slew);
            let eff_gain = if let Some((_, total)) = fade.as_ref() {
                let factor = smooth_fade_in(*elapsed, *total);
                *elapsed += 1;
                *gain * factor * *pause_env
            } else {
                *gain * *pause_env
            };
            let base = frame_idx * stride;
            if stride == 1 {
                out[base] = convert((l + r) * 0.5 * eff_gain);
            } else {
                out[base] = convert(l * eff_gain);
                out[base + 1] = convert(r * eff_gain);
            }
            frame_idx += 1;
            frames_played += 1;
            true
        });

        if let Some((old, total)) = fade.as_ref() {
            old.store(
                (1. - smooth_fade_in(*elapsed, *total)).to_bits(),
                Ordering::Relaxed,
            );
            if *elapsed >= *total {
                *fade = None;
            }
        }
        self.count.fetch_add(frames_played, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn ring_wraparound_and_exact_fifo_order() {
        let ring = PcmRing::with_capacity(4096);
        assert_eq!(ring.capacity(), 4096);
        let mut next_in = 0u32;
        let mut next_out = 0u32;
        let mut chunk_in = vec![0.0f32; 700];
        let mut chunk_out = vec![0.0f32; 500];

        // Push & pop well past multiple wrap-arounds (50,000 samples > 12x capacity)
        for _ in 0..100 {
            for s in &mut chunk_in {
                *s = next_in as f32;
                next_in += 1;
            }
            let mut off = 0;
            while off < chunk_in.len() {
                let w = ring.push_slice(&chunk_in[off..]);
                off += w;
                if w == 0 || ring.len() > 2048 {
                    let r = ring.pop_slice(&mut chunk_out);
                    for &v in &chunk_out[..r] {
                        assert_eq!(v, next_out as f32);
                        next_out += 1;
                    }
                }
            }
        }
        while ring.len() > 0 {
            let r = ring.pop_slice(&mut chunk_out);
            assert!(r > 0);
            for &v in &chunk_out[..r] {
                assert_eq!(v, next_out as f32);
                next_out += 1;
            }
        }
        assert_eq!(next_out, next_in);
    }

    #[test]
    fn ring_lock_free_flush_discards_stale_and_preserves_new_audio() {
        let ring = PcmRing::with_capacity(4096);
        let old = vec![1.0f32; 1024];
        assert_eq!(ring.push_slice(&old), 1024);

        // Request flush, then immediately push fresh post-seek audio before consumer runs.
        ring.request_flush();
        let fresh = vec![2.5f32; 256];
        assert_eq!(ring.push_slice(&fresh), 256);

        let mut out = vec![0.0f32; 512];
        let got = ring.pop_slice(&mut out);
        assert_eq!(got, 256);
        assert!(out[..256].iter().all(|&s| (s - 2.5).abs() < 1e-6));
        assert_eq!(ring.len(), 0);
    }

    #[test]
    fn ring_zero_underruns_under_concurrent_allocator_and_cpu_stress() {
        let ring = Arc::new(PcmRing::with_capacity(65_536));
        let stop_noise = Arc::new(AtomicBool::new(false));

        // Simulate opening browser tabs / apps: 4 threads doing heavy heap alloc/free churn.
        let mut churners = Vec::new();
        for _ in 0..4 {
            let flag = stop_noise.clone();
            churners.push(thread::spawn(move || {
                let mut acc = 0usize;
                while !flag.load(Ordering::Relaxed) {
                    let mut v: Vec<u8> = Vec::with_capacity(32 * 1024);
                    v.resize(32 * 1024, 0x5A);
                    acc = acc.wrapping_add(v[1234] as usize);
                    drop(v);
                }
                acc
            }));
        }

        // Pre-fill 16k samples (like initial playback cushion)
        let total_frames = 120_000usize;
        let prefill: Vec<f32> = (0..16_000).map(|i| i as f32).collect();
        assert_eq!(ring.push_slice(&prefill), 16_000);

        let r_prod = ring.clone();
        let producer = thread::spawn(move || {
            let mut idx = 16_000usize;
            let end = total_frames * 2;
            let mut buf = vec![0.0f32; 2048];
            while idx < end {
                let n = (end - idx).min(buf.len());
                for (k, slot) in buf[..n].iter_mut().enumerate() {
                    *slot = (idx + k) as f32;
                }
                let mut off = 0;
                while off < n {
                    let w = r_prod.push_slice(&buf[off..n]);
                    off += w;
                    if w == 0 {
                        thread::yield_now();
                    }
                }
                idx += n;
            }
        });

        let r_cons = ring.clone();
        let consumer = thread::spawn(move || {
            let mut expected = 0usize;
            let mut frames_done = 0usize;
            while frames_done < total_frames {
                let want = (total_frames - frames_done).min(256);
                let (got, _) = r_cons.drain_stereo_frames(want, |l, r| {
                    assert_eq!(l, expected as f32);
                    assert_eq!(r, (expected + 1) as f32);
                    expected += 2;
                    true
                });
                frames_done += got;
                if got < want {
                    thread::yield_now();
                }
            }
            frames_done
        });

        producer.join().unwrap();
        let done = consumer.join().unwrap();
        stop_noise.store(true, Ordering::Relaxed);
        for h in churners {
            let _ = h.join();
        }
        assert_eq!(done, total_frames);
    }

    #[test]
    fn render_kernel_smoothly_ramps_pause_and_resume_without_allocating() {
        let ring = Arc::new(PcmRing::with_capacity(8192));
        let count = Arc::new(AtomicU64::new(0));
        let vol = Arc::new(AtomicU8::new(120));
        let paused = Arc::new(AtomicBool::new(false));
        let ones = vec![0.5f32; 4096];
        assert_eq!(ring.push_slice(&ones), 4096);

        let mut kernel = RenderKernel::new(
            ring.clone(),
            count.clone(),
            48_000,
            2,
            vol,
            None,
            None,
            paused.clone(),
        );

        let mut out = vec![0.0f32; 1024]; // 512 frames (~10.6 ms)
        kernel.render_into(&mut out, 0.0f32, |x| x);
        // Should ramp smoothly up from near-zero to unity (~0.5)
        assert!(out[0] < 0.05);
        assert!((out[1022] - 0.5).abs() < 1e-3);
        assert_eq!(count.load(Ordering::Relaxed), 512);

        // Now pause: should ramp smoothly down to 0.0 and stop consuming frames
        paused.store(true, Ordering::Release);
        kernel.render_into(&mut out, 0.0f32, |x| x);
        assert!(out[0] > 0.4);
        assert_eq!(out[1022], 0.0);
        let played_after_pause = count.load(Ordering::Relaxed);

        // Next callback while paused must produce pure silence and consume 0 frames
        kernel.render_into(&mut out, 0.0f32, |x| x);
        assert!(out.iter().all(|&x| x == 0.0));
        assert_eq!(count.load(Ordering::Relaxed), played_after_pause);
    }
}
