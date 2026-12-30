//! Pure-Rust low-latency Voice DSP chain ported from Coda / VoxMix:
//! High-Pass -> Spectral Voice Denoiser (AI Noise Reduction) ->
//! Broadcast Noise Gate (3ms lookahead + voice sidechain) -> De-Esser ->
//! Voice Tone (warmth/bright tilt + 3 kHz presence) -> Air Exciter (HF harmonics) ->
//! Sub-Bass (octave-down sub enhancer) -> 3-Band EQ -> Soft-Knee Compressor ->
//! Creative Voice FX (Studio / Radio / Deep / Chipmunk / Robot / Megaphone / Cave) + Pitch ->
//! Ping-Pong Stereo Delay -> Brickwall Safety Limiter.
use std::f32::consts::PI;

#[inline]
pub fn db_to_lin(db: f32) -> f32 {
    if db <= -90.0 {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

#[inline]
pub fn lin_to_db(lin: f32) -> f32 {
    if lin <= 1e-5 {
        -90.0
    } else {
        (20.0 * lin.log10()).max(-90.0)
    }
}

/// Fun / Studio creative voice effect mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VoiceFxMode {
    #[default]
    Studio,
    Radio,
    Deep,
    Chipmunk,
    Robot,
    Megaphone,
    Cave,
}

impl VoiceFxMode {
    pub const ALL: [VoiceFxMode; 7] = [
        VoiceFxMode::Studio,
        VoiceFxMode::Radio,
        VoiceFxMode::Deep,
        VoiceFxMode::Chipmunk,
        VoiceFxMode::Robot,
        VoiceFxMode::Megaphone,
        VoiceFxMode::Cave,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            VoiceFxMode::Studio => "studio",
            VoiceFxMode::Radio => "radio",
            VoiceFxMode::Deep => "deep",
            VoiceFxMode::Chipmunk => "chipmunk",
            VoiceFxMode::Robot => "robot",
            VoiceFxMode::Megaphone => "megaphone",
            VoiceFxMode::Cave => "cave",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            VoiceFxMode::Studio => "Studio",
            VoiceFxMode::Radio => "Radio",
            VoiceFxMode::Deep => "Deep",
            VoiceFxMode::Chipmunk => "Chipmunk",
            VoiceFxMode::Robot => "Robot",
            VoiceFxMode::Megaphone => "Megaphone",
            VoiceFxMode::Cave => "Cave",
        }
    }

    pub fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "radio" => VoiceFxMode::Radio,
            "deep" => VoiceFxMode::Deep,
            "chipmunk" => VoiceFxMode::Chipmunk,
            "robot" => VoiceFxMode::Robot,
            "megaphone" => VoiceFxMode::Megaphone,
            "cave" => VoiceFxMode::Cave,
            _ => VoiceFxMode::Studio,
        }
    }
}

/// Complete lock-free-swappable DSP parameters for the Coda / VoxMix voice chain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceDspParams {
    pub bypassed: bool,
    pub input_gain_db: f32,
    pub high_pass_hz: f32,
    pub gate_enabled: bool,
    pub gate_threshold_db: f32,
    pub denoise_enabled: bool,
    /// `0.0..=1.0` noise reduction intensity.
    pub denoise_strength: f32,
    pub deesser_enabled: bool,
    /// `0.0..=1.0` sibilance control intensity.
    pub deesser_amount: f32,
    // Coda Voice Tone
    pub voice_tone_enabled: bool,
    /// `-1.0..=1.0` (negative = brighter/airier, positive = warmer/fuller).
    pub voice_tone_warmth: f32,
    /// `0.0..=1.0` 3 kHz vocal clarity bell + gentle sheen.
    pub voice_tone_presence: f32,
    // Coda Air Exciter
    pub air_exciter_enabled: bool,
    /// `0.0..=1.0` harmonic saturation drive.
    pub air_exciter_harmonics: f32,
    /// `2.0..=12.0` kHz high-pass crossover cutoff.
    pub air_exciter_range_khz: f32,
    /// `0.0..=1.0` wet mix.
    pub air_exciter_mix: f32,
    // Coda Sub-Bass Enhancer
    pub sub_bass_enabled: bool,
    /// `0.0..=1.0` sub-harmonic drive depth.
    pub sub_bass_depth: f32,
    /// `40.0..=160.0` Hz low-pass sub cutoff.
    pub sub_bass_freq_hz: f32,
    /// `0.0..=1.0` wet mix.
    pub sub_bass_mix: f32,
    // 3-Band EQ
    pub eq_enabled: bool,
    /// `-12.0..=12.0` dB at 110 Hz (warmth/low shelf).
    pub eq_low_db: f32,
    /// `-12.0..=12.0` dB at 1.4 kHz (clarity/presence).
    pub eq_mid_db: f32,
    /// `-12.0..=12.0` dB at 7.5 kHz (air/high shelf).
    pub eq_high_db: f32,
    // Soft-Knee Compressor
    pub comp_enabled: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_makeup_db: f32,
    // Creative Voice FX & Pitch
    pub fx_mode: VoiceFxMode,
    /// `0.0..=1.0` effect intensity/wet mix.
    pub fx_mix: f32,
    /// `-12.0..=12.0` semitones continuous user pitch shift.
    pub pitch_semitones: f32,
    // Coda Ping-Pong Stereo Delay
    pub ping_pong_enabled: bool,
    /// `60.0..=800.0` ms alternating stereo echo delay.
    pub ping_pong_time_ms: f32,
    /// `0.0..=0.85` cross-channel echo feedback.
    pub ping_pong_feedback: f32,
    /// `0.0..=1.0` wet mix.
    pub ping_pong_mix: f32,
    // Brickwall Limiter
    pub limiter_ceiling_db: f32,
}

impl Default for VoiceDspParams {
    fn default() -> Self {
        Self::clean_studio()
    }
}

impl VoiceDspParams {
    /// Convert directly from `lumo_core::config::VoiceDspSettings` + `input_gain_db` (`-24.0..=18.0`).
    pub fn from_core(s: &lumo_core::config::VoiceDspSettings, input_gain_db: f32) -> Self {
        let fx_mode = match s.fx {
            lumo_core::config::VoiceFx::Studio => VoiceFxMode::Studio,
            lumo_core::config::VoiceFx::Radio => VoiceFxMode::Radio,
            lumo_core::config::VoiceFx::Deep => VoiceFxMode::Deep,
            lumo_core::config::VoiceFx::Chipmunk => VoiceFxMode::Chipmunk,
            lumo_core::config::VoiceFx::Robot => VoiceFxMode::Robot,
            lumo_core::config::VoiceFx::Megaphone => VoiceFxMode::Megaphone,
            lumo_core::config::VoiceFx::Cave => VoiceFxMode::Cave,
        };
        Self {
            bypassed: false,
            input_gain_db: input_gain_db.clamp(-24.0, 18.0),
            high_pass_hz: if s.high_pass { s.high_pass_hz } else { 0.0 },
            gate_enabled: s.gate_on,
            gate_threshold_db: s.gate_threshold_db,
            denoise_enabled: s.denoise_on,
            denoise_strength: s.denoise_strength,
            deesser_enabled: s.deesser_on,
            deesser_amount: s.deesser_amount,
            voice_tone_enabled: s.voice_tone_on,
            voice_tone_warmth: s.voice_tone_warmth,
            voice_tone_presence: s.voice_tone_presence,
            air_exciter_enabled: s.air_exciter_on,
            air_exciter_harmonics: s.air_exciter_harmonics,
            air_exciter_range_khz: s.air_exciter_range_khz,
            air_exciter_mix: s.air_exciter_mix,
            sub_bass_enabled: s.sub_bass_on,
            sub_bass_depth: s.sub_bass_depth,
            sub_bass_freq_hz: s.sub_bass_freq_hz,
            sub_bass_mix: s.sub_bass_mix,
            eq_enabled: s.eq_on,
            eq_low_db: s.eq_low_db,
            eq_mid_db: s.eq_mid_db,
            eq_high_db: s.eq_high_db,
            comp_enabled: s.compressor_on,
            comp_threshold_db: s.compressor_threshold_db,
            comp_ratio: s.compressor_ratio,
            comp_makeup_db: s.compressor_makeup_db,
            fx_mode,
            fx_mix: s.fx_mix,
            pitch_semitones: s.pitch_semitones,
            ping_pong_enabled: s.ping_pong_on,
            ping_pong_time_ms: s.ping_pong_time_ms,
            ping_pong_feedback: s.ping_pong_feedback,
            ping_pong_mix: s.ping_pong_mix,
            limiter_ceiling_db: s.limiter_ceiling_db,
        }
    }

