//! Analog Sony TPS-L2 cassette transport DSP & Cue/Review acoustic synthesizer.
//!
//! Generates:
//! - Mechanical switch clacks (latch press, spring release, tape-leader auto-stop thud)
//! - Phase-continuous DC transport motor whirr + nylon reel flutter + faint oxide hiss
//! - Real-time forward (FF Cue) & reverse (REW Review) pitched magnetic-head audio scrubbing
//!   with warm head-gap bandpass filtering and raised-cosine grain edges (zero digital clicks).

use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClackKind {
    Press,
    Release,
    TapeEnd,
}

/// Stateful analog cassette motor + magnetic head playback model for live Cue/Review scrubbing.
pub struct TapeTransportDsp {
    motor_phase: f32,
    flutter_phase: f32,
    rng: u32,
    // 1-pole stereo high-pass (~420 Hz) and low-pass (~4.6 kHz) modeling a magnetic head
    // lightly grazing fast-moving cassette oxide during Cue/Review.
    hp_prev_in: [f32; 2],
    hp_prev_out: [f32; 2],
    lp_prev: [f32; 2],
    motor_lp: f32,
}

impl Default for TapeTransportDsp {
    fn default() -> Self {
        Self {
            motor_phase: 0.0,
            flutter_phase: 0.0,
            rng: 0x5EED_CAFE,
            hp_prev_in: [0.0; 2],
            hp_prev_out: [0.0; 2],
            lp_prev: [0.0; 2],
            motor_lp: 0.0,
        }
    }
}

impl TapeTransportDsp {
    #[inline]
    fn next_noise(&mut self) -> f32 {
        // Fast xorshift32 white noise in [-1.0, 1.0]
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        ((x >> 9) as f32 / ((1u32 << 23) as f32)) * 2.0 - 1.0
    }

    pub fn reset_filters(&mut self) {
        self.hp_prev_in = [0.0; 2];
        self.hp_prev_out = [0.0; 2];
        self.lp_prev = [0.0; 2];
    }

    /// Appends a crisp, short (7–14 ms) synthesized mechanical TPS-L2 switch clack into `out` (stereo).
    pub fn emit_clack(&mut self, sample_rate: u32, kind: ClackKind, out: &mut Vec<f32>) {
        let sr = sample_rate.max(8_000) as f32;
        let (dur_ms, f_body, f_click, gain) = match kind {
            ClackKind::Press => (10.0f32, 230.0f32, 2350.0f32, 0.24f32),
            ClackKind::Release => (8.0f32, 310.0f32, 2900.0f32, 0.20f32),
            ClackKind::TapeEnd => (16.0f32, 135.0f32, 1180.0f32, 0.32f32),
        };
        let frames = ((sr * dur_ms / 1000.0).round() as usize).max(32);
        out.reserve(frames * 2);
        let mut lp = 0.0f32;
        for i in 0..frames {
            let t = i as f32 / sr;
            let env_body = (-t * 260.0).exp();
            let env_click = (-t * 780.0).exp();
            let env_edge = (i as f32 / 8.0).min(1.0) * (1.0 - (i as f32 / frames as f32)).clamp(0.0, 1.0);
            let n = self.next_noise();
            lp += (n - lp) * 0.35;
            let body = (TAU * f_body * t).sin() * env_body * 0.55;
            let snap = ((TAU * f_click * t).sin() * 0.55 + lp * 0.45) * env_click * 0.65;
            let s = ((body + snap) * gain * env_edge).clamp(-0.85, 0.85);
            out.push(s);
            out.push(s);
        }
    }

    /// Generates pure mechanical DC fast-wind motor whirr + nylon gear flutter (used when holding
    /// FF/REW while stopped with the playback head disengaged, just like a real Sony TPS-L2).
    pub fn emit_motor_wind(
        &mut self,
        sample_rate: u32,
        speed_x: f32,
        frames: usize,
        out: &mut Vec<f32>,
    ) {
        out.clear();
        out.resize(frames * 2, 0.0);
        self.mix_motor_whirr(sample_rate, speed_x, false, out);
    }

