//! Native Rust Walkman Sound Adjustment DSP engine.
//! State machine, preset curves, and mode taxonomy match Sony Sound Adjustment v3.0.2;
//! all signal-processing algorithms are clean, original real-time Rust implementations
//! with f64 filter states, zero-click live reconfiguration, and bit-exact Direct Source bypass.

pub const HZ: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

/// Exact Sony Walkman NW-A300 10-band EQ presets (half-dB steps from MockAudioManagerAccess).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EqPreset {
    #[default]
    Off = 0,
    Bright = 1,
    Excited = 2,
    Mellow = 3,
    Relaxed = 4,
    Vocal = 5,
    Custom1 = 6,
    Custom2 = 7,
}

impl EqPreset {
    pub const ALL: [Self; 8] = [
        Self::Off,
        Self::Bright,
        Self::Excited,
        Self::Mellow,
        Self::Relaxed,
        Self::Vocal,
        Self::Custom1,
        Self::Custom2,
    ];
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Off)
    }
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Flat",
            Self::Bright => "Bright",
            Self::Excited => "Excited",
            Self::Mellow => "Mellow",
            Self::Relaxed => "Relaxed",
            Self::Vocal => "Vocal",
            Self::Custom1 => "Custom 1",
            Self::Custom2 => "Custom 2",
        }
    }
    pub fn is_custom(self) -> bool {
        matches!(self, Self::Custom1 | Self::Custom2)
    }
    /// Factory Sony Walkman 10-band dB curve (None for Custom 1 / Custom 2).
    pub fn factory_bands(self) -> Option<[f32; 10]> {
        match self {
            Self::Off => Some([0.0; 10]),
            Self::Bright => Some([4.0, 4.0, 0.0, 0.0, 0.0, 2.0, 5.0, 3.0, 1.0, 0.0]),
            Self::Excited => Some([10.0, 10.0, 10.0, 6.0, -3.0, 0.0, 1.0, 4.0, 5.0, 9.0]),
            Self::Mellow => Some([0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 0.0, 0.0, -1.0, 0.0]),
            Self::Relaxed => Some([2.0, 3.0, 1.0, -2.0, -2.0, 0.0, 1.5, 0.0, 0.0, 5.0]),
            Self::Vocal => Some([0.0, 0.0, 1.0, 1.0, 3.0, 3.0, 1.0, 1.0, 1.0, -2.0]),
            Self::Custom1 | Self::Custom2 => None,
        }
    }
}

/// All 6 Sony Walkman NW-A300 DC Phase Linearizer filter types (`dc_phase_linearizer_filter_type_array`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DcPhaseType {
    ALow = 0,
    #[default]
    AStandard = 1,
    AHigh = 2,
    BLow = 3,
    BStandard = 4,
    BHigh = 5,
}

impl DcPhaseType {
    pub const ALL: [Self; 6] = [
        Self::ALow,
        Self::AStandard,
        Self::AHigh,
        Self::BLow,
        Self::BStandard,
        Self::BHigh,
    ];
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::AStandard)
    }
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::ALow => "Type A LOW",
            Self::AStandard => "Type A STANDARD",
            Self::AHigh => "Type A HIGH",
            Self::BLow => "Type B LOW",
            Self::BStandard => "Type B STANDARD",
            Self::BHigh => "Type B HIGH",
        }
    }
    pub fn short_label(self) -> &'static str {
        match self {
            Self::ALow => "A · Low",
            Self::AStandard => "A · Std",
            Self::AHigh => "A · High",
            Self::BLow => "B · Low",
            Self::BStandard => "B · Std",
            Self::BHigh => "B · High",
        }
    }
    /// Corner frequency (Hz) and cascaded all-pass stages (1 = Type A, 2 = Type B).
    pub fn params(self) -> (f64, usize) {
        match self {
            Self::ALow => (32.0, 1),
            Self::AStandard => (64.0, 1),
            Self::AHigh => (108.0, 1),
            Self::BLow => (32.0, 2),
            Self::BStandard => (64.0, 2),
            Self::BHigh => (108.0, 2),
        }
    }
}

/// All 4 Sony Walkman NW-A300 Vinyl Processor modes (`vinyl_processor_type_array`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VinylMode {
    #[default]
    Standard = 0,
    ArmResonance = 1,
    Turntable = 2,
    SurfaceNoise = 3,
}