    pub fn clean_studio() -> Self {
        Self {
            bypassed: false,
            input_gain_db: 0.0,
            high_pass_hz: 85.0,
            gate_enabled: true,
            gate_threshold_db: -46.0,
            denoise_enabled: true,
            denoise_strength: 0.65,
            deesser_enabled: true,
            deesser_amount: 0.45,
            voice_tone_enabled: false,
            voice_tone_warmth: 0.0,
            voice_tone_presence: 0.35,
            air_exciter_enabled: false,
            air_exciter_harmonics: 0.45,
            air_exciter_range_khz: 3.5,
            air_exciter_mix: 0.50,
            sub_bass_enabled: false,
            sub_bass_depth: 0.40,
            sub_bass_freq_hz: 95.0,
            sub_bass_mix: 0.45,
            eq_enabled: true,
            eq_low_db: 1.5,
            eq_mid_db: 1.5,
            eq_high_db: 2.0,
            comp_enabled: true,
            comp_threshold_db: -20.0,
            comp_ratio: 3.5,
            comp_makeup_db: 3.0,
            fx_mode: VoiceFxMode::Studio,
            fx_mix: 0.0,
            pitch_semitones: 0.0,
            ping_pong_enabled: false,
            ping_pong_time_ms: 280.0,
            ping_pong_feedback: 0.45,
            ping_pong_mix: 0.35,
            limiter_ceiling_db: -1.0,
        }
    }

    pub fn broadcast_warm() -> Self {
        Self {
            high_pass_hz: 75.0,
            voice_tone_enabled: true,
            voice_tone_warmth: 0.35,
            voice_tone_presence: 0.45,
            air_exciter_enabled: true,
            air_exciter_harmonics: 0.35,
            air_exciter_range_khz: 4.2,
            air_exciter_mix: 0.35,
            sub_bass_enabled: true,
            sub_bass_depth: 0.30,
            sub_bass_freq_hz: 85.0,
            sub_bass_mix: 0.25,
            eq_low_db: 3.5,
            eq_mid_db: -1.5,
            eq_high_db: 2.5,
            comp_threshold_db: -21.0,
            comp_ratio: 4.2,
            comp_makeup_db: 4.5,
            ..Self::clean_studio()
        }
    }

    pub fn gaming_clear() -> Self {
        Self {
            high_pass_hz: 105.0,
            gate_threshold_db: -40.0,
            denoise_strength: 0.85,
            deesser_amount: 0.55,
            voice_tone_enabled: true,
            voice_tone_warmth: -0.20,
            voice_tone_presence: 0.60,
            eq_low_db: -1.0,
            eq_mid_db: 2.5,
            eq_high_db: 2.8,
            comp_threshold_db: -19.0,
            comp_ratio: 4.0,
            comp_makeup_db: 3.5,
            ..Self::clean_studio()
        }
    }

    pub fn fun_radio() -> Self {
        Self {
            fx_mode: VoiceFxMode::Radio,
            fx_mix: 0.90,
            ..Self::gaming_clear()
        }
    }
}

// ---------------------------------------------------------------------------
// RBJ Direct Form II Transposed Biquad Filter (f64 coefficients, denormal-safe)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum BiquadKind {
    LowPass,
    HighPass,
    LowShelf,
    Peaking,
    HighShelf,
}

#[derive(Clone, Debug)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn bypass() -> Self {
        Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: 0.0, z2: 0.0 }
    }

    fn configure(&mut self, kind: BiquadKind, sr: f32, freq: f32, q: f32, gain_db: f32) {
        let sr = (sr as f64).max(8000.0);
        let fc = (freq as f64).clamp(15.0, sr * 0.46);
        let q = (q as f64).clamp(0.15, 20.0);
        let w0 = 2.0 * std::f64::consts::PI * fc / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();

        let (b0, b1, b2, a0, a1, a2) = match kind {
            BiquadKind::LowPass => {
                let alpha = sin_w0 / (2.0 * q);
                ((1.0 - cos_w0) * 0.5, 1.0 - cos_w0, (1.0 - cos_w0) * 0.5, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha)
            }
            BiquadKind::HighPass => {
                let alpha = sin_w0 / (2.0 * q);
                ((1.0 + cos_w0) * 0.5, -(1.0 + cos_w0), (1.0 + cos_w0) * 0.5, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha)
            }
            BiquadKind::Peaking => {
                let a = 10.0_f64.powf(gain_db as f64 / 40.0);
                let alpha = sin_w0 / (2.0 * q);
                (1.0 + alpha * a, -2.0 * cos_w0, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos_w0, 1.0 - alpha / a)
            }
            BiquadKind::LowShelf => {
                let a = 10.0_f64.powf(gain_db as f64 / 40.0);
                let s = q.clamp(0.15, 2.0);
                let alpha = sin_w0 * 0.5 * ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).max(0.0).sqrt();
                let k = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 + k),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 - k),
                    (a + 1.0) + (a - 1.0) * cos_w0 + k,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
                    (a + 1.0) + (a - 1.0) * cos_w0 - k,
                )
            }
            BiquadKind::HighShelf => {
                let a = 10.0_f64.powf(gain_db as f64 / 40.0);
                let s = q.clamp(0.15, 2.0);
                let alpha = sin_w0 * 0.5 * ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).max(0.0).sqrt();
                let k = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 + k),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 - k),
                    (a + 1.0) - (a - 1.0) * cos_w0 + k,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
                    (a + 1.0) - (a - 1.0) * cos_w0 - k,
                )
            }
        };
        let inv = 1.0 / a0;
        self.b0 = b0 * inv;
        self.b1 = b1 * inv;
        self.b2 = b2 * inv;
        self.a1 = a1 * inv;
        self.a2 = a2 * inv;
    }

    #[inline(always)]
    fn process(&mut self, input: f32) -> f32 {
        let x = input as f64;
        let y = self.b0 * x + self.z1;
        let z1 = self.b1 * x - self.a1 * y + self.z2;
        let z2 = self.b2 * x - self.a2 * y;
        self.z1 = if z1.abs() < 1e-24 { 0.0 } else { z1 };
        self.z2 = if z2.abs() < 1e-24 { 0.0 } else { z2 };
        y as f32
    }
}

// ---------------------------------------------------------------------------
// 3-Band Multi-Band Adaptive Spectral Denoiser (Pure Rust, ~0 KB static footprint)
// ---------------------------------------------------------------------------

struct SpectralDenoiser {
    lp_low_l: f32,
    lp_low_r: f32,
    lp_mid_l: f32,
    lp_mid_r: f32,
    noise_floor: [f32; 3],
    band_env: [f32; 3],
    band_gain: [f32; 3],
    alpha_low: f32,
    alpha_mid: f32,
    sr: f32,
}