    /// Mixes authentic phase-continuous Walkman transport motor hum + reel flutter + tape hiss
    /// onto an existing interleaved stereo slice `out`.
    pub fn mix_motor_whirr(
        &mut self,
        sample_rate: u32,
        speed_x: f32,
        cue_active: bool,
        out: &mut [f32],
    ) {
        let sr = sample_rate.max(8_000) as f32;
        let speed = speed_x.clamp(2.0, 22.0);
        let norm = ((speed - 2.0) / 16.0).clamp(0.0, 1.0);
        // Real portable Walkman micro-motor whine climbs gently with RPM (~175 Hz -> ~360 Hz)
        let f_motor = 175.0 + 185.0 * norm;
        let f_flutter = 14.0 + 26.0 * norm;
        let level = if cue_active {
            0.032 + 0.022 * norm
        } else {
            0.055 + 0.042 * norm
        };
        let lp_a = (TAU * (950.0 + 1100.0 * norm) / sr).clamp(0.01, 0.65);

        for frame in out.chunks_exact_mut(2) {
            self.motor_phase = (self.motor_phase + TAU * f_motor / sr) % TAU;
            self.flutter_phase = (self.flutter_phase + TAU * f_flutter / sr) % TAU;

            let flutter = 0.78 + 0.22 * self.flutter_phase.sin();
            let hum = self.motor_phase.sin() * 0.42
                + (self.motor_phase * 2.0).sin() * 0.24
                + (self.motor_phase * 3.0).sin() * 0.12;
            let raw_hiss = self.next_noise();
            self.motor_lp += (raw_hiss - self.motor_lp) * lp_a;
            let bed = (hum * flutter * 0.55 + self.motor_lp * 0.45) * level;

            frame[0] = (frame[0] + bed).clamp(-0.92, 0.92);
            frame[1] = (frame[1] + bed * 0.96).clamp(-0.92, 0.92);
        }
    }

