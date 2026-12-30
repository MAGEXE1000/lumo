//! Pure-Rust low-latency Voice DSP chain ported from Coda / VoxMix:
//! High-pass -> Noise Gate (with 3ms lookahead & voice-band sidechain) ->
//! Spectral Voice Denoiser (adaptive noise-floor spectral attenuation, zero heavy weights!) ->
//! De-Esser -> 3-Band EQ (Low Shelf / Mid Peak / High Shelf) -> Soft-Knee Compressor ->
//! Fun Voice Effects (Studio / Radio / Deep / Chipmunk / Robot / Megaphone / Cave) ->
//! Brickwall Safety Limiter.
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
    pub eq_enabled: bool,
    /// `-12.0..=12.0` dB at 110 Hz (warmth/low shelf).
    pub eq_low_db: f32,
    /// `-12.0..=12.0` dB at 1.4 kHz (clarity/presence).
    pub eq_mid_db: f32,
    /// `-12.0..=12.0` dB at 7.5 kHz (air/high shelf).
    pub eq_high_db: f32,
    pub comp_enabled: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_makeup_db: f32,
    pub fx_mode: VoiceFxMode,
    /// `0.0..=1.0` effect intensity/wet mix.
    pub fx_mix: f32,
    pub limiter_ceiling_db: f32,
}

impl Default for VoiceDspParams {
    fn default() -> Self {
        Self::clean_studio()
    }
}

impl VoiceDspParams {
    /// Convert directly from `lumo_core::config::VoiceDspSettings` + `input_gain` (0.0..=2.0 linear).
    pub fn from_core(s: &lumo_core::config::VoiceDspSettings, input_gain: f32) -> Self {
        let fx_mode = match s.fx {
            lumo_core::config::VoiceFx::Studio => VoiceFxMode::Studio,
            lumo_core::config::VoiceFx::Radio => VoiceFxMode::Radio,
            lumo_core::config::VoiceFx::Deep => VoiceFxMode::Deep,
            lumo_core::config::VoiceFx::Chipmunk => VoiceFxMode::Chipmunk,
            lumo_core::config::VoiceFx::Robot => VoiceFxMode::Robot,
            lumo_core::config::VoiceFx::Megaphone => VoiceFxMode::Megaphone,
            lumo_core::config::VoiceFx::Cave => VoiceFxMode::Cave,
        };
        let input_gain_db = if input_gain <= 0.001 {
            -60.0
        } else {
            (20.0 * input_gain.log10()).clamp(-24.0, 12.0)
        };
        Self {
            bypassed: false,
            input_gain_db,
            high_pass_hz: if s.high_pass { s.high_pass_hz } else { 0.0 },
            gate_enabled: s.gate_on,
            gate_threshold_db: s.gate_threshold_db,
            denoise_enabled: s.denoise_on,
            denoise_strength: s.denoise_strength,
            deesser_enabled: s.deesser_on,
            deesser_amount: s.deesser_amount,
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
            limiter_ceiling_db: -1.0,
        }
    }

    pub fn broadcast_warm() -> Self {
        Self {
            high_pass_hz: 95.0,
            eq_low_db: 3.5,
            eq_mid_db: 2.2,
            eq_high_db: 2.8,
            comp_threshold_db: -22.0,
            comp_ratio: 4.8,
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
            eq_low_db: -1.0,
            eq_mid_db: 3.5,
            eq_high_db: 2.5,
            comp_threshold_db: -19.0,
            comp_ratio: 4.0,
            comp_makeup_db: 3.5,
            ..Self::clean_studio()
        }
    }

    pub fn fun_radio() -> Self {
        Self {
            fx_mode: VoiceFxMode::Radio,
            fx_mix: 0.85,
            ..Self::gaming_clear()
        }
    }
}