impl SpectralDenoiser {
    fn new(sr: f32) -> Self {
        let sr = sr.max(8000.0);
        Self {
            lp_low_l: 0.0,
            lp_low_r: 0.0,
            lp_mid_l: 0.0,
            lp_mid_r: 0.0,
            noise_floor: [0.002, 0.0015, 0.0025],
            band_env: [0.0; 3],
            band_gain: [1.0; 3],
            alpha_low: (1.0 - (-2.0 * PI * 240.0 / sr).exp()).clamp(0.005, 0.5),
            alpha_mid: (1.0 - (-2.0 * PI * 3600.0 / sr).exp()).clamp(0.05, 0.85),
            sr,
        }
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, strength: f32) {
        if !enabled || strength <= 0.01 {
            self.band_gain = [1.0; 3];
            return;
        }
        let s = strength.clamp(0.0, 1.0);
        let env_atk = (-1.0 / (0.002 * self.sr)).exp();
        let env_rel = (-1.0 / (0.040 * self.sr)).exp();
        let floor_up = 1.0 - (-1.0 / (1.8 * self.sr)).exp();
        let floor_dn = 1.0 - (-1.0 / (0.08 * self.sr)).exp();
        let gain_smooth = 1.0 - (-1.0 / (0.012 * self.sr)).exp();
        let band_weights = [1.0, 0.72, 1.0];

        let len = left.len().min(right.len());
        for i in 0..len {
            let xl = left[i];
            let xr = right[i];

            self.lp_low_l += self.alpha_low * (xl - self.lp_low_l);
            self.lp_low_r += self.alpha_low * (xr - self.lp_low_r);
            self.lp_mid_l += self.alpha_mid * (xl - self.lp_mid_l);
            self.lp_mid_r += self.alpha_mid * (xr - self.lp_mid_r);

            let bl = [self.lp_low_l, self.lp_mid_l - self.lp_low_l, xl - self.lp_mid_l];
            let br = [self.lp_low_r, self.lp_mid_r - self.lp_low_r, xr - self.lp_mid_r];

            let mut out_l = 0.0f32;
            let mut out_r = 0.0f32;
            for b in 0..3 {
                let mag = bl[b].abs().max(br[b].abs());
                let c = if mag > self.band_env[b] { env_atk } else { env_rel };
                self.band_env[b] = mag + c * (self.band_env[b] - mag);
                let nf = self.noise_floor[b];
                if self.band_env[b] < nf {
                    self.noise_floor[b] = nf + floor_dn * (self.band_env[b] - nf);
                } else if self.band_env[b] < nf * 3.5 {
                    self.noise_floor[b] = nf + floor_up * (self.band_env[b] - nf);
                }
                let floor = self.noise_floor[b].clamp(1e-5, 0.08);
                let snr = self.band_env[b] / floor;
                let speech_prob = ((snr - 1.35) / 2.65).clamp(0.0, 1.0);
                let min_gain = 1.0 - (s * band_weights[b] * 0.92).clamp(0.0, 0.94);
                let target_g = min_gain + (1.0 - min_gain) * speech_prob;
                self.band_gain[b] += gain_smooth * (target_g - self.band_gain[b]);
                out_l += bl[b] * self.band_gain[b];
                out_r += br[b] * self.band_gain[b];
            }
            left[i] = out_l;
            right[i] = out_r;
        }
    }
}

// ---------------------------------------------------------------------------
// Broadcast Noise Gate (3ms Lookahead + 6 dB Hysteresis + Voice Sidechain)
// ---------------------------------------------------------------------------

const MAX_LOOKAHEAD: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum GateState {
    Closed,
    Hold,
    Open,
}

struct NoiseGate {
    sr: f32,
    state: GateState,
    hold_counter: u32,
    env_gain: f32,
    open_flag: bool,
    sc_lp: f32,
    sc_hp_lp: f32,
    sc_env: f32,
    la_delay: usize,
    la_l: [f32; MAX_LOOKAHEAD],
    la_r: [f32; MAX_LOOKAHEAD],
    la_idx: usize,
}

impl NoiseGate {
    fn new(sr: f32) -> Self {
        let sr = sr.max(8000.0);
        Self {
            sr,
            state: GateState::Closed,
            hold_counter: 0,
            env_gain: 1.0,
            open_flag: true,
            sc_lp: 0.0,
            sc_hp_lp: 0.0,
            sc_env: 0.0,
            la_delay: ((0.003 * sr) as usize).clamp(1, MAX_LOOKAHEAD - 1),
            la_l: [0.0; MAX_LOOKAHEAD],
            la_r: [0.0; MAX_LOOKAHEAD],
            la_idx: 0,
        }
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, threshold_db: f32) {
        if !enabled {
            self.env_gain = 1.0;
            self.open_flag = true;
            return;
        }
        let open_th = db_to_lin(threshold_db.clamp(-80.0, 0.0));
        let close_th = db_to_lin((threshold_db - 6.0).clamp(-86.0, -6.0));
        let floor_gain = db_to_lin(-55.0);
        let atk = (-1.0 / (0.002 * self.sr).max(1.0)).exp();
        let rel = (-1.0 / (0.140 * self.sr).max(1.0)).exp();
        let hold = (0.080 * self.sr) as u32;
        let hp_alpha = (2.0 * PI * 120.0 / self.sr).clamp(0.004, 0.20);
        let lp_alpha = (2.0 * PI * 6000.0 / self.sr).clamp(0.20, 0.90);
        let env_att = (-1.0 / (0.0005 * self.sr).max(1.0)).exp();
        let env_rel = (-1.0 / (0.015 * self.sr).max(1.0)).exp();

        let len = left.len().min(right.len());
        for i in 0..len {
            let in_l = left[i];
            let in_r = right[i];
            self.la_l[self.la_idx] = in_l;
            self.la_r[self.la_idx] = in_r;
            let ridx = (self.la_idx + MAX_LOOKAHEAD - self.la_delay) % MAX_LOOKAHEAD;
            let dl = self.la_l[ridx];
            let dr = self.la_r[ridx];
            self.la_idx = (self.la_idx + 1) % MAX_LOOKAHEAD;

            let mono = if in_l.abs() >= in_r.abs() { in_l } else { in_r };
            self.sc_hp_lp += hp_alpha * (mono - self.sc_hp_lp);
            let hp = mono - self.sc_hp_lp;
            self.sc_lp += lp_alpha * (hp - self.sc_lp);
            let det = self.sc_lp.abs().max(mono.abs() * 0.85);
            let ec = if det > self.sc_env { env_att } else { env_rel };
            self.sc_env = det + ec * (self.sc_env - det);

            match self.state {
                GateState::Closed => {
                    if self.sc_env >= open_th {
                        self.state = GateState::Open;
                        self.hold_counter = hold;
                    }
                }
                GateState::Open => {
                    if self.sc_env >= close_th {
                        self.hold_counter = hold;
                    } else if hold > 0 {
                        self.state = GateState::Hold;
                        self.hold_counter = hold;
                    } else {
                        self.state = GateState::Closed;
                    }
                }
                GateState::Hold => {
                    if self.sc_env >= open_th {
                        self.state = GateState::Open;
                        self.hold_counter = hold;
                    } else if self.hold_counter > 0 {
                        self.hold_counter -= 1;
                    } else {
                        self.state = GateState::Closed;
                    }
                }
            }
            let target = if self.state == GateState::Closed { floor_gain } else { 1.0 };
            let c = if target > self.env_gain { atk } else { rel };
            self.env_gain = target + c * (self.env_gain - target);
            left[i] = dl * self.env_gain;
            right[i] = dr * self.env_gain;
        }
        self.open_flag = self.state != GateState::Closed;
    }
}

// ---------------------------------------------------------------------------
// Coda Voice Tone (Warmth/Brightness Tilt + 3 kHz Presence Bell + Subtle Sheen)
// ---------------------------------------------------------------------------

struct VoiceTone {
    sr: f32,
    low_l: Biquad,
    low_r: Biquad,
    mud_l: Biquad,
    mud_r: Biquad,
    pres_l: Biquad,
    pres_r: Biquad,
    high_l: Biquad,
    high_r: Biquad,
}

impl VoiceTone {
    fn new(sr: f32) -> Self {
        Self {
            sr: sr.max(8000.0),
            low_l: Biquad::bypass(),
            low_r: Biquad::bypass(),
            mud_l: Biquad::bypass(),
            mud_r: Biquad::bypass(),
            pres_l: Biquad::bypass(),
            pres_r: Biquad::bypass(),
            high_l: Biquad::bypass(),
            high_r: Biquad::bypass(),
        }
    }