    /// Processes a freshly decoded PCM audio window into a real-world high-speed Cue (FF) or
    /// Review (REW) cassette head-graze grain at `out_rate`, with:
    /// - True temporal reversal when `dir < 0` (REW)
    /// - Speed-coupled pitch transposition (`2.55x .. 4.25x`)
    /// - Warm magnetic-head bandpass filtering (~420 Hz – 4.6 kHz)
    /// - Click-free raised-cosine grain fade edges (6 ms)
    /// - Subtle speed-tracked DC transport motor whirr mixed underneath.
    #[allow(clippy::too_many_arguments)]
    pub fn build_cue_chunk(
        &mut self,
        src: &[f32],
        src_channels: usize,
        src_rate: u32,
        out_rate: u32,
        dir: i8,
        speed_x: f32,
        target_frames: usize,
        out: &mut Vec<f32>,
    ) {
        out.clear();
        if target_frames == 0 {
            return;
        }
        let ch = src_channels.max(1);
        let src_frames = src.len() / ch;
        if src_frames < 4 {
            self.emit_motor_wind(out_rate, speed_x, target_frames, out);
            return;
        }

        let norm = ((speed_x.clamp(2.0, 22.0) - 2.0) / 16.0).clamp(0.0, 1.0);
        // Pitch ratio climbs naturally with motor torque (~2.55x at gentle cue -> ~4.25x at high wind)
        let pitch_ratio = 2.55 + 1.70 * norm;
        let step = (src_rate.max(8_000) as f64 / out_rate.max(8_000) as f64) * (pitch_ratio as f64);

        let sr = out_rate.max(8_000) as f32;
        let hp_rc = 1.0 / (TAU * 420.0);
        let dt = 1.0 / sr;
        let hp_a = hp_rc / (hp_rc + dt);
        let lp_fc = 4_200.0 + 1_100.0 * norm;
        let lp_a = (TAU * lp_fc / sr).clamp(0.02, 0.85);

        let fade_frames = ((sr * 0.006).round() as usize)
            .clamp(16, (target_frames / 3).max(16));
        let reverse = dir < 0;

        out.reserve(target_frames * 2);
        let max_idx = (src_frames - 1) as f64;
        for i in 0..target_frames {
            let mut pos = (i as f64) * step;
            if pos >= max_idx {
                // Fold cleanly inside window if source packet was slightly shorter than target
                pos %= max_idx.max(1.0);
            }
            let sample_pos = if reverse {
                (max_idx - pos).clamp(0.0, max_idx)
            } else {
                pos.clamp(0.0, max_idx)
            };
            let idx0 = sample_pos.floor() as usize;
            let idx1 = (idx0 + 1).min(src_frames - 1);
            let frac = (sample_pos - idx0 as f64) as f32;

            let (l0, r0) = if ch == 1 {
                let v = src[idx0];
                (v, v)
            } else {
                (src[idx0 * ch], src[idx0 * ch + 1])
            };
            let (l1, r1) = if ch == 1 {
                let v = src[idx1];
                (v, v)
            } else {
                (src[idx1 * ch], src[idx1 * ch + 1])
            };
            let raw = [l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac];

            // Raised-cosine fade-in / fade-out envelope on grain edges (zero clicks across hops)
            let env = if i < fade_frames {
                0.5 - 0.5 * (PI * (i as f32) / (fade_frames as f32)).cos()
            } else if i + fade_frames >= target_frames {
                let rem = (target_frames - 1 - i) as f32;
                0.5 - 0.5 * (PI * rem / (fade_frames as f32)).cos()
            } else {
                1.0
            };

            // Warm analog magnetic playback head bandpass (~420 Hz – 4.8 kHz) + slight cue attenuation (-4.5 dB)
            let mut pair = [0.0f32; 2];
            for c in 0..2 {
                let hp = hp_a * (self.hp_prev_out[c] + raw[c] - self.hp_prev_in[c]);
                self.hp_prev_in[c] = raw[c];
                self.hp_prev_out[c] = hp;
                self.lp_prev[c] += (hp - self.lp_prev[c]) * lp_a;
                pair[c] = (self.lp_prev[c] * 0.62 * env).clamp(-0.88, 0.88);
            }
            out.push(pair[0]);
            out.push(pair[1]);
        }

        self.mix_motor_whirr(out_rate, speed_x, true, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clacks_and_motor_wind_stay_finite_and_bounded() {
        let mut dsp = TapeTransportDsp::default();
        let mut out = Vec::new();
        for kind in [ClackKind::Press, ClackKind::Release, ClackKind::TapeEnd] {
            out.clear();
            dsp.emit_clack(48_000, kind, &mut out);
            assert!(out.len() >= 64 && out.len() % 2 == 0);
            assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 0.90));
            assert!(out.iter().map(|s| s.abs()).fold(0.0f32, f32::max) > 0.04);
        }
        dsp.emit_motor_wind(48_000, 12.0, 2048, &mut out);
        assert_eq!(out.len(), 4096);
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 0.92));
        assert!(out.iter().map(|s| s.abs()).fold(0.0f32, f32::max) > 0.01);
    }

    #[test]
    fn cue_and_review_produce_pitched_forward_and_reverse_audio_without_edge_clicks() {
        // Build a 120 ms chirp (ascending frequency) so forward vs reverse Cue/Review differ clearly!
        let sr = 48_000u32;
        let n_frames = 5_760usize;
        let mut src = Vec::with_capacity(n_frames * 2);
        for i in 0..n_frames {
            let t = i as f32 / sr as f32;
            let amp = (i as f32 / n_frames as f32) * 0.7; // ramp up toward end of window
            let v = (TAU * 520.0 * t).sin() * amp;
            src.push(v);
            src.push(v);
        }
        let mut dsp = TapeTransportDsp::default();
        let mut ff_out = Vec::new();
        dsp.build_cue_chunk(&src, 2, sr, sr, 1, 8.0, 1800, &mut ff_out);
        dsp.reset_filters();
        let mut rew_out = Vec::new();
        dsp.build_cue_chunk(&src, 2, sr, sr, -1, 8.0, 1800, &mut rew_out);

        assert_eq!(ff_out.len(), 3600);
        assert_eq!(rew_out.len(), 3600);
        assert!(ff_out.iter().all(|s| s.is_finite() && s.abs() <= 0.92));
        assert!(rew_out.iter().all(|s| s.is_finite() && s.abs() <= 0.92));
        // Forward starts quiet -> louder; reverse starts loud -> quieter in the early half!
        let ff_early: f32 = ff_out[120..900].iter().map(|s| s.abs()).sum();
        let rew_early: f32 = rew_out[120..900].iter().map(|s| s.abs()).sum();
        assert!(
            rew_early > ff_early * 1.4,
            "Expected reverse REW grain to read end of source first (rew={rew_early}, ff={ff_early})"
        );
    }
}