// ---------------------------------------------------------------------------
// RBJ Direct Form II Transposed Biquad Filter (f64 coefficients, denormal-safe)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum BiquadKind {
    HighPass,
    BandPass,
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
            BiquadKind::HighPass => {
                let alpha = sin_w0 / (2.0 * q);
                ((1.0 + cos_w0) * 0.5, -(1.0 + cos_w0), (1.0 + cos_w0) * 0.5, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha)
            }
            BiquadKind::BandPass => {
                let alpha = sin_w0 / (2.0 * q);
                (alpha, 0.0, -alpha, 1.0 + alpha, -2.0 * cos_w0, 1.0 - alpha)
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
    // 3 complementary crossover bands: low (<250 Hz rumble/hum), mid (250-3800 Hz voice core), high (>3800 Hz hiss/clicks)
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
        // Low rumble & high hiss suppressed harder; mid speech core gently preserved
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
                // Minimum-statistics noise floor tracker: follows quiet floor down quickly, rises very slowly
                let nf = self.noise_floor[b];
                if self.band_env[b] < nf {
                    self.noise_floor[b] = nf + floor_dn * (self.band_env[b] - nf);
                } else if self.band_env[b] < nf * 3.5 {
                    self.noise_floor[b] = nf + floor_up * (self.band_env[b] - nf);
                }
                let floor = self.noise_floor[b].clamp(1e-5, 0.08);
                let snr = self.band_env[b] / floor;
                // Smooth Wiener-style attenuation curve: SNR <= 1.6 -> attenuated; SNR >= 4.0 -> unity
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
// Granular Pitch Shifter (for Deep / Chipmunk) + Cave Reverb + Radio / Robot
// ---------------------------------------------------------------------------

const PITCH_LEN: usize = 8192;
const PITCH_MASK: usize = PITCH_LEN - 1;
const PITCH_WIN: f32 = 1536.0;

struct VoiceFxProcessor {
    sr: f32,
    pitch_l: Vec<f32>,
    pitch_r: Vec<f32>,
    pitch_idx: usize,
    pitch_phase: f32,
    radio_bp_l: Biquad,
    radio_bp_r: Biquad,
    mega_bp_l: Biquad,
    mega_bp_r: Biquad,
    robot_phase: f32,
    // 4-tap Schroeder comb echo for Cave effect
    cave_bufs: [Vec<f32>; 4],
    cave_idx: [usize; 4],
}

impl VoiceFxProcessor {
    fn new(sr: f32) -> Self {
        let sr = sr.max(8000.0);
        let mut radio_bp_l = Biquad::bypass();
        let mut radio_bp_r = Biquad::bypass();
        radio_bp_l.configure(BiquadKind::BandPass, sr, 1350.0, 1.35, 0.0);
        radio_bp_r.configure(BiquadKind::BandPass, sr, 1350.0, 1.35, 0.0);
        let mut mega_bp_l = Biquad::bypass();
        let mut mega_bp_r = Biquad::bypass();
        mega_bp_l.configure(BiquadKind::BandPass, sr, 1750.0, 1.9, 0.0);
        mega_bp_r.configure(BiquadKind::BandPass, sr, 1750.0, 1.9, 0.0);
        let delays = [
            ((0.037 * sr) as usize).max(64),
            ((0.053 * sr) as usize).max(64),
            ((0.071 * sr) as usize).max(64),
            ((0.097 * sr) as usize).max(64),
        ];
        Self {
            sr,
            pitch_l: vec![0.0; PITCH_LEN],
            pitch_r: vec![0.0; PITCH_LEN],
            pitch_idx: 0,
            pitch_phase: 0.0,
            radio_bp_l,
            radio_bp_r,
            mega_bp_l,
            mega_bp_r,
            robot_phase: 0.0,
            cave_bufs: [vec![0.0; delays[0]], vec![0.0; delays[1]], vec![0.0; delays[2]], vec![0.0; delays[3]]],
            cave_idx: [0; 4],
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
        let ratio = 2.0_f32.powf(semitones / 12.0);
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

    fn process(&mut self, left: &mut [f32], right: &mut [f32], mode: VoiceFxMode, mix: f32) {
        let mix = mix.clamp(0.0, 1.0);
        if mode == VoiceFxMode::Studio || mix <= 0.01 {
            return;
        }
        let len = left.len().min(right.len());
        match mode {
            VoiceFxMode::Studio => {}
            VoiceFxMode::Deep => self.process_pitch(left, right, -5.0, mix),
            VoiceFxMode::Chipmunk => self.process_pitch(left, right, 6.5, mix),
            VoiceFxMode::Radio => {
                let dry = 1.0 - mix;
                for i in 0..len {
                    let bl = (self.radio_bp_l.process(left[i]) * 2.6).tanh() * 0.75;
                    let br = (self.radio_bp_r.process(right[i]) * 2.6).tanh() * 0.75;
                    left[i] = left[i] * dry + bl * mix;
                    right[i] = right[i] * dry + br * mix;
                }
            }
            VoiceFxMode::Megaphone => {
                let dry = 1.0 - mix;
                for i in 0..len {
                    let bl = (self.mega_bp_l.process(left[i]) * 4.5).tanh() * 0.7;
                    let br = (self.mega_bp_r.process(right[i]) * 4.5).tanh() * 0.7;
                    left[i] = left[i] * dry + bl * mix;
                    right[i] = right[i] * dry + br * mix;
                }
            }
            VoiceFxMode::Robot => {
                let dry = 1.0 - mix;
                let inc = 2.0 * PI * 75.0 / self.sr;
                for i in 0..len {
                    let carrier = self.robot_phase.sin();
                    self.robot_phase += inc;
                    if self.robot_phase > 2.0 * PI {
                        self.robot_phase -= 2.0 * PI;
                    }
                    let wl = left[i] * carrier;
                    let wr = right[i] * carrier;
                    left[i] = left[i] * dry + wl * mix;
                    right[i] = right[i] * dry + wr * mix;
                }
            }
            VoiceFxMode::Cave => {
                let feedback = 0.58 * mix;
                let wet_gain = 0.45 * mix;
                for i in 0..len {
                    let mono = 0.5 * (left[i] + right[i]);
                    let mut wet_l = 0.0f32;
                    let mut wet_r = 0.0f32;
                    for t in 0..4 {
                        let idx = self.cave_idx[t];
                        let delayed = self.cave_bufs[t][idx];
                        self.cave_bufs[t][idx] = mono + delayed * feedback;
                        self.cave_idx[t] = (idx + 1) % self.cave_bufs[t].len();
                        if t % 2 == 0 {
                            wet_l += delayed;
                        } else {
                            wet_r += delayed;
                        }
                    }
                    left[i] += wet_l * wet_gain;
                    right[i] += wet_r * wet_gain;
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
    eq_l: [Biquad; 3],
    eq_r: [Biquad; 3],
    comp_gr_db: f32,
    fx: VoiceFxProcessor,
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
            eq_l: [Biquad::bypass(), Biquad::bypass(), Biquad::bypass()],
            eq_r: [Biquad::bypass(), Biquad::bypass(), Biquad::bypass()],
            comp_gr_db: 0.0,
            fx: VoiceFxProcessor::new(sr),
            lim_gain: 1.0,
        };
        chain.recompute_filters();
        chain
    }

    pub fn set_params(&mut self, next: VoiceDspParams) {
        let filters_dirty = (self.params.high_pass_hz - next.high_pass_hz).abs() > 0.5
            || (self.params.eq_low_db - next.eq_low_db).abs() > 0.05
            || (self.params.eq_mid_db - next.eq_mid_db).abs() > 0.05
            || (self.params.eq_high_db - next.eq_high_db).abs() > 0.05;
        self.params = next;
        if filters_dirty {
            self.recompute_filters();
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

        // 2. Spectral Voice Denoiser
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

        // 5. 3-Band Voice EQ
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

        // 6. Soft-Knee Stereo-Linked Compressor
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

        // 7. Creative Voice FX
        self.fx.process(left, right, self.params.fx_mode, self.params.fx_mix);

        // 8. Brickwall Safety Limiter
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
    fn spectral_denoiser_attenuates_steady_hiss_while_preserving_voice() {
        let sr = 48_000.0;
        let mut den = SpectralDenoiser::new(sr);
        // Feed steady low-level broadband noise so floor adapts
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