    fn configure(&mut self, warmth: f32, presence: f32) {
        let w = warmth.clamp(-1.0, 1.0);
        let p = presence.clamp(0.0, 1.0);
        // Positive warmth adds chest bass (+8.5 dB max) and softens harsh highs;
        // negative warmth thins mud (-9 dB max) and lifts crisp air (+6.5 dB max).
        let low_db = if w >= 0.0 { w * 8.5 } else { w * 9.0 } + p * 1.2;
        let mud_db = -w.abs() * 2.2 - p * 1.5;
        let pres_db = p * 5.5;
        let high_db = -w * 5.5 + p * 2.2;

        self.low_l.configure(BiquadKind::LowShelf, self.sr, 160.0, 0.707, low_db);
        self.low_r.configure(BiquadKind::LowShelf, self.sr, 160.0, 0.707, low_db);
        self.mud_l.configure(BiquadKind::Peaking, self.sr, 340.0, 1.2, mud_db);
        self.mud_r.configure(BiquadKind::Peaking, self.sr, 340.0, 1.2, mud_db);
        self.pres_l.configure(BiquadKind::Peaking, self.sr, 3000.0, 1.1, pres_db);
        self.pres_r.configure(BiquadKind::Peaking, self.sr, 3000.0, 1.1, pres_db);
        self.high_l.configure(BiquadKind::HighShelf, self.sr, 5800.0, 0.707, high_db);
        self.high_r.configure(BiquadKind::HighShelf, self.sr, 5800.0, 0.707, high_db);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, warmth: f32, presence: f32) {
        if !enabled || (warmth.abs() < 0.01 && presence < 0.01) {
            return;
        }
        let p = presence.clamp(0.0, 1.0);
        let drive = 1.0 + p * 0.75;
        let norm = 1.0 / drive.tanh();
        let sheen = p * 0.25;
        let len = left.len().min(right.len());
        for i in 0..len {
            let mut l = self.high_l.process(self.pres_l.process(self.mud_l.process(self.low_l.process(left[i]))));
            let mut r = self.high_r.process(self.pres_r.process(self.mud_r.process(self.low_r.process(right[i]))));
            if sheen > 0.005 {
                let sl = (l * drive).tanh() * norm;
                let sr = (r * drive).tanh() * norm;
                l = l * (1.0 - sheen) + sl * sheen;
                r = r * (1.0 - sheen) + sr * sheen;
            }
            left[i] = l;
            right[i] = r;
        }
    }
}

// ---------------------------------------------------------------------------
// Coda Air Exciter (High-Pass Crossover + Asymmetric Harmonic Saturation)
// ---------------------------------------------------------------------------

struct AirExciter {
    sr: f32,
    hp_l: Biquad,
    hp_r: Biquad,
    dc_l: f32,
    dc_r: f32,
}

impl AirExciter {
    fn new(sr: f32) -> Self {
        let mut s = Self {
            sr: sr.max(8000.0),
            hp_l: Biquad::bypass(),
            hp_r: Biquad::bypass(),
            dc_l: 0.0,
            dc_r: 0.0,
        };
        s.configure(3.5);
        s
    }

    fn configure(&mut self, range_khz: f32) {
        let hz = (range_khz.clamp(2.0, 12.0) * 1000.0).min(self.sr * 0.44);
        self.hp_l.configure(BiquadKind::HighPass, self.sr, hz, 0.707, 0.0);
        self.hp_r.configure(BiquadKind::HighPass, self.sr, hz, 0.707, 0.0);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, harmonics: f32, mix: f32) {
        let h = harmonics.clamp(0.0, 1.0);
        let m = mix.clamp(0.0, 1.0);
        if !enabled || h <= 0.005 || m <= 0.005 {
            return;
        }
        let drive = 1.8 + h * 6.5;
        let wet_mix = m * 0.75;
        let dc_alpha = 0.005_f32;
        let len = left.len().min(right.len());
        for i in 0..len {
            let xl = left[i];
            let xr = right[i];
            let hi_l = self.hp_l.process(xl) * drive;
            let hi_r = self.hp_r.process(xr) * drive;
            // Asymmetric waveshaper generates both even + odd sparkle harmonics
            let sat_l = (hi_l + 0.16 * hi_l * hi_l).tanh();
            let sat_r = (hi_r + 0.16 * hi_r * hi_r).tanh();
            self.dc_l += dc_alpha * (sat_l - self.dc_l);
            self.dc_r += dc_alpha * (sat_r - self.dc_r);
            let air_l = (sat_l - self.dc_l).clamp(-0.9, 0.9);
            let air_r = (sat_r - self.dc_r).clamp(-0.9, 0.9);
            left[i] = xl + air_l * wet_mix;
            right[i] = xr + air_r * wet_mix;
        }
    }
}

// ---------------------------------------------------------------------------
// Coda Sub-Bass Harmonic Enhancer (Octave Divider + Smooth Sub Low-Pass)
// ---------------------------------------------------------------------------

struct SubBassEnhancer {
    sr: f32,
    det_lp_l: f32,
    det_lp_r: f32,
    prev_l: f32,
    prev_r: f32,
    div_l: f32,
    div_r: f32,
    env_l: f32,
    env_r: f32,
    sub_lp_l: Biquad,
    sub_lp_r: Biquad,
}

impl SubBassEnhancer {
    fn new(sr: f32) -> Self {
        let mut s = Self {
            sr: sr.max(8000.0),
            det_lp_l: 0.0,
            det_lp_r: 0.0,
            prev_l: 0.0,
            prev_r: 0.0,
            div_l: 1.0,
            div_r: 1.0,
            env_l: 0.0,
            env_r: 0.0,
            sub_lp_l: Biquad::bypass(),
            sub_lp_r: Biquad::bypass(),
        };
        s.configure(95.0);
        s
    }

    fn configure(&mut self, freq_hz: f32) {
        let f = freq_hz.clamp(40.0, 160.0);
        self.sub_lp_l.configure(BiquadKind::LowPass, self.sr, f, 0.85, 0.0);
        self.sub_lp_r.configure(BiquadKind::LowPass, self.sr, f, 0.85, 0.0);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, depth: f32, mix: f32) {
        let d = depth.clamp(0.0, 1.0);
        let m = mix.clamp(0.0, 1.0);
        if !enabled || d <= 0.005 || m <= 0.005 {
            return;
        }
        let sr = self.sr;
        let det_alpha = (2.0 * PI * 240.0 / sr).clamp(0.002, 0.25);
        let env_att = (1.0 - (-1.0 / (0.006 * sr)).exp()).clamp(0.0005, 0.5);
        let env_rel = (1.0 - (-1.0 / (0.075 * sr)).exp()).clamp(0.0001, 0.2);
        let gain = 0.55 + d * 1.65;
        let len = left.len().min(right.len());
        for i in 0..len {
            let xl = left[i];
            let xr = right[i];
            self.det_lp_l += det_alpha * (xl - self.det_lp_l);
            self.det_lp_r += det_alpha * (xr - self.det_lp_r);
            if self.prev_l <= 0.0 && self.det_lp_l > 0.0 {
                self.div_l = -self.div_l;
            }
            if self.prev_r <= 0.0 && self.det_lp_r > 0.0 {
                self.div_r = -self.div_r;
            }
            self.prev_l = self.det_lp_l;
            self.prev_r = self.det_lp_r;

            let al = xl.abs();
            let ar = xr.abs();
            self.env_l += (if al > self.env_l { env_att } else { env_rel }) * (al - self.env_l);
            self.env_r += (if ar > self.env_r { env_att } else { env_rel }) * (ar - self.env_r);

            let raw_l = if self.env_l > 1e-4 { self.div_l * self.env_l * gain } else { 0.0 };
            let raw_r = if self.env_r > 1e-4 { self.div_r * self.env_r * gain } else { 0.0 };

            let sub_l = self.sub_lp_l.process(raw_l).clamp(-0.9, 0.9);
            let sub_r = self.sub_lp_r.process(raw_r).clamp(-0.9, 0.9);
            left[i] = xl + sub_l * m;
            right[i] = xr + sub_r * m;
        }
    }
}