impl VinylMode {
    pub const ALL: [Self; 4] = [
        Self::Standard,
        Self::ArmResonance,
        Self::Turntable,
        Self::SurfaceNoise,
    ];
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Standard)
    }
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::ArmResonance => "Arm resonance",
            Self::Turntable => "Turntable",
            Self::SurfaceNoise => "Surface noise",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effects {
    pub eq_on: bool,
    pub dsee_ultimate: bool,
    pub dc_phase_on: bool,
    pub dc_phase_type: DcPhaseType,
    pub normalize: bool,
    pub vinyl_on: bool,
    pub vinyl_mode: VinylMode,
    pub clear_audio_plus: bool,
    pub dsd_remastering: bool,
    pub listening: usize,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            eq_on: false,
            dsee_ultimate: false,
            dc_phase_on: false,
            dc_phase_type: DcPhaseType::AStandard,
            normalize: false,
            vinyl_on: false,
            vinyl_mode: VinylMode::Standard,
            clear_audio_plus: false,
            dsd_remastering: false,
            listening: 0,
        }
    }
}

impl Effects {
    pub fn any_dsp_enabled(self, bands: [f32; 10]) -> bool {
        self.clear_audio_plus
            || self.dsd_remastering
            || self.dsee_ultimate
            || self.dc_phase_on
            || self.normalize
            || self.vinyl_on
            || self.listening != 0
            || (self.eq_on && bands.iter().any(|&b| b.abs() > 0.01))
    }
    pub fn active_mode_tag(self, direct: bool) -> &'static str {
        if direct {
            "Direct"
        } else if self.dsd_remastering {
            "DSD Remastering"
        } else if self.clear_audio_plus {
            "ClearAudio+"
        } else {
            "DSP"
        }
    }
}

/// Complete live-swappable Sound Adjustment configuration snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveConfig {
    pub direct: bool,
    pub bands: [f32; 10],
    pub fx: Effects,
}

impl Default for LiveConfig {
    fn default() -> Self {
        Self {
            direct: true,
            bands: [0.0; 10],
            fx: Effects::default(),
        }
    }
}

/// Signature ClearAudio+ 10-band clarity curve (subtle V-balanced presence).
const CLEAR_AUDIO_EQ: [f32; 10] = [2.0, 1.5, 0.0, -0.5, 0.5, 1.5, 2.0, 2.5, 2.0, 1.5];

/// Transposed Direct Form II biquad in f64 for rock-solid precision up to 384 kHz.
#[derive(Clone, Copy, Debug, Default)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: [f64; 2],
    z2: [f64; 2],
    active: bool,
}