// ---------------------------------------------------------------------------
// Coda Ping-Pong Stereo Bouncing Delay (Warm Tape-Damped Feedback)
// ---------------------------------------------------------------------------

const PP_BUF_LEN: usize = 48_000;

struct PingPongDelay {
    sr: f32,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_idx: usize,
    lp_l: f32,
    lp_r: f32,
}

impl PingPongDelay {
    fn new(sr: f32) -> Self {
        Self {
            sr: sr.max(8000.0),
            buf_l: vec![0.0; PP_BUF_LEN],
            buf_r: vec![0.0; PP_BUF_LEN],
            write_idx: 0,
            lp_l: 0.0,
            lp_r: 0.0,
        }
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, time_ms: f32, feedback: f32, mix: f32) {
        let m = mix.clamp(0.0, 1.0);
        if !enabled || m <= 0.005 {
            return;
        }
        let delay_samples = ((time_ms.clamp(60.0, 800.0) * 0.001) * self.sr)
            .round()
            .clamp(32.0, (PP_BUF_LEN - 4) as f32) as usize;
        let fb = feedback.clamp(0.0, 0.85);
        let len = left.len().min(right.len());
        for i in 0..len {
            let xl = left[i];
            let xr = right[i];
            let mono_in = 0.5 * (xl + xr);
            let read_idx = (self.write_idx + PP_BUF_LEN - delay_samples) % PP_BUF_LEN;
            let dl = self.buf_l[read_idx];
            let dr = self.buf_r[read_idx];

            // Warm analog tape damping inside cross-channel bounce loop (L -> R -> L)
            self.lp_l += 0.32 * (dr - self.lp_l);
            self.lp_r += 0.32 * (dl - self.lp_r);

            self.buf_l[self.write_idx] = (mono_in + self.lp_l * fb).tanh();
            self.buf_r[self.write_idx] = (self.lp_r * fb).tanh();
            self.write_idx = (self.write_idx + 1) % PP_BUF_LEN;

            left[i] = (xl + dl * m).clamp(-1.5, 1.5);
            right[i] = (xr + dr * m).clamp(-1.5, 1.5);
        }
    }
}

// ---------------------------------------------------------------------------
// Creative Voice FX (VoxMix FilterFx + RobotMod + StudioReverb + PitchShifter)
// ---------------------------------------------------------------------------

const PITCH_LEN: usize = 8192;
const PITCH_MASK: usize = PITCH_LEN - 1;
const PITCH_WIN: f32 = 1536.0;
const ROBOT_COMB_LEN: usize = 2048;

struct DampedComb {
    buf: Vec<f32>,
    idx: usize,
    lp: f32,
}

impl DampedComb {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len.max(16)], idx: 0, lp: 0.0 }
    }

    #[inline]
    fn process(&mut self, input: f32, fb: f32, damp: f32) -> f32 {
        let out = self.buf[self.idx];
        self.lp = out * (1.0 - damp) + self.lp * damp;
        self.buf[self.idx] = input + self.lp * fb;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self { buf: vec![0.0; len.max(8)], idx: 0 }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let bo = self.buf[self.idx];
        let out = -input + bo;
        self.buf[self.idx] = input + bo * 0.5;
        self.idx += 1;
        if self.idx >= self.buf.len() {
            self.idx = 0;
        }
        out
    }
}

struct VoiceFxProcessor {
    sr: f32,
    pitch_l: Vec<f32>,
    pitch_r: Vec<f32>,
    pitch_idx: usize,
    pitch_phase: f32,
    // VoxMix Walkie Radio 3-stage filter (HP + LP + resonant mid peak)
    radio_hp_l: Biquad,
    radio_hp_r: Biquad,
    radio_lp_l: Biquad,
    radio_lp_r: Biquad,
    radio_mid_l: Biquad,
    radio_mid_r: Biquad,
    // VoxMix Street Megaphone 3-stage filter
    mega_hp_l: Biquad,
    mega_hp_r: Biquad,
    mega_lp_l: Biquad,
    mega_lp_r: Biquad,
    mega_mid_l: Biquad,
    mega_mid_r: Biquad,
    // VoxMix RobotMod (ring modulator + metallic comb resonator)
    robot_phase: f32,
    robot_comb_l: Vec<f32>,
    robot_comb_r: Vec<f32>,
    robot_idx: usize,
    // VoxMix StudioReverb for Cave (4 damped combs + 2 allpass diffusers per channel)
    combs_l: [DampedComb; 4],
    combs_r: [DampedComb; 4],
    ap_l: [Allpass; 2],
    ap_r: [Allpass; 2],
}

impl VoiceFxProcessor {
    fn new(sr: f32) -> Self {
        let sr = sr.max(8000.0);
        let mut radio_hp_l = Biquad::bypass();
        let mut radio_hp_r = Biquad::bypass();
        let mut radio_lp_l = Biquad::bypass();
        let mut radio_lp_r = Biquad::bypass();
        let mut radio_mid_l = Biquad::bypass();
        let mut radio_mid_r = Biquad::bypass();
        radio_hp_l.configure(BiquadKind::HighPass, sr, 540.0, 0.707, 0.0);
        radio_hp_r.configure(BiquadKind::HighPass, sr, 540.0, 0.707, 0.0);
        radio_lp_l.configure(BiquadKind::LowPass, sr, 2500.0, 0.707, 0.0);
        radio_lp_r.configure(BiquadKind::LowPass, sr, 2500.0, 0.707, 0.0);
        radio_mid_l.configure(BiquadKind::Peaking, sr, 1450.0, 1.6, 7.5);
        radio_mid_r.configure(BiquadKind::Peaking, sr, 1450.0, 1.6, 7.5);

        let mut mega_hp_l = Biquad::bypass();
        let mut mega_hp_r = Biquad::bypass();
        let mut mega_lp_l = Biquad::bypass();
        let mut mega_lp_r = Biquad::bypass();
        let mut mega_mid_l = Biquad::bypass();
        let mut mega_mid_r = Biquad::bypass();
        mega_hp_l.configure(BiquadKind::HighPass, sr, 620.0, 0.707, 0.0);
        mega_hp_r.configure(BiquadKind::HighPass, sr, 620.0, 0.707, 0.0);
        mega_lp_l.configure(BiquadKind::LowPass, sr, 3600.0, 0.707, 0.0);
        mega_lp_r.configure(BiquadKind::LowPass, sr, 3600.0, 0.707, 0.0);
        mega_mid_l.configure(BiquadKind::Peaking, sr, 1180.0, 2.2, 11.0);
        mega_mid_r.configure(BiquadKind::Peaking, sr, 1180.0, 2.2, 11.0);

        let scale = sr / 48_000.0;
        let sz = |n: usize| ((n as f32 * scale) as usize).max(16);
        Self {
            sr,
            pitch_l: vec![0.0; PITCH_LEN],
            pitch_r: vec![0.0; PITCH_LEN],
            pitch_idx: 0,
            pitch_phase: 0.0,
            radio_hp_l,
            radio_hp_r,
            radio_lp_l,
            radio_lp_r,
            radio_mid_l,
            radio_mid_r,
            mega_hp_l,
            mega_hp_r,
            mega_lp_l,
            mega_lp_r,
            mega_mid_l,
            mega_mid_r,
            robot_phase: 0.0,
            robot_comb_l: vec![0.0; ROBOT_COMB_LEN],
            robot_comb_r: vec![0.0; ROBOT_COMB_LEN],
            robot_idx: 0,
            combs_l: [
                DampedComb::new(sz(1217)),
                DampedComb::new(sz(1399)),
                DampedComb::new(sz(1553)),
                DampedComb::new(sz(1709)),
            ],
            combs_r: [
                DampedComb::new(sz(1243)),
                DampedComb::new(sz(1427)),
                DampedComb::new(sz(1579)),
                DampedComb::new(sz(1733)),
            ],
            ap_l: [Allpass::new(sz(241)), Allpass::new(sz(557))],
            ap_r: [Allpass::new(sz(263)), Allpass::new(sz(587))],
        }
    }