impl Biquad {
    fn identity() -> Self {
        Self {
            b0: 1.0,
            ..Default::default()
        }
    }
    fn set_peaking(&mut self, hz: f64, rate: f64, db: f64, q: f64) {
        if db.abs() < 0.01 || hz >= rate * 0.48 || hz <= 1.0 {
            self.active = false;
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            return;
        }
        let a = 10f64.powf(db / 40.0);
        let w = std::f64::consts::TAU * hz / rate;
        let alpha = w.sin() / (2.0 * q);
        let cos_w = w.cos();
        let norm = 1.0 + alpha / a;
        self.b0 = (1.0 + alpha * a) / norm;
        self.b1 = (-2.0 * cos_w) / norm;
        self.b2 = (1.0 - alpha * a) / norm;
        self.a1 = (-2.0 * cos_w) / norm;
        self.a2 = (1.0 - alpha / a) / norm;
        self.active = true;
    }
    fn set_highpass(&mut self, hz: f64, rate: f64, q: f64) {
        let f = hz.clamp(10.0, rate * 0.45);
        let w = std::f64::consts::TAU * f / rate;
        let alpha = w.sin() / (2.0 * q);
        let cos_w = w.cos();
        let norm = 1.0 + alpha;
        self.b0 = ((1.0 + cos_w) * 0.5) / norm;
        self.b1 = -(1.0 + cos_w) / norm;
        self.b2 = ((1.0 + cos_w) * 0.5) / norm;
        self.a1 = (-2.0 * cos_w) / norm;
        self.a2 = (1.0 - alpha) / norm;
        self.active = true;
    }
    fn set_lowpass(&mut self, hz: f64, rate: f64, q: f64) {
        let f = hz.clamp(10.0, rate * 0.46);
        let w = std::f64::consts::TAU * f / rate;
        let alpha = w.sin() / (2.0 * q);
        let cos_w = w.cos();
        let norm = 1.0 + alpha;
        self.b0 = ((1.0 - cos_w) * 0.5) / norm;
        self.b1 = (1.0 - cos_w) / norm;
        self.b2 = ((1.0 - cos_w) * 0.5) / norm;
        self.a1 = (-2.0 * cos_w) / norm;
        self.a2 = (1.0 - alpha) / norm;
        self.active = true;
    }
    #[inline]
    fn tick(&mut self, ch: usize, x: f64) -> f64 {
        if !self.active {
            return x;
        }
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct Chain {
    rate: u32,
    cfg: LiveConfig,
    /// Smooth 10ms crossfade between bypassed dry and processed wet audio (eliminates toggle pops).
    wet_mix: f32,
    mix_slew: f32,

    // 10-band EQ (used for Normal EQ and ClearAudio+ clarity curve)
    eq: [Biquad; 10],
    eq_headroom: f64,

    // DSEE Ultimate adaptive HF harmonic & transient restorer
    dsee_hp_in: Biquad,
    dsee_hp_air: Biquad,
    dsee_env_fast: f64,
    dsee_env_slow: f64,
    dsee_fast_c: f64,
    dsee_slow_c: f64,

    // DC Phase Linearizer (up to 2 cascaded 1st-order all-pass stages in f64)
    ap_a: f64,
    ap_stages: usize,
    ap_state: [[f64; 2]; 2],

    // Dynamic Normalizer
    mean: f64,
    norm_gain: f64,
    env_c: f64,
    attack_c: f64,
    release_c: f64,

    // Vinyl Processor
    bass: [f64; 2],
    slow: [f64; 2],
    lp_c: f64,
    sub_c: f64,
    vinyl_gate: f64,
    pink: [f64; 3],
    noise: u32,

    // ClearAudio+ VPT Studio stage side high-pass
    vpt_side_hp: Biquad,

    // DSD Remastering: 2x oversampled 2nd-order noise-shaped Sigma-Delta + analog reconstruction LPF
    dsd_prev_in: [f64; 2],
    dsd_int1: [f64; 2],
    dsd_int2: [f64; 2],
    dsd_last_q: [f64; 2],
    dsd_lpf1: Biquad,
    dsd_lpf2: Biquad,
}

impl Chain {
    pub fn new(rate: u32, cfg: LiveConfig) -> Self {
        let f = rate.max(8000) as f64;
        let coeff = |hz: f64| 1.0 - (-std::f64::consts::TAU * hz / f).exp();
        let initial_wet = if cfg.direct || !cfg.fx.any_dsp_enabled(cfg.bands) {
            0.0
        } else {
            1.0
        };
        let mut s = Self {
            rate: rate.max(8000),
            cfg,
            wet_mix: initial_wet,
            mix_slew: (1.0 / (0.012 * f as f32)).min(1.0),

            eq: [Biquad::identity(); 10],
            eq_headroom: 1.0,

            dsee_hp_in: Biquad::identity(),
            dsee_hp_air: Biquad::identity(),
            dsee_env_fast: 0.0,
            dsee_env_slow: 0.0,
            dsee_fast_c: coeff(45.0),
            dsee_slow_c: coeff(3.5),

            ap_a: 0.0,
            ap_stages: 1,
            ap_state: [[0.0; 2]; 2],

            mean: 0.015,
            norm_gain: 1.0,
            env_c: coeff(0.85),
            attack_c: coeff(6.5),
            release_c: coeff(0.22),

            bass: [0.0; 2],
            slow: [0.0; 2],
            lp_c: coeff(130.0),
            sub_c: coeff(38.0),
            vinyl_gate: 0.0,
            pink: [0.0; 3],
            noise: 8753,

            vpt_side_hp: Biquad::identity(),

            dsd_prev_in: [0.0; 2],
            dsd_int1: [0.0; 2],
            dsd_int2: [0.0; 2],
            dsd_last_q: [0.0; 2],
            dsd_lpf1: Biquad::identity(),
            dsd_lpf2: Biquad::identity(),
        };
        s.dsee_hp_in.set_highpass(4200.0, f, 0.707);
        s.dsee_hp_air.set_highpass(9500.0, f, 0.707);
        s.vpt_side_hp.set_highpass(180.0, f, 0.707);
        // 2x oversampled analog-style reconstruction low-pass (smooth Bessel-like Q=0.58)
        let os_rate = f * 2.0;
        let lpf_hz = (f * 0.44).min(26000.0);
        s.dsd_lpf1.set_lowpass(lpf_hz, os_rate, 0.58);
        s.dsd_lpf2.set_lowpass(lpf_hz * 1.08, os_rate, 0.58);
        s.apply_coefficients();
        s
    }

    /// Smoothly reconfigure live DSP parameters without dropping filter histories or restarting playback.
    pub fn reconfigure(&mut self, cfg: LiveConfig) {
        if self.cfg == cfg {
            return;
        }
        let reset_dsd = !self.cfg.fx.dsd_remastering && cfg.fx.dsd_remastering;
        self.cfg = cfg;
        if reset_dsd {
            self.dsd_int1 = [0.0; 2];
            self.dsd_int2 = [0.0; 2];
            self.dsd_last_q = [0.0; 2];
        }
        self.apply_coefficients();
    }

    fn apply_coefficients(&mut self) {
        let f = self.rate as f64;
        let (active_bands, eq_enabled) = if self.cfg.fx.clear_audio_plus {
            (CLEAR_AUDIO_EQ, true)
        } else {
            (self.cfg.bands, self.cfg.fx.eq_on)
        };
        let mut max_boost = 0.0f32;
        for (i, &hz) in HZ.iter().enumerate() {
            let db = if eq_enabled {
                active_bands[i].clamp(-10.0, 10.0)
            } else {
                0.0
            };
            max_boost = max_boost.max(db);
            self.eq[i].set_peaking(hz as f64, f, db as f64, 1.41);
        }
        // Gentle automatic headroom protection when large positive EQ boosts are dialed in.
        let cut_db = ((max_boost - 2.0).max(0.0) * 0.42) as f64;
        self.eq_headroom = 10f64.powf(-cut_db / 20.0);

        let (corner, stages) = self.cfg.fx.dc_phase_type.params();
        let k = (std::f64::consts::PI * corner / f).tan();
        self.ap_a = (1.0 - k) / (1.0 + k);
        self.ap_stages = stages;
    }

    pub fn process(&mut self, block: &mut [f32]) {
        let want_wet = if self.cfg.direct || !self.cfg.fx.any_dsp_enabled(self.cfg.bands) {
            0.0f32
        } else {
            1.0f32
        };
        // Bit-exact zero-cost bypass when Direct Source is ON and crossfade has settled.
        if want_wet == 0.0 && self.wet_mix <= 0.0001 {
            self.wet_mix = 0.0;
            return;
        }

        let fx = self.cfg.fx;
        for frame in block.chunks_exact_mut(2) {
            let dry = [frame[0], frame[1]];
            let mut l = dry[0] as f64;
            let mut r = dry[1] as f64;

            if fx.dsd_remastering {
                // Exclusive DSD Remastering Engine:
                // 2x oversampled 2nd-order noise-shaped ΔΣ stage + analog reconstruction LPF.
                let ins = [l, r];
                let mut outs = [0.0f64; 2];
                for ch in 0..2 {
                    let mid_in = 0.5 * (self.dsd_prev_in[ch] + ins[ch]);
                    self.dsd_prev_in[ch] = ins[ch];
                    let mut y = 0.0;
                    for &sample in &[mid_in, ins[ch]] {
                        // Gently scaled input into 2nd-order ΔΣ loop with ultra-fine soft-step quantizer
                        // (32-level noise-shaped analog dither at 2x rate pushes error into ultrasonic band).
                        let err = sample - self.dsd_last_q[ch];
                        self.dsd_int1[ch] = (self.dsd_int1[ch] + 0.5 * err).clamp(-1.5, 1.5);
                        self.dsd_int2[ch] =
                            (self.dsd_int2[ch] + 0.5 * (self.dsd_int1[ch] - self.dsd_last_q[ch]))
                                .clamp(-1.5, 1.5);
                        let q = (self.dsd_int2[ch] * 24.0).round() / 24.0;
                        self.dsd_last_q[ch] = q;
                        let f1 = self.dsd_lpf1.tick(ch, q);
                        y = self.dsd_lpf2.tick(ch, f1);
                    }
                    // Gentle analog linearity warmth
                    outs[ch] = y / (1.0 + 0.012 * y * y);
                }
                l = outs[0];
                r = outs[1];
            } else if fx.clear_audio_plus {
                // Exclusive ClearAudio+ Engine: Sony signature clarity EQ + VPT Studio acoustic stage.
                l *= self.eq_headroom;
                r *= self.eq_headroom;
                for bq in &mut self.eq {
                    l = bq.tick(0, l);
                    r = bq.tick(1, r);
                }
                let mid = (l + r) * 0.5;
                let side = (l - r) * 0.5;
                let side_hi = self.vpt_side_hp.tick(0, side);
                let side_lo = side - side_hi;
                // Keep sub-180 Hz bass tight/centered while gently widening studio air.
                let wide_side = side_lo * 0.96 + side_hi * 1.18;
                l = 0.96 * mid + wide_side;
                r = 0.96 * mid - wide_side;
            } else {
                // Normal Walkman Sound Adjustment stack:
                // 1) 10-Band Equalizer
                if fx.eq_on {
                    l *= self.eq_headroom;
                    r *= self.eq_headroom;
                    for bq in &mut self.eq {
                        l = bq.tick(0, l);
                        r = bq.tick(1, r);
                    }
                }

                // 2) DSEE Ultimate: adaptive upper-band harmonic restoration + transient micro-dynamics
                if fx.dsee_ultimate {
                    let abs_sig = l.abs().max(r.abs());
                    self.dsee_env_fast += self.dsee_fast_c * (abs_sig - self.dsee_env_fast);
                    self.dsee_env_slow += self.dsee_slow_c * (abs_sig - self.dsee_env_slow);
                    // Noise-floor gate: strictly 0 during digital silence.
                    let gate = ((self.dsee_env_slow - 0.0005) / 0.008).clamp(0.0, 1.0);
                    if gate > 0.0 {
                        let transient = ((self.dsee_env_fast - self.dsee_env_slow) * 3.5)
                            .clamp(0.0, 0.14)
                            * gate;
                        let mut chs = [l, r];
                        for (ch, s) in chs.iter_mut().enumerate() {
                            let hi = self.dsee_hp_in.tick(ch, *s);
                            // Musical odd+even soft harmonic synthesis above 8–10 kHz
                            let sat = (hi * 2.1 + 0.35 * hi * hi).tanh() * 0.48 - hi;
                            let air = self.dsee_hp_air.tick(ch, sat);
                            *s = *s * (1.0 + transient * 0.45) + air * (0.28 * gate);
                        }
                        l = chs[0];
                        r = chs[1];
                    }
                }

                // 3) DC Phase Linearizer (Type A: 1-stage / Type B: 2-stage all-pass)
                if fx.dc_phase_on {
                    let mut chs = [l, r];
                    for (ch, s) in chs.iter_mut().enumerate() {
                        let mut x = *s;
                        for st in 0..self.ap_stages {
                            let y = self.ap_a * x + self.ap_state[st][ch];
                            self.ap_state[st][ch] = self.ap_a * y - x;
                            x = y;
                        }
                        *s = x;
                    }
                    l = chs[0];
                    r = chs[1];
                }

                // 4) Dynamic Normalizer (smooth RMS loudness riding with silence return)
                if fx.normalize {
                    let power = (l * l + r * r) * 0.5;
                    self.mean += self.env_c * (power - self.mean);
                    let goal = if self.mean < 1e-6 {
                        1.0
                    } else {
                        (0.125 / (self.mean + 1e-6).sqrt()).clamp(0.30, 2.2)
                    };
                    let rate_c = if goal < self.norm_gain {
                        self.attack_c
                    } else {
                        self.release_c
                    };
                    self.norm_gain += (goal - self.norm_gain) * rate_c;
                    l *= self.norm_gain;
                    r *= self.norm_gain;
                }

                // 5) Vinyl Processor (Standard / Arm resonance / Turntable / Surface noise)
                if fx.vinyl_on {
                    let level = l.abs().max(r.abs());
                    let target_gate = if level > 0.0008 { 1.0 } else { 0.0 };
                    self.vinyl_gate += self.sub_c * (target_gate - self.vinyl_gate);
                    let mut chs = [l, r];
                    for (ch, s) in chs.iter_mut().enumerate() {
                        let mut x = *s;
                        self.bass[ch] += self.lp_c * (x - self.bass[ch]);
                        self.slow[ch] += self.sub_c * (x - self.slow[ch]);
                        x = match fx.vinyl_mode {
                            VinylMode::Standard => 0.975 * x + 0.055 * self.bass[ch],
                            VinylMode::ArmResonance => x + 0.18 * self.slow[ch],
                            VinylMode::Turntable => x + 0.12 * (self.bass[ch] - self.slow[ch]),
                            VinylMode::SurfaceNoise => {
                                self.noise =
                                    self.noise.wrapping_mul(1664525).wrapping_add(1013904223);
                                let white =
                                    (self.noise as i32 as f64) / (i32::MAX as f64);
                                // 3-pole Paul Kellet warm pink filter
                                self.pink[0] = 0.997 * self.pink[0] + white * 0.029;
                                self.pink[1] = 0.985 * self.pink[1] + white * 0.032;
                                self.pink[2] = 0.950 * self.pink[2] + white * 0.048;
                                let pink = self.pink[0] + self.pink[1] + self.pink[2];
                                // Subtle warm vinyl floor gated cleanly during true silence
                                0.98 * x + 0.04 * self.bass[ch] + 0.0014 * pink * self.vinyl_gate
                            }
                        };
                        // Gentle triode / moving-magnet cartridge saturation
                        *s = x / (1.0 + 0.042 * x * x);
                    }
                    // Subtle analog turntable acoustic cohesion
                    if matches!(fx.vinyl_mode, VinylMode::Standard | VinylMode::Turntable) {
                        let (a, b) = (chs[0], chs[1]);
                        chs[0] = a * 0.975 + b * 0.025;
                        chs[1] = b * 0.975 + a * 0.025;
                    }
                    l = chs[0];
                    r = chs[1];
                }

                // 6) Listening Mode (Standard / Background / Cinema)
                if fx.listening != 0 {
                    let mid = (l + r) * 0.5;
                    let side = (l - r) * 0.5;
                    let (m, s) = if fx.listening == 1 {
                        (0.63, 0.32)
                    } else {
                        (0.79, 1.0)
                    };
                    l = m * mid + s * side;
                    r = m * mid - s * side;
                }
            }

            // Soft-knee peak limiter (protects output without harsh clipping)
            let peak = l.abs().max(r.abs());
            if peak > 0.96 {
                let over = peak - 0.96;
                let limited = 0.96 + 0.039 * (over / (over + 0.039));
                let scale = limited / peak;
                l *= scale;
                r *= scale;
            }

            // Smooth crossfade between dry and wet on live toggle
            self.wet_mix += (want_wet - self.wet_mix).clamp(-self.mix_slew, self.mix_slew);
            let w = self.wet_mix;
            let d = 1.0 - w;
            frame[0] = (dry[0] * d + (l as f32) * w).clamp(-1.0, 1.0);
            frame[1] = (dry[1] * d + (r as f32) * w).clamp(-1.0, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_source_is_bit_exact_bypass() {
        let mut a = [-1.0f32, 1.0, 0.23456789, -0.4, 0.0, 0.777123];
        let b = a;
        let cfg = LiveConfig {
            direct: true,
            bands: EqPreset::Excited.factory_bands().unwrap(),
            fx: Effects {
                eq_on: true,
                dsee_ultimate: true,
                dc_phase_on: true,
                dc_phase_type: DcPhaseType::BHigh,
                normalize: true,
                vinyl_on: true,
                vinyl_mode: VinylMode::SurfaceNoise,
                clear_audio_plus: false,
                dsd_remastering: false,
                listening: 2,
            },
        };
        Chain::new(192000, cfg).process(&mut a);
        assert_eq!(a, b);
    }

    #[test]
    fn sony_factory_eq_presets_match_sound_adjustment_apk() {
        assert_eq!(EqPreset::Off.factory_bands().unwrap(), [0.0; 10]);
        assert_eq!(
            EqPreset::Bright.factory_bands().unwrap(),
            [4.0, 4.0, 0.0, 0.0, 0.0, 2.0, 5.0, 3.0, 1.0, 0.0]
        );
        assert_eq!(
            EqPreset::Excited.factory_bands().unwrap(),
            [10.0, 10.0, 10.0, 6.0, -3.0, 0.0, 1.0, 4.0, 5.0, 9.0]
        );
        assert_eq!(
            EqPreset::Mellow.factory_bands().unwrap(),
            [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 0.0, 0.0, -1.0, 0.0]
        );
        assert_eq!(
            EqPreset::Relaxed.factory_bands().unwrap(),
            [2.0, 3.0, 1.0, -2.0, -2.0, 0.0, 1.5, 0.0, 0.0, 5.0]
        );
        assert_eq!(
            EqPreset::Vocal.factory_bands().unwrap(),
            [0.0, 0.0, 1.0, 1.0, 3.0, 3.0, 1.0, 1.0, 1.0, -2.0]
        );
        assert!(EqPreset::Custom1.factory_bands().is_none());
        assert!(EqPreset::Custom2.factory_bands().is_none());
    }

    #[test]
    fn dsee_ultimate_stays_silent_on_digital_silence_and_adds_harmonics_on_signal() {
        let cfg = LiveConfig {
            direct: false,
            bands: [0.0; 10],
            fx: Effects {
                dsee_ultimate: true,
                ..Default::default()
            },
        };
        let mut silence = vec![0.0f32; 4096];
        Chain::new(44100, cfg).process(&mut silence);
        assert!(silence.iter().all(|&x| x == 0.0));

        // Feed a 6 kHz tone and verify DSEE Ultimate generates bounded modified output
        let mut tone = vec![0.0f32; 4096];
        for i in 0..2048 {
            let v = (std::f32::consts::TAU * 6000.0 * i as f32 / 44100.0).sin() * 0.4;
            tone[i * 2] = v;
            tone[i * 2 + 1] = v;
        }
        let orig = tone.clone();
        Chain::new(44100, cfg).process(&mut tone);
        assert!(tone.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        let diff: f32 = tone.iter().zip(&orig).map(|(a, b)| (a - b).abs()).sum();
        assert!(diff > 0.5, "DSEE Ultimate should audibly restore HF content");
    }

    #[test]
    fn all_dc_phase_types_vinyl_clear_audio_and_dsd_stay_bounded() {
        for &rate in &[44100u32, 96000, 192000] {
            for dc_type in DcPhaseType::ALL {
                for vinyl_mode in VinylMode::ALL {
                    let cfg = LiveConfig {
                        direct: false,
                        bands: EqPreset::Excited.factory_bands().unwrap(),
                        fx: Effects {
                            eq_on: true,
                            dsee_ultimate: true,
                            dc_phase_on: true,
                            dc_phase_type: dc_type,
                            normalize: true,
                            vinyl_on: true,
                            vinyl_mode,
                            clear_audio_plus: false,
                            dsd_remastering: false,
                            listening: 2,
                        },
                    };
                    let mut chain = Chain::new(rate, cfg);
                    let mut data = [0.95f32, -0.9].repeat(1024);
                    chain.process(&mut data);
                    assert!(data.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
                }
            }
            // ClearAudio+ and DSD Remastering exclusive modes + live reconfigure
            let mut chain = Chain::new(
                rate,
                LiveConfig {
                    direct: false,
                    bands: [0.0; 10],
                    fx: Effects {
                        clear_audio_plus: true,
                        ..Default::default()
                    },
                },
            );
            let mut buf = [0.6f32, -0.55].repeat(2048);
            chain.process(&mut buf);
            assert!(buf.iter().all(|x| x.is_finite() && x.abs() <= 1.0));

            chain.reconfigure(LiveConfig {
                direct: false,
                bands: [0.0; 10],
                fx: Effects {
                    dsd_remastering: true,
                    ..Default::default()
                },
            });
            let mut buf2 = [0.5f32, -0.45].repeat(2048);
            chain.process(&mut buf2);
            assert!(buf2.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        }
    }
}