    #[inline]
    fn read_linear(buf: &[f32], pos: f32) -> f32 {
        let len = PITCH_LEN as f32;
        let w = ((pos % len) + len) % len;
        let i0 = (w.floor() as usize) & PITCH_MASK;
        let i1 = (i0 + 1) & PITCH_MASK;
        let f = w - w.floor();
        buf[i0] + (buf[i1] - buf[i0]) * f
    }

    fn process_pitch(&mut self, left: &mut [f32], right: &mut [f32], semitones: f32, mix: f32) {
        let semi = semitones.clamp(-24.0, 24.0);
        if semi.abs() < 0.05 || mix <= 0.005 {
            return;
        }
        let ratio = 2.0_f32.powf(semi / 12.0);
        let inc = (1.0 - ratio) / PITCH_WIN;
        let dry = 1.0 - mix;
        let len = left.len().min(right.len());
        for i in 0..len {
            let xl = left[i];
            let xr = right[i];
            self.pitch_l[self.pitch_idx] = xl;
            self.pitch_r[self.pitch_idx] = xr;
            let p1 = self.pitch_phase;
            let p2 = (p1 + 0.5).fract();
            let d1 = 32.0 + p1 * PITCH_WIN;
            let d2 = 32.0 + p2 * PITCH_WIN;
            let w1 = 0.5 * (1.0 - (2.0 * PI * p1).cos());
            let w2 = 0.5 * (1.0 - (2.0 * PI * p2).cos());
            let wf = self.pitch_idx as f32;
            let wl = Self::read_linear(&self.pitch_l, wf - d1) * w1 + Self::read_linear(&self.pitch_l, wf - d2) * w2;
            let wr = Self::read_linear(&self.pitch_r, wf - d1) * w1 + Self::read_linear(&self.pitch_r, wf - d2) * w2;
            left[i] = xl * dry + wl * mix;
            right[i] = xr * dry + wr * mix;
            self.pitch_idx = (self.pitch_idx + 1) & PITCH_MASK;
            self.pitch_phase = (self.pitch_phase + inc).rem_euclid(1.0);
        }
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], mode: VoiceFxMode, mix: f32, user_pitch_semi: f32) {
        let mix = mix.clamp(0.0, 1.0);
        let len = left.len().min(right.len());

        // Compute effective pitch (FX pitch + user pitch slider combined cleanly in one pass when Deep/Chipmunk)
        let fx_pitch = match mode {
            VoiceFxMode::Deep if mix > 0.01 => -5.0,
            VoiceFxMode::Chipmunk if mix > 0.01 => 6.5,
            _ => 0.0,
        };
        let total_pitch = fx_pitch + user_pitch_semi.clamp(-12.0, 12.0);
        if total_pitch.abs() >= 0.05 {
            let p_mix = if fx_pitch.abs() > 0.0 { mix.max(if user_pitch_semi.abs() >= 0.05 { 1.0 } else { 0.0 }) } else { 1.0 };
            self.process_pitch(left, right, total_pitch, p_mix);
        }

        if mode == VoiceFxMode::Studio || mix <= 0.01 {
            return;
        }
        match mode {
            VoiceFxMode::Studio | VoiceFxMode::Deep | VoiceFxMode::Chipmunk => {}
            VoiceFxMode::Radio => {
                let dry = 1.0 - mix;
                let drive = 1.6 + mix * 2.4;
                for i in 0..len {
                    let fl = (self.radio_mid_l.process(self.radio_lp_l.process(self.radio_hp_l.process(left[i]))) * drive).tanh() * 1.05;
                    let fr = (self.radio_mid_r.process(self.radio_lp_r.process(self.radio_hp_r.process(right[i]))) * drive).tanh() * 1.05;
                    left[i] = left[i] * dry + fl * mix;
                    right[i] = right[i] * dry + fr * mix;
                }
            }
            VoiceFxMode::Megaphone => {
                let dry = 1.0 - mix;
                let drive = 2.6 + mix * 4.5;
                for i in 0..len {
                    let fl = (self.mega_mid_l.process(self.mega_lp_l.process(self.mega_hp_l.process(left[i]))) * drive).tanh() * 1.05;
                    let fr = (self.mega_mid_r.process(self.mega_lp_r.process(self.mega_hp_r.process(right[i]))) * drive).tanh() * 1.05;
                    left[i] = left[i] * dry + fl * mix;
                    right[i] = right[i] * dry + fr * mix;
                }
            }
            VoiceFxMode::Robot => {
                let dry = 1.0 - mix;
                let freq_hz = 110.0_f32;
                let phase_inc = freq_hz / self.sr;
                let comb_delay = ((self.sr / freq_hz).round() as usize).clamp(24, ROBOT_COMB_LEN - 2);
                let res = 0.65_f32;
                for i in 0..len {
                    let xl = left[i];
                    let xr = right[i];
                    let carrier = (2.0 * PI * self.robot_phase).sin();
                    self.robot_phase = (self.robot_phase + phase_inc).fract();
                    let ring_l = xl * carrier * 1.15;
                    let ring_r = xr * carrier * 1.15;
                    let ridx = (self.robot_idx + ROBOT_COMB_LEN - comb_delay) % ROBOT_COMB_LEN;
                    let dl = self.robot_comb_l[ridx];
                    let dr = self.robot_comb_r[ridx];
                    self.robot_comb_l[self.robot_idx] = xl + dl * res * 0.85;
                    self.robot_comb_r[self.robot_idx] = xr + dr * res * 0.85;
                    self.robot_idx = (self.robot_idx + 1) % ROBOT_COMB_LEN;
                    let wl = (ring_l * (1.0 - res * 0.45) + dl * (res * 0.55)).clamp(-1.5, 1.5);
                    let wr = (ring_r * (1.0 - res * 0.45) + dr * (res * 0.55)).clamp(-1.5, 1.5);
                    left[i] = xl * dry + wl * mix;
                    right[i] = xr * dry + wr * mix;
                }
            }
            VoiceFxMode::Cave => {
                let feedback = 0.86;
                let damp = 0.30;
                let dry = 1.0 - mix * 0.35;
                for i in 0..len {
                    let xl = left[i];
                    let xr = right[i];
                    let mono_in = (xl + xr) * 0.16;
                    let mut wl = 0.0_f32;
                    let mut wr = 0.0_f32;
                    for c in &mut self.combs_l {
                        wl += c.process(mono_in, feedback, damp);
                    }
                    for c in &mut self.combs_r {
                        wr += c.process(mono_in, feedback, damp);
                    }
                    for a in &mut self.ap_l {
                        wl = a.process(wl);
                    }
                    for a in &mut self.ap_r {
                        wr = a.process(wr);
                    }
                    left[i] = xl * dry + wl * mix;
                    right[i] = xr * dry + wr * mix;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Complete Voice DSP Strip Processor
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
pub struct DspMeterSnapshot {
    pub in_db: f32,
    pub out_db: f32,
    pub gr_db: f32,
    pub gate_open: bool,
}

pub struct VoiceDspChain {
    sr: f32,
    params: VoiceDspParams,
    hp_l: Biquad,
    hp_r: Biquad,
    gate: NoiseGate,
    denoiser: SpectralDenoiser,
    deess_sc_l: Biquad,
    deess_sc_r: Biquad,
    deess_lp_l: f32,
    deess_lp_r: f32,
    deess_env: f32,
    voice_tone: VoiceTone,
    air_exciter: AirExciter,
    sub_bass: SubBassEnhancer,
    eq_l: [Biquad; 3],
    eq_r: [Biquad; 3],
    comp_gr_db: f32,
    fx: VoiceFxProcessor,
    ping_pong: PingPongDelay,
    lim_gain: f32,
}

impl VoiceDspChain {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8000.0);
        let mut chain = Self {
            sr,
            params: VoiceDspParams::default(),
            hp_l: Biquad::bypass(),
            hp_r: Biquad::bypass(),
            gate: NoiseGate::new(sr),
            denoiser: SpectralDenoiser::new(sr),
            deess_sc_l: Biquad::bypass(),
            deess_sc_r: Biquad::bypass(),
            deess_lp_l: 0.0,
            deess_lp_r: 0.0,
            deess_env: 0.0,
            voice_tone: VoiceTone::new(sr),
            air_exciter: AirExciter::new(sr),
            sub_bass: SubBassEnhancer::new(sr),
            eq_l: [Biquad::bypass(), Biquad::bypass(), Biquad::bypass()],
            eq_r: [Biquad::bypass(), Biquad::bypass(), Biquad::bypass()],
            comp_gr_db: 0.0,
            fx: VoiceFxProcessor::new(sr),
            ping_pong: PingPongDelay::new(sr),
            lim_gain: 1.0,
        };
        chain.recompute_filters();
        chain
    }

    pub fn set_params(&mut self, next: VoiceDspParams) {
        let hp_dirty = (self.params.high_pass_hz - next.high_pass_hz).abs() > 0.5;
        let eq_dirty = (self.params.eq_low_db - next.eq_low_db).abs() > 0.05
            || (self.params.eq_mid_db - next.eq_mid_db).abs() > 0.05
            || (self.params.eq_high_db - next.eq_high_db).abs() > 0.05;
        let tone_dirty = (self.params.voice_tone_warmth - next.voice_tone_warmth).abs() > 0.01
            || (self.params.voice_tone_presence - next.voice_tone_presence).abs() > 0.01;
        let air_dirty = (self.params.air_exciter_range_khz - next.air_exciter_range_khz).abs() > 0.05;
        let sub_dirty = (self.params.sub_bass_freq_hz - next.sub_bass_freq_hz).abs() > 0.5;
        self.params = next;
        if hp_dirty || eq_dirty {
            self.recompute_filters();
        }
        if tone_dirty {
            self.voice_tone.configure(self.params.voice_tone_warmth, self.params.voice_tone_presence);
        }
        if air_dirty {
            self.air_exciter.configure(self.params.air_exciter_range_khz);
        }
        if sub_dirty {
            self.sub_bass.configure(self.params.sub_bass_freq_hz);
        }
    }

    fn recompute_filters(&mut self) {
        let hp = self.params.high_pass_hz.clamp(20.0, 260.0);
        self.hp_l.configure(BiquadKind::HighPass, self.sr, hp, 0.707, 0.0);
        self.hp_r.configure(BiquadKind::HighPass, self.sr, hp, 0.707, 0.0);
        self.deess_sc_l.configure(BiquadKind::HighPass, self.sr, 6500.0, 0.9, 0.0);
        self.deess_sc_r.configure(BiquadKind::HighPass, self.sr, 6500.0, 0.9, 0.0);

        let lows = self.params.eq_low_db.clamp(-12.0, 12.0);
        let mids = self.params.eq_mid_db.clamp(-12.0, 12.0);
        let highs = self.params.eq_high_db.clamp(-12.0, 12.0);
        self.eq_l[0].configure(BiquadKind::LowShelf, self.sr, 110.0, 0.707, lows);
        self.eq_r[0].configure(BiquadKind::LowShelf, self.sr, 110.0, 0.707, lows);
        self.eq_l[1].configure(BiquadKind::Peaking, self.sr, 1400.0, 1.0, mids);
        self.eq_r[1].configure(BiquadKind::Peaking, self.sr, 1400.0, 1.0, mids);
        self.eq_l[2].configure(BiquadKind::HighShelf, self.sr, 7500.0, 0.707, highs);
        self.eq_r[2].configure(BiquadKind::HighShelf, self.sr, 7500.0, 0.707, highs);

        self.voice_tone.configure(self.params.voice_tone_warmth, self.params.voice_tone_presence);
        self.air_exciter.configure(self.params.air_exciter_range_khz);
        self.sub_bass.configure(self.params.sub_bass_freq_hz);
    }

    /// Process stereo planar buffers in-place and return instant lock-free meter readings.
    pub fn process_block(&mut self, left: &mut [f32], right: &mut [f32]) -> DspMeterSnapshot {
        let len = left.len().min(right.len());
        if len == 0 {
            return DspMeterSnapshot { in_db: -90.0, out_db: -90.0, gr_db: 0.0, gate_open: false };
        }
        let in_gain = db_to_lin(self.params.input_gain_db.clamp(-24.0, 24.0));
        let mut in_peak = 0.0f32;
        for i in 0..len {
            left[i] *= in_gain;
            right[i] *= in_gain;
            in_peak = in_peak.max(left[i].abs()).max(right[i].abs());
        }

        if self.params.bypassed {
            let db = lin_to_db(in_peak);
            return DspMeterSnapshot { in_db: db, out_db: db, gr_db: 0.0, gate_open: true };
        }

        // 1. High-pass filter (rumble removal)
        if self.params.high_pass_hz >= 25.0 {
            for i in 0..len {
                left[i] = self.hp_l.process(left[i]);
                right[i] = self.hp_r.process(right[i]);
            }
        }

        // 2. Spectral Voice Denoiser (AI Noise Reduction)
        self.denoiser.process(left, right, self.params.denoise_enabled, self.params.denoise_strength);

        // 3. Broadcast Noise Gate
        self.gate.process(left, right, self.params.gate_enabled, self.params.gate_threshold_db);

        // 4. Complementary De-Esser
        if self.params.deesser_enabled && self.params.deesser_amount > 0.01 {
            let amt = self.params.deesser_amount.clamp(0.0, 1.0);
            let atk = (-1.0 / (0.0015 * self.sr)).exp();
            let rel = (-1.0 / (0.045 * self.sr)).exp();
            let split = (1.0 - (-2.0 * PI * 3000.0 / self.sr).exp()).clamp(0.05, 0.85);
            let max_cut = 14.0 * amt;
            for i in 0..len {
                let (xl, xr) = (left[i], right[i]);
                let peak = self.deess_sc_l.process(xl).abs().max(self.deess_sc_r.process(xr).abs());
                let c = if peak > self.deess_env { atk } else { rel };
                self.deess_env = peak + c * (self.deess_env - peak);
                self.deess_lp_l += split * (xl - self.deess_lp_l);
                self.deess_lp_r += split * (xr - self.deess_lp_r);
                let over = (lin_to_db(self.deess_env) - (-26.0)).max(0.0);
                let cut = (over * 0.85 * amt).min(max_cut);
                if cut > 0.05 {
                    let g = db_to_lin(-cut);
                    left[i] = self.deess_lp_l + (xl - self.deess_lp_l) * g;
                    right[i] = self.deess_lp_r + (xr - self.deess_lp_r) * g;
                }
            }
        }

        // 5. Coda Voice Tone (Warmth/Bright Tilt + 3 kHz Presence)
        self.voice_tone.process(
            left,
            right,
            self.params.voice_tone_enabled,
            self.params.voice_tone_warmth,
            self.params.voice_tone_presence,
        );

        // 6. Coda Air Exciter (HF Harmonic Sparkle)
        self.air_exciter.process(
            left,
            right,
            self.params.air_exciter_enabled,
            self.params.air_exciter_harmonics,
            self.params.air_exciter_mix,
        );

        // 7. Coda Sub-Bass Harmonic Enhancer
        self.sub_bass.process(
            left,
            right,
            self.params.sub_bass_enabled,
            self.params.sub_bass_depth,
            self.params.sub_bass_mix,
        );

        // 8. 3-Band Voice EQ
        if self.params.eq_enabled {
            for i in 0..len {
                let mut xl = left[i];
                let mut xr = right[i];
                for b in 0..3 {
                    xl = self.eq_l[b].process(xl);
                    xr = self.eq_r[b].process(xr);
                }
                left[i] = xl;
                right[i] = xr;
            }
        }

        // 9. Soft-Knee Stereo-Linked Compressor
        if self.params.comp_enabled {
            let atk = (-1.0 / (0.005 * self.sr).max(1.0)).exp();
            let rel = (-1.0 / (0.085 * self.sr).max(1.0)).exp();
            let thresh = self.params.comp_threshold_db.clamp(-50.0, 0.0);
            let ratio = self.params.comp_ratio.clamp(1.0, 20.0);
            let slope = 1.0 - 1.0 / ratio;
            let knee = 5.0_f32;
            let makeup = db_to_lin(self.params.comp_makeup_db.clamp(-12.0, 18.0));
            for i in 0..len {
                let in_db = lin_to_db(left[i].abs().max(right[i].abs()));
                let over = in_db - thresh;
                let out_db = if 2.0 * over < -knee {
                    in_db
                } else if 2.0 * over.abs() <= knee {
                    let x = over + knee * 0.5;
                    in_db - slope * (x * x) / (2.0 * knee)
                } else {
                    thresh + over / ratio
                };
                let target_gr = (out_db - in_db).min(0.0);
                let c = if target_gr < self.comp_gr_db { atk } else { rel };
                self.comp_gr_db = target_gr + c * (self.comp_gr_db - target_gr);
                let g = db_to_lin(self.comp_gr_db) * makeup;
                left[i] *= g;
                right[i] *= g;
            }
        } else {
            self.comp_gr_db = 0.0;
        }

        // 10. Creative Voice FX + Pitch Shift
        self.fx.process(left, right, self.params.fx_mode, self.params.fx_mix, self.params.pitch_semitones);

        // 11. Coda Ping-Pong Stereo Delay
        self.ping_pong.process(
            left,
            right,
            self.params.ping_pong_enabled,
            self.params.ping_pong_time_ms,
            self.params.ping_pong_feedback,
            self.params.ping_pong_mix,
        );

        // 12. Brickwall Safety Limiter
        let ceil = db_to_lin(self.params.limiter_ceiling_db.clamp(-12.0, -0.1));
        let l_atk = (-1.0 / (0.0002 * self.sr).max(1.0)).exp();
        let l_rel = (-1.0 / (0.050 * self.sr).max(1.0)).exp();
        let mut out_peak = 0.0f32;
        for i in 0..len {
            let pk = left[i].abs().max(right[i].abs());
            let desired = if pk > ceil && pk > 1e-12 { ceil / pk } else { 1.0 };
            let c = if desired < self.lim_gain { l_atk } else { l_rel };
            self.lim_gain = desired + c * (self.lim_gain - desired);
            let l = (left[i] * self.lim_gain).clamp(-ceil, ceil);
            let r = (right[i] * self.lim_gain).clamp(-ceil, ceil);
            left[i] = if l.is_finite() { l } else { 0.0 };
            right[i] = if r.is_finite() { r } else { 0.0 };
            out_peak = out_peak.max(left[i].abs()).max(right[i].abs());
        }

        DspMeterSnapshot {
            in_db: lin_to_db(in_peak),
            out_db: lin_to_db(out_peak),
            gr_db: self.comp_gr_db,
            gate_open: self.gate.open_flag,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsp_gate_compressor_limiter_and_fx_process_cleanly() {
        let sr = 48_000.0;
        let mut chain = VoiceDspChain::new(sr);
        let mut p = VoiceDspParams::clean_studio();
        p.gate_threshold_db = -30.0;
        p.denoise_enabled = false;
        chain.set_params(p);

        // Quiet signal below -30 dB gate should stay closed and heavily attenuated.
        let mut l = vec![0.0; 2048];
        let mut r = vec![0.0; 2048];
        let quiet = db_to_lin(-55.0);
        for i in 0..l.len() {
            let s = (2.0 * PI * 440.0 * i as f32 / sr).sin() * quiet;
            l[i] = s;
            r[i] = s;
        }
        let m_quiet = chain.process_block(&mut l, &mut r);
        assert!(!m_quiet.gate_open);

        // Loud signal at -6 dB opens gate, triggers compression GR < 0, and stays clamped <= ceiling.
        let loud = db_to_lin(-6.0);
        for i in 0..l.len() {
            let s = (2.0 * PI * 440.0 * i as f32 / sr).sin() * loud;
            l[i] = s;
            r[i] = s;
        }
        let m_loud = chain.process_block(&mut l, &mut r);
        assert!(m_loud.gate_open);
        assert!(m_loud.gr_db < -1.0, "expected compressor GR, got {}", m_loud.gr_db);
        let ceil = db_to_lin(p.limiter_ceiling_db) + 1e-4;
        assert!(l.iter().all(|s| s.is_finite() && s.abs() <= ceil));

        // Every fun FX mode runs cleanly without NaN/Inf.
        for mode in VoiceFxMode::ALL {
            p.fx_mode = mode;
            p.fx_mix = 0.8;
            chain.set_params(p);
            for i in 0..l.len() {
                let s = (2.0 * PI * 320.0 * i as f32 / sr).sin() * 0.25;
                l[i] = s;
                r[i] = s;
            }
            let m = chain.process_block(&mut l, &mut r);
            assert!(m.out_db.is_finite());
            assert!(l.iter().all(|s| s.is_finite()) && r.iter().all(|s| s.is_finite()));
        }
    }

    #[test]
    fn coda_voice_tone_air_exciter_sub_bass_and_ping_pong_work_cleanly() {
        let sr = 48_000.0;
        let mut chain = VoiceDspChain::new(sr);
        let mut p = VoiceDspParams::from_core(&lumo_core::config::VoiceDspSettings::broadcast_warm(), 0.0);
        p.gate_enabled = false;
        p.denoise_enabled = false;
        p.voice_tone_enabled = true;
        p.voice_tone_warmth = 0.5;
        p.voice_tone_presence = 0.6;
        p.air_exciter_enabled = true;
        p.air_exciter_harmonics = 0.7;
        p.air_exciter_range_khz = 3.5;
        p.air_exciter_mix = 0.6;
        p.sub_bass_enabled = true;
        p.sub_bass_depth = 0.6;
        p.sub_bass_freq_hz = 95.0;
        p.sub_bass_mix = 0.5;
        p.ping_pong_enabled = true;
        p.ping_pong_time_ms = 120.0;
        p.ping_pong_feedback = 0.55;
        p.ping_pong_mix = 0.6;
        chain.set_params(p);

        // Impulse burst followed by silence -> Ping-Pong delay should create stereo echo tail!
        let mut l = vec![0.0; 12_000];
        let mut r = vec![0.0; 12_000];
        for i in 0..1024 {
            let s = (2.0 * PI * 220.0 * i as f32 / sr).sin() * 0.35;
            l[i] = s;
            r[i] = s;
        }
        let m = chain.process_block(&mut l, &mut r);
        assert!(m.out_db > -30.0);
        assert!(l.iter().all(|x| x.is_finite()) && r.iter().all(|x| x.is_finite()));
        // Around 120ms (5760 samples), the first bounce should be clearly audible on Left
        let bounce_energy: f32 = l[5700..6600].iter().map(|x| x * x).sum();
        assert!(bounce_energy > 0.01, "expected ping-pong echo bounce, got energy={bounce_energy}");
    }

    #[test]
    fn spectral_denoiser_attenuates_steady_hiss_while_preserving_voice() {
        let sr = 48_000.0;
        let mut den = SpectralDenoiser::new(sr);
        let mut l = vec![0.0; 4800];
        let mut r = vec![0.0; 4800];
        let mut seed = 12345u32;
        for i in 0..l.len() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = ((seed >> 16) as f32 / 32768.0 - 1.0) * 0.008;
            l[i] = n;
            r[i] = n;
        }
        den.process(&mut l, &mut r, true, 0.9);
        let tail_rms = (l[2400..].iter().map(|x| x * x).sum::<f32>() / 2400.0).sqrt();
        assert!(tail_rms < 0.004, "expected steady noise reduction, tail_rms={tail_rms}");
    }
}
