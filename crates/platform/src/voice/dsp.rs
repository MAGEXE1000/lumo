//! Pure-Rust zero-allocation-on-audio-thread Studio Voice DSP chain for Lumo:
//! 1. High-Pass Rumble Filter (`75 Hz` default)
//! 2. Overlap-Add STFT Wiener + Voice-Activity-Aware Spectral Denoiser (256-pt Hann, 128-pt hop,
//!    ~5.3 ms latency at 48 kHz, 100% pre-allocated fixed arrays — zero heap allocs on audio thread!)
//! 3. Broadcast Noise Gate (RMS+peak envelope, 4 dB hysteresis, 3 ms clickless attack, configurable
//!    `gate_hold_ms` & exponential `gate_release_ms`)
//! 4. Sibilance De-Esser
//! 5. Inverted-T (`⊥`) Tone / Color XY Pad (`tone_x: -1..1`, `tone_y: 0..1`) + Coda Voice Tone
//! 6. Air Exciter (HF harmonic shimmer) + Sub-Bass Enhancer (octave divider)
//! 7. Smoothly Zippered 3-Band EQ (120 Hz Low Shelf / 1.2 kHz Mid Bell / 6 kHz High Shelf)
//! 8. Hybrid RMS+Peak Soft-Knee (`6 dB`) Compressor with optional Auto-Makeup Gain
//! 9. Independent Chainable Fun FX (all fixed-buffer, zero-alloc on callback):
//!    - **Autotune** (real-time YIN pitch detector 75–650 Hz -> Key/Scale snap -> dual-tap Hann shifter)
//!    - **Pitch Shift** (`-12..+12` semitones dual-tap Hann shifter)
//!    - **Robot** (ring-mod + metallic comb resonator)
//!    - **Megaphone** (450 Hz–3.2 kHz bandpass + transistor overdrive)
//!    - **Ear Destroyer** (massive bass/mid boost + asymmetric foldback + sample-rate grit, safely brickwalled)
//!    - **Cave / Hall Reverb** (4 parallel Schroeder combs + 2 allpass diffusers in pre-allocated arrays)
//!    - Legacy `VoiceFxMode` compatibility (`Radio`, `Deep`, `Chipmunk`, `Robot`, `Megaphone`, `Cave`)
//! 10. Ping-Pong Stereo Bouncing Delay
//! 11. Brickwall Safety Limiter (`-0.5 dBFS` soft ceiling, `-1.0 dBFS` when Ear Destroyer active).
use std::f32::consts::{PI, TAU};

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

/// Fun / Studio creative voice effect mode (legacy single-selector compatibility).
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

/// Complete lock-free-swappable DSP parameters for Lumo's Studio Voice Mixer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceDspParams {
    pub bypassed: bool,
    pub input_gain_db: f32,
    pub high_pass_hz: f32,
    // Upgraded Broadcast Noise Gate
    pub gate_enabled: bool,
    pub gate_threshold_db: f32,
    pub gate_hold_ms: f32,
    pub gate_release_ms: f32,
    // STFT Wiener AI Noise Reduction
    pub denoise_enabled: bool,
    /// `0.0..=1.0` noise reduction intensity.
    pub denoise_strength: f32,
    // De-Esser
    pub deesser_enabled: bool,
    /// `0.0..=1.0` sibilance control intensity.
    pub deesser_amount: f32,
    // Inverted-T (⊥) Tone / Color XY Pad
    /// `-1.0..=1.0` (`< 0` = Warm, `> 0` = Bright).
    pub tone_x: f32,
    /// `0.0..=1.0` Color / tube harmonics + 2.8 kHz presence lift.
    pub tone_y: f32,
    // Coda Voice Tone (preserved for backwards compat with existing presets)
    pub voice_tone_enabled: bool,
    pub voice_tone_warmth: f32,
    pub voice_tone_presence: f32,
    // Coda Air Exciter
    pub air_exciter_enabled: bool,
    pub air_exciter_harmonics: f32,
    pub air_exciter_range_khz: f32,
    pub air_exciter_mix: f32,
    // Coda Sub-Bass Enhancer
    pub sub_bass_enabled: bool,
    pub sub_bass_depth: f32,
    pub sub_bass_freq_hz: f32,
    pub sub_bass_mix: f32,
    // 3-Band EQ (120 Hz / 1.2 kHz / 6 kHz)
    pub eq_enabled: bool,
    pub eq_low_db: f32,
    pub eq_mid_db: f32,
    pub eq_high_db: f32,
    // Soft-Knee Hybrid RMS+Peak Compressor
    pub comp_enabled: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_makeup_db: f32,
    pub comp_auto_makeup: bool,
    // Legacy single FX mode selector
    pub fx_mode: VoiceFxMode,
    pub fx_mix: f32,
    // Independent Chainable Fun FX
    pub ear_destroyer: bool,
    pub ear_destroyer_amt: f32,
    pub autotune: bool,
    pub autotune_speed: f32,
    pub autotune_key: u8,
    pub autotune_scale: u8,
    pub pitch_shift: bool,
    pub pitch_semitones: f32,
    pub robot: bool,
    pub robot_freq: f32,
    pub robot_mix: f32,
    pub megaphone: bool,
    pub megaphone_drive: f32,
    pub reverb: bool,
    pub reverb_size: f32,
    pub reverb_mix: f32,
    pub bitcrush: bool,
    pub bitcrush_amt: f32,
    pub chopper: bool,
    pub chopper_rate: f32,
    pub chopper_depth: f32,
    pub chorus: bool,
    pub chorus_depth: f32,
    pub chorus_mix: f32,
    pub flanger: bool,
    pub flanger_rate: f32,
    pub flanger_depth: f32,
    pub alien_wah: bool,
    pub alien_rate: f32,
    pub alien_depth: f32,
    // Coda Ping-Pong Stereo Delay
    pub ping_pong_enabled: bool,
    pub ping_pong_time_ms: f32,
    pub ping_pong_feedback: f32,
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
        Self {
            bypassed: false,
            input_gain_db: input_gain_db.clamp(-24.0, 18.0),
            high_pass_hz: if s.high_pass { s.high_pass_hz } else { 0.0 },
            gate_enabled: s.gate_on,
            gate_threshold_db: s.gate_threshold_db,
            gate_hold_ms: s.gate_hold_ms,
            gate_release_ms: s.gate_release_ms,
            denoise_enabled: s.denoise_on,
            denoise_strength: s.ai_noise_strength.max(s.denoise_strength),
            deesser_enabled: s.deesser_on,
            deesser_amount: s.deesser_amount,
            tone_x: s.tone_x,
            tone_y: s.tone_y,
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
            comp_auto_makeup: s.comp_auto_makeup,
            // Legacy single-selector FX is retired so hidden presets can never bleed when all toggles are OFF.
            fx_mode: VoiceFxMode::Studio,
            fx_mix: 0.0,
            ear_destroyer: s.fun_fx.ear_destroyer,
            ear_destroyer_amt: s.fun_fx.ear_destroyer_amt,
            autotune: s.fun_fx.autotune,
            autotune_speed: s.fun_fx.autotune_speed,
            autotune_key: s.fun_fx.autotune_key,
            autotune_scale: s.fun_fx.autotune_scale,
            pitch_shift: s.fun_fx.pitch_shift,
            pitch_semitones: s.fun_fx.pitch_semitones,
            robot: s.fun_fx.robot,
            robot_freq: s.fun_fx.robot_freq,
            robot_mix: s.fun_fx.robot_mix,
            megaphone: s.fun_fx.megaphone,
            megaphone_drive: s.fun_fx.megaphone_drive,
            reverb: s.fun_fx.reverb,
            reverb_size: s.fun_fx.reverb_size,
            reverb_mix: s.fun_fx.reverb_mix,
            bitcrush: s.fun_fx.bitcrush,
            bitcrush_amt: s.fun_fx.bitcrush_amt,
            chopper: s.fun_fx.chopper,
            chopper_rate: s.fun_fx.chopper_rate,
            chopper_depth: s.fun_fx.chopper_depth,
            chorus: s.fun_fx.chorus,
            chorus_depth: s.fun_fx.chorus_depth,
            chorus_mix: s.fun_fx.chorus_mix,
            flanger: s.fun_fx.flanger,
            flanger_rate: s.fun_fx.flanger_rate,
            flanger_depth: s.fun_fx.flanger_depth,
            alien_wah: s.fun_fx.alien_wah,
            alien_rate: s.fun_fx.alien_rate,
            alien_depth: s.fun_fx.alien_depth,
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
            high_pass_hz: 75.0,
            gate_enabled: true,
            gate_threshold_db: -46.0,
            gate_hold_ms: 65.0,
            gate_release_ms: 140.0,
            denoise_enabled: false,
            denoise_strength: 0.45,
            deesser_enabled: true,
            deesser_amount: 0.45,
            tone_x: 0.0,
            tone_y: 0.0,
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
            eq_mid_db: 1.0,
            eq_high_db: 2.0,
            comp_enabled: true,
            comp_threshold_db: -20.0,
            comp_ratio: 3.5,
            comp_makeup_db: 3.0,
            comp_auto_makeup: true,
            fx_mode: VoiceFxMode::Studio,
            fx_mix: 0.0,
            ear_destroyer: false,
            ear_destroyer_amt: 0.85,
            autotune: false,
            autotune_speed: 0.85,
            autotune_key: 0,
            autotune_scale: 1,
            pitch_shift: false,
            pitch_semitones: 0.0,
            robot: false,
            robot_freq: 135.0,
            robot_mix: 0.75,
            megaphone: false,
            megaphone_drive: 0.65,
            reverb: false,
            reverb_size: 0.55,
            reverb_mix: 0.35,
            bitcrush: false,
            bitcrush_amt: 0.75,
            chopper: false,
            chopper_rate: 12.0,
            chopper_depth: 0.85,
            chorus: false,
            chorus_depth: 0.75,
            chorus_mix: 0.65,
            flanger: false,
            flanger_rate: 1.2,
            flanger_depth: 0.80,
            alien_wah: false,
            alien_rate: 3.2,
            alien_depth: 0.80,
            ping_pong_enabled: false,
            ping_pong_time_ms: 280.0,
            ping_pong_feedback: 0.45,
            ping_pong_mix: 0.35,
            limiter_ceiling_db: -0.3,
        }
    }

    pub fn broadcast_warm() -> Self {
        Self {
            high_pass_hz: 75.0,
            tone_x: -0.35,
            tone_y: 0.35,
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
            tone_x: 0.25,
            tone_y: 0.25,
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
// Crystal-Clear HD Overlap-Add STFT Wiener + Full-Band VAD Spectral Denoiser
// (512-sample root-Hann window, 128-sample hop = 75% overlap, 93.75 Hz/bin,
//  100% pre-allocated fixed arrays — zero heap allocs on audio thread!)
// ---------------------------------------------------------------------------

const STFT_N: usize = 512;
const STFT_HOP: usize = 128;
const STFT_BINS: usize = STFT_N / 2 + 1;

#[inline]
fn fft512_in_place(re: &mut [f32; STFT_N], im: &mut [f32; STFT_N], inverse: bool) {
    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..STFT_N {
        let mut bit = STFT_N >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let sign = if inverse { 1.0_f32 } else { -1.0_f32 };
    let mut len = 2usize;
    while len <= STFT_N {
        let half = len >> 1;
        let ang = sign * TAU / len as f32;
        let (w_sin, w_cos) = ang.sin_cos();
        let mut i = 0usize;
        while i < STFT_N {
            let mut wr = 1.0_f32;
            let mut wi = 0.0_f32;
            for k in 0..half {
                let u = i + k;
                let v = u + half;
                let tr = re[v] * wr - im[v] * wi;
                let ti = re[v] * wi + im[v] * wr;
                re[v] = re[u] - tr;
                im[v] = im[u] - ti;
                re[u] += tr;
                im[u] += ti;
                let next_wr = wr * w_cos - wi * w_sin;
                wi = wr * w_sin + wi * w_cos;
                wr = next_wr;
            }
            i += len;
        }
        len <<= 1;
    }
    if inverse {
        let inv = 1.0 / STFT_N as f32;
        for i in 0..STFT_N {
            re[i] *= inv;
            im[i] *= inv;
        }
    }
}

struct StftChannel {
    in_buf: [f32; STFT_N],
    ola: [f32; STFT_N],
    out_q: [f32; STFT_HOP],
    pos: usize,
    re: [f32; STFT_N],
    im: [f32; STFT_N],
}

impl StftChannel {
    fn new() -> Self {
        Self {
            in_buf: [0.0; STFT_N],
            ola: [0.0; STFT_N],
            out_q: [0.0; STFT_HOP],
            pos: 0,
            re: [0.0; STFT_N],
            im: [0.0; STFT_N],
        }
    }
}

struct StftSpectralDenoiser {
    sr: f32,
    window: [f32; STFT_N],
    ch_l: StftChannel,
    ch_r: StftChannel,
    noise_psd: [f32; STFT_BINS],
    prev_gain: [f32; STFT_BINS],
    prev_post_snr: [f32; STFT_BINS],
    vad_smooth: f32,
    vad_hold: u32,
    frames_seen: u32,
}

impl StftSpectralDenoiser {
    fn new(sr: f32) -> Self {
        let mut window = [0.0_f32; STFT_N];
        for (i, w) in window.iter_mut().enumerate() {
            // Root-Hann window: analysis * synthesis = Hann. At 75% overlap (hop=N/4),
            // sum of 4 overlapped Hann windows is exactly 2.0 -> multiply synthesis by 0.5 for exact 1.000 COLA!
            let hann = 0.5 * (1.0 - (TAU * i as f32 / STFT_N as f32).cos());
            *w = hann.sqrt();
        }
        Self {
            sr: sr.max(8000.0),
            window,
            ch_l: StftChannel::new(),
            ch_r: StftChannel::new(),
            noise_psd: [1e-6; STFT_BINS],
            prev_gain: [1.0; STFT_BINS],
            prev_post_snr: [1.0; STFT_BINS],
            vad_smooth: 0.0,
            vad_hold: 0,
            frames_seen: 0,
        }
    }

    fn process_hop(&mut self, strength: f32) {
        let s = strength.clamp(0.0, 1.0);
        for i in 0..STFT_N {
            let w = self.window[i];
            self.ch_l.re[i] = self.ch_l.in_buf[i] * w;
            self.ch_l.im[i] = 0.0;
            self.ch_r.re[i] = self.ch_r.in_buf[i] * w;
            self.ch_r.im[i] = 0.0;
        }
        fft512_in_place(&mut self.ch_l.re, &mut self.ch_l.im, false);
        fft512_in_place(&mut self.ch_r.re, &mut self.ch_r.im, false);

        let bin_hz = self.sr / STFT_N as f32;
        let speech_lo = ((80.0 / bin_hz).floor() as usize).clamp(1, STFT_BINS - 1);
        let speech_hi = ((4500.0 / bin_hz).ceil() as usize).clamp(speech_lo + 1, STFT_BINS - 1);

        let warmup = self.frames_seen < 10;
        self.frames_seen = self.frames_seen.saturating_add(1);

        let speech_active = if warmup {
            self.vad_smooth = 0.0;
            self.vad_hold = 0;
            false
        } else {
            // Compute voice-band energy & spectral peakiness (harmonicity proxy for full-band VAD)
            let mut speech_snr_sum = 0.0_f32;
            let mut speech_peak = 0.0_f32;
            let mut speech_mean = 0.0_f32;
            let speech_count = (speech_hi - speech_lo) as f32;
            for k in speech_lo..speech_hi {
                let pl = self.ch_l.re[k] * self.ch_l.re[k] + self.ch_l.im[k] * self.ch_l.im[k];
                let pr = self.ch_r.re[k] * self.ch_r.re[k] + self.ch_r.im[k] * self.ch_r.im[k];
                let p = pl.max(pr);
                let nf = self.noise_psd[k].max(1e-9);
                speech_snr_sum += (p / nf).min(40.0);
                speech_peak = speech_peak.max(p);
                speech_mean += p;
            }
            let avg_speech_snr = speech_snr_sum / speech_count.max(1.0);
            let crest = if speech_mean > 1e-10 {
                speech_peak / (speech_mean / speech_count.max(1.0))
            } else {
                1.0
            };
            let vad_inst = (((avg_speech_snr - 2.1) / 3.0).clamp(0.0, 1.0)
                * ((crest - 4.0) / 3.5).clamp(0.0, 1.0))
            .clamp(0.0, 1.0);
            let vad_alpha = if vad_inst > self.vad_smooth { 0.45 } else { 0.06 };
            self.vad_smooth += vad_alpha * (vad_inst - self.vad_smooth);
            // ~180 ms hangover (68 hops @ 2.67 ms/hop) protects trailing consonants & sibilants (4.5-16 kHz)
            let hangover_hops = ((0.180 * self.sr) / STFT_HOP as f32).round() as u32;
            if self.vad_smooth > 0.25 {
                self.vad_hold = hangover_hops;
            } else if self.vad_hold > 0 {
                self.vad_hold -= 1;
            }
            self.vad_smooth > 0.25 || self.vad_hold > 0
        };

        // Perceptually transparent suppression floor: preserves crisp air & avoids muffled underwater feel
        let min_gain = db_to_lin(-(8.0 + s * 18.0));
        let oversub_speech = 0.65 + s * 0.75;
        let oversub_silence = 1.2 + s * 2.8;
        let alpha_dd = 0.88_f32;

        let mut raw_gains = [1.0_f32; STFT_BINS];
        for k in 0..STFT_BINS {
            let pl = self.ch_l.re[k] * self.ch_l.re[k] + self.ch_l.im[k] * self.ch_l.im[k];
            let pr = self.ch_r.re[k] * self.ch_r.re[k] + self.ch_r.im[k] * self.ch_r.im[k];
            let power = pl.max(pr);

            // Unbiased noise floor tracking (does not collapse on exponential white-noise FFT bins!):
            // Whenever speech_active is true, FREEZE noise_psd across ALL bins (80 Hz - 16 kHz!)
            // so s/t/f/k consonants & airy top-end are never learned as noise.
            let nf = self.noise_psd[k];
            if warmup {
                self.noise_psd[k] = if self.frames_seen <= 1 { power.max(1e-9) } else { nf * 0.75 + power * 0.25 };
            } else if !speech_active {
                let ratio = power / nf.max(1e-9);
                if ratio < 5.0 {
                    let rate = if power < nf { 0.04 } else { 0.06 };
                    self.noise_psd[k] = nf + rate * (power - nf);
                }
            } else if power < nf * 0.5 {
                // Only nudge down during speech if true silence floor dropped significantly
                self.noise_psd[k] = nf * 0.98 + power * 0.02;
            }

            let noise = self.noise_psd[k].max(1e-9);
            let post_snr = (power / noise).min(1000.0);
            let prev_g = self.prev_gain[k];
            let sub = if speech_active { 1.15 } else { 1.9 };
            let prio_snr = alpha_dd * (prev_g * prev_g * self.prev_post_snr[k])
                + (1.0 - alpha_dd) * (post_snr - sub).max(0.0);

            // High-SNR transparent bypass: any clear vocal harmonic or crisp consonant during speech
            // gets EXACT unity 1.0 gain — zero degradation to studio mic clarity!
            let wiener = if speech_active && (prio_snr > 3.5 || post_snr > 5.0) {
                1.0
            } else {
                let eff_over = if speech_active { oversub_speech } else { oversub_silence };
                (prio_snr / (prio_snr + eff_over)).clamp(min_gain, 1.0)
            };
            let wet_g = (1.0 - s) * 0.35 + (1.0 - (1.0 - s) * 0.35) * wiener;

            let g_smooth = if wet_g > prev_g { 0.60 } else { 0.24 };
            let g = (prev_g + g_smooth * (wet_g - prev_g)).clamp(min_gain, 1.0);
            self.prev_gain[k] = g;
            self.prev_post_snr[k] = post_snr;
            raw_gains[k] = g;
        }

        // 3-bin frequency smoothing removes isolated musical-noise pings without dulling formants
        for k in 0..STFT_BINS {
            let g = if k > 0 && k + 1 < STFT_BINS {
                0.15 * raw_gains[k - 1] + 0.70 * raw_gains[k] + 0.15 * raw_gains[k + 1]
            } else {
                raw_gains[k]
            };
            self.ch_l.re[k] *= g;
            self.ch_l.im[k] *= g;
            self.ch_r.re[k] *= g;
            self.ch_r.im[k] *= g;
            if k > 0 && k < STFT_N / 2 {
                let mk = STFT_N - k;
                self.ch_l.re[mk] *= g;
                self.ch_l.im[mk] *= g;
                self.ch_r.re[mk] *= g;
                self.ch_r.im[mk] *= g;
            }
        }

        fft512_in_place(&mut self.ch_l.re, &mut self.ch_l.im, true);
        fft512_in_place(&mut self.ch_r.re, &mut self.ch_r.im, true);

        // 75%-overlap root-Hann OLA synthesis scaled by 0.5 -> exact 1.000 unity reconstruction!
        for i in 0..STFT_N {
            let w = self.window[i] * 0.5;
            self.ch_l.ola[i] += self.ch_l.re[i] * w;
            self.ch_r.ola[i] += self.ch_r.re[i] * w;
        }
        self.ch_l.out_q.copy_from_slice(&self.ch_l.ola[..STFT_HOP]);
        self.ch_r.out_q.copy_from_slice(&self.ch_r.ola[..STFT_HOP]);
        self.ch_l.ola.copy_within(STFT_HOP..STFT_N, 0);
        self.ch_r.ola.copy_within(STFT_HOP..STFT_N, 0);
        self.ch_l.ola[STFT_N - STFT_HOP..].fill(0.0);
        self.ch_r.ola[STFT_N - STFT_HOP..].fill(0.0);
    }

    fn reset(&mut self) {
        self.ch_l.in_buf.fill(0.0);
        self.ch_l.ola.fill(0.0);
        self.ch_l.out_q.fill(0.0);
        self.ch_l.pos = 0;
        self.ch_r.in_buf.fill(0.0);
        self.ch_r.ola.fill(0.0);
        self.ch_r.out_q.fill(0.0);
        self.ch_r.pos = 0;
        self.prev_gain.fill(1.0);
        self.prev_post_snr.fill(1.0);
        self.vad_smooth = 0.0;
        self.vad_hold = 0;
        self.frames_seen = 0;
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, strength: f32) {
        if !enabled || strength <= 0.01 {
            return;
        }
        let len = left.len().min(right.len());
        let tail = STFT_N - STFT_HOP;
        for i in 0..len {
            let p = self.ch_l.pos;
            self.ch_l.in_buf[tail + p] = left[i];
            self.ch_r.in_buf[tail + p] = right[i];
            left[i] = self.ch_l.out_q[p];
            right[i] = self.ch_r.out_q[p];
            self.ch_l.pos += 1;
            if self.ch_l.pos >= STFT_HOP {
                self.process_hop(strength);
                self.ch_l.in_buf.copy_within(STFT_HOP..STFT_N, 0);
                self.ch_r.in_buf.copy_within(STFT_HOP..STFT_N, 0);
                self.ch_l.pos = 0;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Broadcast Noise Gate (3ms Lookahead + 4 dB Hysteresis + Configurable Hold/Release)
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
    sc_rms_sq: f32,
    sc_peak: f32,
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
            sc_rms_sq: 0.0,
            sc_peak: 0.0,
            la_delay: ((0.003 * sr) as usize).clamp(1, MAX_LOOKAHEAD - 1),
            la_l: [0.0; MAX_LOOKAHEAD],
            la_r: [0.0; MAX_LOOKAHEAD],
            la_idx: 0,
        }
    }

    fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        enabled: bool,
        threshold_db: f32,
        hold_ms: f32,
        release_ms: f32,
    ) {
        if !enabled {
            self.env_gain = 1.0;
            self.open_flag = true;
            return;
        }
        let open_th = db_to_lin(threshold_db.clamp(-80.0, 0.0));
        // 4.5 dB hysteresis keeps breathy/quiet word tails completely smooth with zero chatter
        let close_th = db_to_lin((threshold_db - 4.5).clamp(-84.5, -4.5));
        let floor_gain = db_to_lin(-54.0);
        let atk = (-1.0 / (0.0025 * self.sr).max(1.0)).exp();
        let rel_sec = (release_ms.clamp(20.0, 800.0) * 0.001).max(0.02);
        let rel = (-1.0 / (rel_sec * self.sr).max(1.0)).exp();
        let hold = ((hold_ms.clamp(0.0, 500.0) * 0.001) * self.sr) as u32;
        let hp_alpha = (2.0 * PI * 100.0 / self.sr).clamp(0.004, 0.20);
        let lp_alpha = (2.0 * PI * 7500.0 / self.sr).clamp(0.20, 0.90);
        let pk_att = (-1.0 / (0.0006 * self.sr).max(1.0)).exp();
        let pk_rel = (-1.0 / (0.018 * self.sr).max(1.0)).exp();
        let rms_alpha = 1.0 - (-1.0 / (0.008 * self.sr).max(1.0)).exp();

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
            let ec = if det > self.sc_peak { pk_att } else { pk_rel };
            self.sc_peak = det + ec * (self.sc_peak - det);
            self.sc_rms_sq += rms_alpha * (det * det - self.sc_rms_sq);
            let rms = self.sc_rms_sq.max(0.0).sqrt();
            // Hybrid peak + RMS level keeps fast consonants open while tracking speech body smoothly
            let level = 0.55 * self.sc_peak + 0.45 * rms;

            match self.state {
                GateState::Closed => {
                    if level >= open_th {
                        self.state = GateState::Open;
                        self.hold_counter = hold;
                    }
                }
                GateState::Open => {
                    if level >= close_th {
                        self.hold_counter = hold;
                    } else if hold > 0 {
                        self.state = GateState::Hold;
                        self.hold_counter = hold;
                    } else {
                        self.state = GateState::Closed;
                    }
                }
                GateState::Hold => {
                    if level >= open_th {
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
// Inverted-T (⊥) Tone / Color XY Pad + Voice Tone Shaper
// ---------------------------------------------------------------------------

struct ToneXyPad {
    sr: f32,
    low_l: Biquad,
    low_r: Biquad,
    pres_l: Biquad,
    pres_r: Biquad,
    high_l: Biquad,
    high_r: Biquad,
}

impl ToneXyPad {
    fn new(sr: f32) -> Self {
        Self {
            sr: sr.max(8000.0),
            low_l: Biquad::bypass(),
            low_r: Biquad::bypass(),
            pres_l: Biquad::bypass(),
            pres_r: Biquad::bypass(),
            high_l: Biquad::bypass(),
            high_r: Biquad::bypass(),
        }
    }

    fn configure(&mut self, tone_x: f32, tone_y: f32) {
        let x = tone_x.clamp(-1.0, 1.0);
        let y = tone_y.clamp(0.0, 1.0);
        // x < 0 (Warm): +0..+5 dB @ 220 Hz shelf & -0..-4 dB @ 6.5 kHz de-harsh
        // x > 0 (Bright): -0..-3.5 dB @ 260 Hz mud clean & +0..+5.5 dB @ 5.5 kHz air shelf
        let (low_freq, low_db, high_freq, high_db) = if x < 0.0 {
            let w = -x;
            (220.0, w * 5.0, 6500.0, -w * 4.0)
        } else {
            (260.0, -x * 3.5, 5500.0, x * 5.5)
        };
        let pres_db = y * 3.5; // 2.8 kHz presence lift
        self.low_l.configure(BiquadKind::LowShelf, self.sr, low_freq, 0.707, low_db);
        self.low_r.configure(BiquadKind::LowShelf, self.sr, low_freq, 0.707, low_db);
        self.pres_l.configure(BiquadKind::Peaking, self.sr, 2800.0, 1.15, pres_db);
        self.pres_r.configure(BiquadKind::Peaking, self.sr, 2800.0, 1.15, pres_db);
        self.high_l.configure(BiquadKind::HighShelf, self.sr, high_freq, 0.707, high_db);
        self.high_r.configure(BiquadKind::HighShelf, self.sr, high_freq, 0.707, high_db);
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], tone_x: f32, tone_y: f32) {
        if tone_x.abs() < 0.005 && tone_y < 0.005 {
            return;
        }
        let y = tone_y.clamp(0.0, 1.0);
        let drive = 1.0 + y * 2.2;
        let norm = 1.0 / drive.tanh();
        let wet_sat = y * 0.42;
        let len = left.len().min(right.len());
        for i in 0..len {
            let mut l = self.high_l.process(self.pres_l.process(self.low_l.process(left[i])));
            let mut r = self.high_r.process(self.pres_r.process(self.low_r.process(right[i])));
            if wet_sat > 0.005 {
                // Smooth asymmetric warm-tube harmonic saturation
                let sl = ((l * drive + 0.14 * l * l * drive).tanh()) * norm;
                let sr = ((r * drive + 0.14 * r * r * drive).tanh()) * norm;
                l = l * (1.0 - wet_sat) + sl * wet_sat;
                r = r * (1.0 - wet_sat) + sr * wet_sat;
            }
            left[i] = l;
            right[i] = r;
        }
    }
}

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
// Air Exciter & Sub-Bass Enhancer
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
        let mut s = Self { sr: sr.max(8000.0), hp_l: Biquad::bypass(), hp_r: Biquad::bypass(), dc_l: 0.0, dc_r: 0.0 };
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
        let len = left.len().min(right.len());
        for i in 0..len {
            let (xl, xr) = (left[i], right[i]);
            let hi_l = self.hp_l.process(xl) * drive;
            let hi_r = self.hp_r.process(xr) * drive;
            let sat_l = (hi_l + 0.16 * hi_l * hi_l).tanh();
            let sat_r = (hi_r + 0.16 * hi_r * hi_r).tanh();
            self.dc_l += 0.005 * (sat_l - self.dc_l);
            self.dc_r += 0.005 * (sat_r - self.dc_r);
            left[i] = xl + (sat_l - self.dc_l).clamp(-0.9, 0.9) * wet_mix;
            right[i] = xr + (sat_r - self.dc_r).clamp(-0.9, 0.9) * wet_mix;
        }
    }
}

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
            let (xl, xr) = (left[i], right[i]);
            self.det_lp_l += det_alpha * (xl - self.det_lp_l);
            self.det_lp_r += det_alpha * (xr - self.det_lp_r);
            if self.prev_l <= 0.0 && self.det_lp_l > 0.0 { self.div_l = -self.div_l; }
            if self.prev_r <= 0.0 && self.det_lp_r > 0.0 { self.div_r = -self.div_r; }
            self.prev_l = self.det_lp_l;
            self.prev_r = self.det_lp_r;
            let (al, ar) = (xl.abs(), xr.abs());
            self.env_l += (if al > self.env_l { env_att } else { env_rel }) * (al - self.env_l);
            self.env_r += (if ar > self.env_r { env_att } else { env_rel }) * (ar - self.env_r);
            let raw_l = if self.env_l > 1e-4 { self.div_l * self.env_l * gain } else { 0.0 };
            let raw_r = if self.env_r > 1e-4 { self.div_r * self.env_r * gain } else { 0.0 };
            left[i] = xl + self.sub_lp_l.process(raw_l).clamp(-0.9, 0.9) * m;
            right[i] = xr + self.sub_lp_r.process(raw_r).clamp(-0.9, 0.9) * m;
        }
    }
}

// ---------------------------------------------------------------------------
// Real-Time YIN Pitch Detector + Key/Scale Quantizer + Dual-Tap Autotune
// ---------------------------------------------------------------------------

const YIN_RING: usize = 2048;
const YIN_WIN: usize = 640;
const YIN_MAX_TAU: usize = 900; // ~53 Hz at 48 kHz (covers 55..=900 Hz!)

/// Snap a MIDI note number (fractional) to the nearest scale degree in `key` (`0=C..11=B`) and
/// `scale` (`0=Chromatic, 1=Major, 2=Minor`).
pub fn snap_midi_to_scale(midi: f32, key: u8, scale: u8) -> f32 {
    let k = (key % 12) as i32;
    let allowed: &[i32] = match scale {
        0 => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        2 => &[0, 2, 3, 5, 7, 8, 10], // Natural Minor
        _ => &[0, 2, 4, 5, 7, 9, 11], // Major
    };
    let oct_base = ((midi - k as f32) / 12.0).floor() as i32;
    let mut best_note = midi.round();
    let mut best_dist = f32::MAX;
    for oct in (oct_base - 1)..=(oct_base + 1) {
        for &deg in allowed {
            let candidate = (oct * 12 + k + deg) as f32;
            let dist = (midi - candidate).abs();
            if dist < best_dist {
                best_dist = dist;
                best_note = candidate;
            }
        }
    }
    best_note
}

struct PitchEngine {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    idx: usize,
    phase: f32,
}

const PITCH_LEN: usize = 16384;
const PITCH_MASK: usize = PITCH_LEN - 1;

impl PitchEngine {
    fn new() -> Self {
        Self { buf_l: vec![0.0; PITCH_LEN], buf_r: vec![0.0; PITCH_LEN], idx: 0, phase: 0.0 }
    }

    fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.idx = 0;
        self.phase = 0.0;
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

    fn process(&mut self, left: &mut [f32], right: &mut [f32], semitones: f32, mix: f32) {
        let semi = semitones.clamp(-40.0, 40.0);
        if semi.abs() < 0.05 || mix <= 0.005 {
            return;
        }
        let ratio = 2.0_f32.powf(semi / 12.0);
        // Tighter grain window keeps vocal shifts single & crisp without chorus-like doubling.
        let win = if semi > 12.0 {
            760.0_f32
        } else if semi < -12.0 {
            1800.0_f32
        } else {
            960.0_f32
        };
        let inc = (1.0 - ratio) / win;
        let dry = 1.0 - mix;
        let len = left.len().min(right.len());
        for i in 0..len {
            let (xl, xr) = (left[i], right[i]);
            self.buf_l[self.idx] = xl;
            self.buf_r[self.idx] = xr;
            let p1 = self.phase;
            let p2 = (p1 + 0.5).fract();
            let d1 = 48.0 + p1 * win;
            let d2 = 48.0 + p2 * win;
            let w1 = 0.5 * (1.0 - (TAU * p1).cos());
            let w2 = 0.5 * (1.0 - (TAU * p2).cos());
            let wf = self.idx as f32;
            let wl = Self::read_linear(&self.buf_l, wf - d1) * w1 + Self::read_linear(&self.buf_l, wf - d2) * w2;
            let wr = Self::read_linear(&self.buf_r, wf - d1) * w1 + Self::read_linear(&self.buf_r, wf - d2) * w2;
            left[i] = xl * dry + wl * mix;
            right[i] = xr * dry + wr * mix;
            self.idx = (self.idx + 1) & PITCH_MASK;
            self.phase = (self.phase + inc).rem_euclid(1.0);
        }
    }
}

struct AutoTuneProcessor {
    sr: f32,
    ring: [f32; YIN_RING],
    ring_idx: usize,
    hop_cnt: usize,
    cmndf: [f32; YIN_MAX_TAU],
    smooth_semi: f32,
    shifter: PitchEngine,
    formant_l: Biquad,
    formant_r: Biquad,
}

impl AutoTuneProcessor {
    fn new(sr: f32) -> Self {
        let mut formant_l = Biquad::bypass();
        let mut formant_r = Biquad::bypass();
        formant_l.configure(BiquadKind::Peaking, sr, 2400.0, 2.2, 4.5);
        formant_r.configure(BiquadKind::Peaking, sr, 2400.0, 2.2, 4.5);
        Self {
            sr: sr.max(8000.0),
            ring: [0.0; YIN_RING],
            ring_idx: 0,
            hop_cnt: 0,
            cmndf: [0.0; YIN_MAX_TAU],
            smooth_semi: 0.0,
            shifter: PitchEngine::new(),
            formant_l,
            formant_r,
        }
    }

    /// Estimate fundamental frequency (55..=900 Hz) via YIN CMNDF with parabolic interpolation.
    fn detect_f0(&mut self) -> Option<f32> {
        let tau_min = ((self.sr / 900.0) as usize).clamp(16, YIN_MAX_TAU - 2);
        let tau_max = ((self.sr / 55.0) as usize).min(YIN_MAX_TAU - 2).min(YIN_RING - YIN_WIN - 1);
        if tau_max <= tau_min + 2 {
            return None;
        }
        let mut energy = 0.0_f32;
        for i in 0..YIN_WIN {
            let s = self.ring[(self.ring_idx + YIN_RING - YIN_WIN + i) % YIN_RING];
            energy += s * s;
        }
        if energy / (YIN_WIN as f32) < 1e-5 {
            return None;
        }

        let mut running_sum = 0.0_f32;
        self.cmndf[0] = 1.0;
        let base = (self.ring_idx + YIN_RING - YIN_WIN - tau_max) % YIN_RING;
        let mut best_tau = 0usize;
        let mut best_val = f32::MAX;
        for tau in 1..=tau_max {
            let mut diff = 0.0_f32;
            let mut j = 0usize;
            while j < YIN_WIN {
                let a = self.ring[(base + j) % YIN_RING];
                let b = self.ring[(base + j + tau) % YIN_RING];
                let d = a - b;
                diff += d * d;
                j += 2;
            }
            running_sum += diff;
            let val = if running_sum > 1e-9 { diff * (tau as f32) / running_sum } else { 1.0 };
            self.cmndf[tau] = val;
            if tau >= tau_min {
                if val < 0.16 {
                    best_tau = tau;
                    break;
                }
                if val < best_val {
                    best_val = val;
                    best_tau = tau;
                }
            }
        }
        if best_tau < tau_min || (best_tau >= tau_max) || self.cmndf[best_tau] > 0.36 {
            return None;
        }
        let prev = self.cmndf[best_tau - 1];
        let curr = self.cmndf[best_tau];
        let next = self.cmndf[best_tau + 1];
        let denom = 2.0 * (2.0 * curr - next - prev);
        let shift = if denom.abs() > 1e-6 { ((next - prev) / denom).clamp(-0.5, 0.5) } else { 0.0 };
        let exact_tau = best_tau as f32 + shift;
        let hz = self.sr / exact_tau;
        (55.0..=900.0).contains(&hz).then_some(hz)
    }

    fn reset(&mut self) {
        self.ring.fill(0.0);
        self.ring_idx = 0;
        self.hop_cnt = 0;
        self.smooth_semi = 0.0;
        self.shifter.reset();
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, speed: f32, key: u8, scale: u8) {
        if !enabled {
            if self.smooth_semi != 0.0 || self.hop_cnt != 0 {
                self.reset();
            }
            return;
        }
        let len = left.len().min(right.len());
        let spd = speed.clamp(0.0, 1.0);
        for i in 0..len {
            self.ring[self.ring_idx] = 0.5 * (left[i] + right[i]);
            self.ring_idx = (self.ring_idx + 1) % YIN_RING;
            self.hop_cnt += 1;
        }
        if self.hop_cnt >= 128 {
            self.hop_cnt = 0;
            if let Some(f0) = self.detect_f0() {
                let midi = 69.0 + 12.0 * (f0 / 440.0).log2();
                let target = snap_midi_to_scale(midi, key, scale);
                let delta = (target - midi).clamp(-12.0, 12.0);
                // At 1.0 -> instant 0 ms hard-quantized T-Pain/hyperpop pitch lock (alpha = 1.0)!
                let alpha = (0.08 + spd * 0.92).clamp(0.08, 1.0);
                self.smooth_semi += alpha * (delta - self.smooth_semi);
            } else {
                self.smooth_semi *= if spd > 0.85 { 0.96 } else { 0.90 };
            }
        }
        // Bypass dual-tap shifter when nearly in tune to avoid phasey doubling on dry vocals.
        if self.smooth_semi.abs() >= 0.08 {
            self.shifter.process(left, right, self.smooth_semi, 1.0);
        }
        // Hyperpop crisp hard-formant edge when Autotune > 85%
        if spd > 0.85 {
            let edge = ((spd - 0.85) / 0.15).clamp(0.0, 1.0) * 0.55;
            for i in 0..len {
                let fl = (self.formant_l.process(left[i]) * 1.45).tanh();
                let fr = (self.formant_r.process(right[i]) * 1.45).tanh();
                left[i] = left[i] * (1.0 - edge) + fl * edge;
                right[i] = right[i] * (1.0 - edge) + fr * edge;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Independent Fun FX: Ear Destroyer, Robot, Megaphone, Schroeder Cave Reverb, Ping-Pong
// ---------------------------------------------------------------------------

const ROBOT_COMB_LEN: usize = 2048;
const PP_BUF_LEN: usize = 48_000;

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
        if self.idx >= self.buf.len() { self.idx = 0; }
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
        if self.idx >= self.buf.len() { self.idx = 0; }
        out
    }
}

struct EarDestroyer {
    bass_l: Biquad,
    bass_r: Biquad,
    mid_l: Biquad,
    mid_r: Biquad,
    hold_l: f32,
    hold_r: f32,
    hold_cnt: u32,
}

impl EarDestroyer {
    fn new(sr: f32) -> Self {
        let mut bass_l = Biquad::bypass();
        let mut bass_r = Biquad::bypass();
        let mut mid_l = Biquad::bypass();
        let mut mid_r = Biquad::bypass();
        // Apocalyptic pre-EQ: +20 dB sub/bass boom + +16 dB mid scream
        bass_l.configure(BiquadKind::LowShelf, sr, 140.0, 0.707, 20.0);
        bass_r.configure(BiquadKind::LowShelf, sr, 140.0, 0.707, 20.0);
        mid_l.configure(BiquadKind::Peaking, sr, 1100.0, 0.9, 16.0);
        mid_r.configure(BiquadKind::Peaking, sr, 1100.0, 0.9, 16.0);
        Self { bass_l, bass_r, mid_l, mid_r, hold_l: 0.0, hold_r: 0.0, hold_cnt: 0 }
    }

    #[inline]
    fn fold_distort(x: f32, drive: f32) -> f32 {
        let d = (x * drive).clamp(-80.0, 80.0);
        // Dual-stage asymmetric wavefold + hard clip scream
        let asym = if d >= 0.0 { d } else { d * 1.38 - 0.18 * d * d.abs().min(4.0) };
        let stage1 = (asym * 1.55).sin() * 0.45 + asym.tanh() * 0.85;
        let stage2 = (stage1 * 3.2).clamp(-1.0, 1.0);
        (stage1 * 0.45 + stage2 * 0.55).clamp(-0.99, 0.99)
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, amt: f32) {
        let a = amt.clamp(0.0, 1.0);
        if !enabled || a <= 0.01 {
            return;
        }
        // Up to ~116x (+41.3 dB) pre-drive at 100%!
        let drive = 6.0 + a * a * 110.0;
        let crush_step = 1 + (a * 6.0) as u32; // gritty decimation (1..=7x hold)
        let ceil = db_to_lin(-0.5);
        let len = left.len().min(right.len());
        for i in 0..len {
            let bl = self.mid_l.process(self.bass_l.process(left[i]));
            let br = self.mid_r.process(self.bass_r.process(right[i]));
            let dl = Self::fold_distort(bl, drive);
            let dr = Self::fold_distort(br, drive);
            self.hold_cnt += 1;
            if self.hold_cnt >= crush_step {
                self.hold_cnt = 0;
                self.hold_l = dl;
                self.hold_r = dr;
            }
            let out_l = (dl * 0.55 + self.hold_l * 0.45) * ceil;
            let out_r = (dr * 0.55 + self.hold_r * 0.45) * ceil;
            left[i] = if out_l.is_finite() { out_l.clamp(-ceil, ceil) } else { 0.0 };
            right[i] = if out_r.is_finite() { out_r.clamp(-ceil, ceil) } else { 0.0 };
        }
    }
}

// ---------------------------------------------------------------------------
// 5 New Exaggerated Independent Fun FX (all fixed/pre-allocated, zero allocs)
// ---------------------------------------------------------------------------

struct Bitcrusher {
    hold_l: f32,
    hold_r: f32,
    cnt: u32,
}

impl Bitcrusher {
    fn new() -> Self { Self { hold_l: 0.0, hold_r: 0.0, cnt: 0 } }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, amt: f32) {
        let a = amt.clamp(0.0, 1.0);
        if !enabled || a <= 0.01 { return; }
        // At 1.0: down to ~1.5-bit (3 levels) + 80x sample-and-hold (~600 Hz effective SR at 48 kHz)!
        let steps = (64.0 * (1.0 - a).powf(2.2)).max(2.0);
        let hold_n = 1 + (a * a * 79.0).round() as u32;
        let len = left.len().min(right.len());
        for i in 0..len {
            if self.cnt == 0 {
                self.hold_l = ((left[i] * steps).round() / steps).clamp(-1.2, 1.2);
                self.hold_r = ((right[i] * steps).round() / steps).clamp(-1.2, 1.2);
            }
            self.cnt += 1;
            if self.cnt >= hold_n { self.cnt = 0; }
            left[i] = self.hold_l;
            right[i] = self.hold_r;
        }
    }
}

struct Chopper {
    sr: f32,
    phase: f32,
}

impl Chopper {
    fn new(sr: f32) -> Self { Self { sr: sr.max(8000.0), phase: 0.0 } }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, rate_hz: f32, depth: f32) {
        let d = depth.clamp(0.0, 1.0);
        if !enabled || d <= 0.01 { return; }
        let rate = rate_hz.clamp(2.0, 32.0);
        let inc = rate / self.sr;
        // Morph from smooth tremolo sine -> razor-sharp square-wave helicopter/machine-gun stutter at d=1.0
        let sharp = 1.0 + d * d * 14.0;
        let len = left.len().min(right.len());
        for i in 0..len {
            let s = (TAU * self.phase).sin();
            self.phase = (self.phase + inc).fract();
            let shaped = 0.5 + 0.5 * (s * sharp).tanh();
            let gain = (1.0 - d) + d * shaped;
            left[i] *= gain;
            right[i] *= gain;
        }
    }
}

const CHORUS_LEN: usize = 4096;
const CHORUS_MASK: usize = CHORUS_LEN - 1;

struct DemonChoir {
    sr: f32,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    idx: usize,
    phase: f32,
}

impl DemonChoir {
    fn new(sr: f32) -> Self {
        Self { sr: sr.max(8000.0), buf_l: vec![0.0; CHORUS_LEN], buf_r: vec![0.0; CHORUS_LEN], idx: 0, phase: 0.0 }
    }

    #[inline]
    fn read_lin(buf: &[f32], pos: f32) -> f32 {
        let len = CHORUS_LEN as f32;
        let w = ((pos % len) + len) % len;
        let i0 = (w.floor() as usize) & CHORUS_MASK;
        let i1 = (i0 + 1) & CHORUS_MASK;
        let f = w - w.floor();
        buf[i0] + (buf[i1] - buf[i0]) * f
    }

    fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.idx = 0;
        self.phase = 0.0;
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, depth: f32, mix: f32) {
        let m = mix.clamp(0.0, 1.0);
        if !enabled || m <= 0.005 { return; }
        let d = depth.clamp(0.0, 1.0);
        let inc = (0.45 + d * 2.1) / self.sr;
        let base_ms = [12.0_f32, 23.0, 36.0];
        let swing_ms = 2.0 + d * 11.5; // massive eldritch pitch-detune chorus at 1.0
        let dry = 1.0 - m * 0.45;
        let len = left.len().min(right.len());
        for i in 0..len {
            let (xl, xr) = (left[i], right[i]);
            self.buf_l[self.idx] = xl;
            self.buf_r[self.idx] = xr;
            let wf = self.idx as f32;
            let mut wl = 0.0_f32;
            let mut wr = 0.0_f32;
            for (v, &bms) in base_ms.iter().enumerate() {
                let ph = TAU * (self.phase + v as f32 * 0.333);
                let dl = ((bms + ph.sin() * swing_ms) * 0.001 * self.sr).clamp(16.0, (CHORUS_LEN - 4) as f32);
                let dr = ((bms + ph.cos() * swing_ms) * 0.001 * self.sr).clamp(16.0, (CHORUS_LEN - 4) as f32);
                wl += Self::read_lin(&self.buf_l, wf - dl);
                wr += Self::read_lin(&self.buf_r, wf - dr);
            }
            self.idx = (self.idx + 1) & CHORUS_MASK;
            self.phase = (self.phase + inc).fract();
            left[i] = (xl * dry + wl * (m * 0.42)).clamp(-1.5, 1.5);
            right[i] = (xr * dry + wr * (m * 0.42)).clamp(-1.5, 1.5);
        }
    }
}

const FLANGER_LEN: usize = 1024;
const FLANGER_MASK: usize = FLANGER_LEN - 1;

struct JetFlanger {
    sr: f32,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    idx: usize,
    phase: f32,
}

impl JetFlanger {
    fn new(sr: f32) -> Self {
        Self { sr: sr.max(8000.0), buf_l: vec![0.0; FLANGER_LEN], buf_r: vec![0.0; FLANGER_LEN], idx: 0, phase: 0.0 }
    }

    fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.idx = 0;
        self.phase = 0.0;
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, rate_hz: f32, depth: f32) {
        let d = depth.clamp(0.0, 1.0);
        if !enabled || d <= 0.01 { return; }
        let inc = rate_hz.clamp(0.1, 8.0) / self.sr;
        let fb = 0.25 + d * 0.67; // screams up to ±0.92 jet-turbine feedback at 1.0!
        let min_s = 0.0003 * self.sr;
        let span_s = (0.0082 * self.sr) * (0.35 + d * 0.65);
        let len = left.len().min(right.len());
        for i in 0..len {
            let (xl, xr) = (left[i], right[i]);
            let lfo = 0.5 + 0.5 * (TAU * self.phase).sin();
            self.phase = (self.phase + inc).fract();
            let delay = (min_s + lfo * span_s).clamp(4.0, (FLANGER_LEN - 4) as f32);
            let wf = self.idx as f32;
            let read = |buf: &[f32]| -> f32 {
                let p = ((wf - delay) % FLANGER_LEN as f32 + FLANGER_LEN as f32) % FLANGER_LEN as f32;
                let i0 = (p.floor() as usize) & FLANGER_MASK;
                let i1 = (i0 + 1) & FLANGER_MASK;
                let f = p - p.floor();
                buf[i0] + (buf[i1] - buf[i0]) * f
            };
            let dl = read(&self.buf_l);
            let dr = read(&self.buf_r);
            self.buf_l[self.idx] = (xl + dl * fb).tanh();
            self.buf_r[self.idx] = (xr + dr * fb).tanh();
            self.idx = (self.idx + 1) & FLANGER_MASK;
            left[i] = (xl * 0.55 + dl * 0.65).clamp(-1.5, 1.5);
            right[i] = (xr * 0.55 + dr * 0.65).clamp(-1.5, 1.5);
        }
    }
}

struct AlienWah {
    sr: f32,
    phase: f32,
    low_l: f32,
    band_l: f32,
    low_r: f32,
    band_r: f32,
}

impl AlienWah {
    fn new(sr: f32) -> Self { Self { sr: sr.max(8000.0), phase: 0.0, low_l: 0.0, band_l: 0.0, low_r: 0.0, band_r: 0.0 } }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, rate_hz: f32, depth: f32) {
        let d = depth.clamp(0.0, 1.0);
        if !enabled || d <= 0.01 { return; }
        let inc = rate_hz.clamp(0.3, 12.0) / self.sr;
        let q = (1.5 + d * 8.5).clamp(1.5, 10.0); // soaring resonant alien sweep up to Q=10.0!
        let damp = 1.0 / q;
        let dry = 1.0 - d * 0.72;
        let wet = 0.55 + d * 0.85;
        let len = left.len().min(right.len());
        for i in 0..len {
            let (xl, xr) = (left[i], right[i]);
            let lfo = 0.5 + 0.5 * (TAU * self.phase).sin();
            // Subtle alien FM warble on top of exponential 180 Hz -> 4.5 kHz sweep
            let warble = 0.08 * d * (TAU * self.phase * 5.0).sin();
            self.phase = (self.phase + inc).fract();
            let norm = (lfo + warble).clamp(0.0, 1.0);
            let fc = (180.0 * (25.0_f32).powf(norm)).clamp(150.0, (self.sr * 0.35).min(6000.0));
            let f = (2.0 * (PI * fc / self.sr).sin()).clamp(0.01, 0.85);
            // Chamberlin State Variable Filter (bandpass)
            self.low_l += f * self.band_l;
            let high_l = xl - self.low_l - damp * self.band_l;
            self.band_l = (self.band_l + f * high_l).clamp(-2.5, 2.5);
            self.low_r += f * self.band_r;
            let high_r = xr - self.low_r - damp * self.band_r;
            self.band_r = (self.band_r + f * high_r).clamp(-2.5, 2.5);
            left[i] = (xl * dry + self.band_l * wet).clamp(-1.5, 1.5);
            right[i] = (xr * dry + self.band_r * wet).clamp(-1.5, 1.5);
        }
    }
}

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
        Self { sr: sr.max(8000.0), buf_l: vec![0.0; PP_BUF_LEN], buf_r: vec![0.0; PP_BUF_LEN], write_idx: 0, lp_l: 0.0, lp_r: 0.0 }
    }

    fn reset(&mut self) {
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.write_idx = 0;
        self.lp_l = 0.0;
        self.lp_r = 0.0;
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], enabled: bool, time_ms: f32, feedback: f32, mix: f32) {
        let m = mix.clamp(0.0, 1.0);
        if !enabled || m <= 0.005 {
            return;
        }
        let delay_samples = ((time_ms.clamp(60.0, 800.0) * 0.001) * self.sr)
            .round()
            .clamp(32.0, (PP_BUF_LEN - 4) as f32) as usize;
        let fb = feedback.clamp(0.0, 0.92);
        let len = left.len().min(right.len());
        for i in 0..len {
            let (xl, xr) = (left[i], right[i]);
            let mono_in = 0.5 * (xl + xr);
            let read_idx = (self.write_idx + PP_BUF_LEN - delay_samples) % PP_BUF_LEN;
            let dl = self.buf_l[read_idx];
            let dr = self.buf_r[read_idx];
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

struct FunFxRack {
    sr: f32,
    autotune: AutoTuneProcessor,
    pitch: PitchEngine,
    ear_destroyer: EarDestroyer,
    bitcrush: Bitcrusher,
    chopper: Chopper,
    chorus: DemonChoir,
    flanger: JetFlanger,
    alien_wah: AlienWah,
    // Walkie Radio 3-stage filter
    radio_hp_l: Biquad,
    radio_hp_r: Biquad,
    radio_lp_l: Biquad,
    radio_lp_r: Biquad,
    radio_mid_l: Biquad,
    radio_mid_r: Biquad,
    // Megaphone 450 Hz - 3.2 kHz bandpass + transistor overdrive
    mega_hp_l: Biquad,
    mega_hp_r: Biquad,
    mega_lp_l: Biquad,
    mega_lp_r: Biquad,
    mega_mid_l: Biquad,
    mega_mid_r: Biquad,
    // Robot ring-mod + metallic comb resonator
    robot_phase: f32,
    robot_comb_l: Vec<f32>,
    robot_comb_r: Vec<f32>,
    robot_idx: usize,
    // Schroeder Cave / Hall Reverb (4 combs + 2 allpasses per channel)
    combs_l: [DampedComb; 4],
    combs_r: [DampedComb; 4],
    ap_l: [Allpass; 2],
    ap_r: [Allpass; 2],
}

impl FunFxRack {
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
        mega_hp_l.configure(BiquadKind::HighPass, sr, 450.0, 0.707, 0.0);
        mega_hp_r.configure(BiquadKind::HighPass, sr, 450.0, 0.707, 0.0);
        mega_lp_l.configure(BiquadKind::LowPass, sr, 3200.0, 0.707, 0.0);
        mega_lp_r.configure(BiquadKind::LowPass, sr, 3200.0, 0.707, 0.0);
        mega_mid_l.configure(BiquadKind::Peaking, sr, 1250.0, 2.0, 14.0);
        mega_mid_r.configure(BiquadKind::Peaking, sr, 1250.0, 2.0, 14.0);

        let scale = sr / 48_000.0;
        let sz = |n: usize| ((n as f32 * scale) as usize).max(16);
        Self {
            sr,
            autotune: AutoTuneProcessor::new(sr),
            pitch: PitchEngine::new(),
            ear_destroyer: EarDestroyer::new(sr),
            bitcrush: Bitcrusher::new(),
            chopper: Chopper::new(sr),
            chorus: DemonChoir::new(sr),
            flanger: JetFlanger::new(sr),
            alien_wah: AlienWah::new(sr),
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
            combs_l: [DampedComb::new(sz(1217)), DampedComb::new(sz(1399)), DampedComb::new(sz(1553)), DampedComb::new(sz(1709))],
            combs_r: [DampedComb::new(sz(1243)), DampedComb::new(sz(1427)), DampedComb::new(sz(1579)), DampedComb::new(sz(1733))],
            ap_l: [Allpass::new(sz(241)), Allpass::new(sz(557))],
            ap_r: [Allpass::new(sz(263)), Allpass::new(sz(587))],
        }
    }

    fn reset_all(&mut self) {
        self.autotune.reset();
        self.pitch.reset();
        self.chorus.reset();
        self.flanger.reset();
        self.robot_comb_l.fill(0.0);
        self.robot_comb_r.fill(0.0);
        self.robot_idx = 0;
        for c in &mut self.combs_l { c.buf.fill(0.0); c.lp = 0.0; c.idx = 0; }
        for c in &mut self.combs_r { c.buf.fill(0.0); c.lp = 0.0; c.idx = 0; }
        for a in &mut self.ap_l { a.buf.fill(0.0); a.idx = 0; }
        for a in &mut self.ap_r { a.buf.fill(0.0); a.idx = 0; }
    }

    fn reset_disabled(&mut self, prev: &VoiceDspParams, next: &VoiceDspParams) {
        if prev.autotune && !next.autotune { self.autotune.reset(); }
        if prev.pitch_shift && !next.pitch_shift { self.pitch.reset(); }
        if prev.robot && !next.robot {
            self.robot_comb_l.fill(0.0);
            self.robot_comb_r.fill(0.0);
            self.robot_idx = 0;
        }
        if prev.chorus && !next.chorus { self.chorus.reset(); }
        if prev.flanger && !next.flanger { self.flanger.reset(); }
        if prev.reverb && !next.reverb {
            for c in &mut self.combs_l { c.buf.fill(0.0); c.lp = 0.0; c.idx = 0; }
            for c in &mut self.combs_r { c.buf.fill(0.0); c.lp = 0.0; c.idx = 0; }
            for a in &mut self.ap_l { a.buf.fill(0.0); a.idx = 0; }
            for a in &mut self.ap_r { a.buf.fill(0.0); a.idx = 0; }
        }
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32], p: &VoiceDspParams) {
        let len = left.len().min(right.len());

        // 1. Autotune (YIN pitch snap)
        self.autotune.process(left, right, p.autotune, p.autotune_speed, p.autotune_key, p.autotune_scale);

        // 2. Pitch Shift (independent toggle OR legacy Deep/Chipmunk FX mode)
        let fx_mix = p.fx_mix.clamp(0.0, 1.0);
        let legacy_pitch = match p.fx_mode {
            VoiceFxMode::Deep if fx_mix > 0.01 => -5.0,
            VoiceFxMode::Chipmunk if fx_mix > 0.01 => 6.5,
            _ => 0.0,
        };
        let user_pitch = if p.pitch_shift { p.pitch_semitones.clamp(-40.0, 40.0) } else { 0.0 };
        let total_pitch = (legacy_pitch + user_pitch).clamp(-40.0, 40.0);
        if total_pitch.abs() >= 0.05 {
            let pmix = if user_pitch.abs() >= 0.05 { 1.0 } else { fx_mix };
            self.pitch.process(left, right, total_pitch, pmix);
        }

        // 3. Robot (independent OR legacy VoiceFxMode::Robot) — cranked up to 0.90 comb feedback!
        let robot_on = p.robot || (p.fx_mode == VoiceFxMode::Robot && fx_mix > 0.01);
        if robot_on {
            let mix = if p.robot { p.robot_mix.clamp(0.0, 1.0) } else { fx_mix };
            let freq_hz = p.robot_freq.clamp(60.0, 400.0);
            let dry = 1.0 - mix;
            let phase_inc = freq_hz / self.sr;
            let comb_delay = ((self.sr / freq_hz).round() as usize).clamp(24, ROBOT_COMB_LEN - 2);
            let res = 0.65 + mix * 0.25;
            for i in 0..len {
                let (xl, xr) = (left[i], right[i]);
                let carrier = (TAU * self.robot_phase).sin();
                self.robot_phase = (self.robot_phase + phase_inc).fract();
                let ridx = (self.robot_idx + ROBOT_COMB_LEN - comb_delay) % ROBOT_COMB_LEN;
                let (dl, dr) = (self.robot_comb_l[ridx], self.robot_comb_r[ridx]);
                self.robot_comb_l[self.robot_idx] = (xl + dl * res).clamp(-2.0, 2.0);
                self.robot_comb_r[self.robot_idx] = (xr + dr * res).clamp(-2.0, 2.0);
                self.robot_idx = (self.robot_idx + 1) % ROBOT_COMB_LEN;
                let wl = (xl * carrier * 1.45 * (1.0 - res * 0.35) + dl * (res * 0.55)).clamp(-1.5, 1.5);
                let wr = (xr * carrier * 1.45 * (1.0 - res * 0.35) + dr * (res * 0.55)).clamp(-1.5, 1.5);
                left[i] = xl * dry + wl * mix;
                right[i] = xr * dry + wr * mix;
            }
        }

        // 4. Radio (legacy VoiceFxMode::Radio)
        if p.fx_mode == VoiceFxMode::Radio && fx_mix > 0.01 {
            let dry = 1.0 - fx_mix;
            let drive = 1.6 + fx_mix * 2.4;
            for i in 0..len {
                let fl = (self.radio_mid_l.process(self.radio_lp_l.process(self.radio_hp_l.process(left[i]))) * drive).tanh() * 1.05;
                let fr = (self.radio_mid_r.process(self.radio_lp_r.process(self.radio_hp_r.process(right[i]))) * drive).tanh() * 1.05;
                left[i] = left[i] * dry + fl * fx_mix;
                right[i] = right[i] * dry + fr * fx_mix;
            }
        }

        // 5. Megaphone (independent OR legacy VoiceFxMode::Megaphone) — screaming PA overdrive!
        let mega_on = p.megaphone || (p.fx_mode == VoiceFxMode::Megaphone && fx_mix > 0.01);
        if mega_on {
            let drv_amt = if p.megaphone { p.megaphone_drive.clamp(0.0, 1.0) } else { fx_mix };
            let mix = if p.megaphone { 0.96 } else { fx_mix };
            let dry = 1.0 - mix;
            let drive = 3.0 + drv_amt * 15.0;
            for i in 0..len {
                let fl = (self.mega_mid_l.process(self.mega_lp_l.process(self.mega_hp_l.process(left[i]))) * drive).tanh() * 1.15;
                let fr = (self.mega_mid_r.process(self.mega_lp_r.process(self.mega_hp_r.process(right[i]))) * drive).tanh() * 1.15;
                left[i] = left[i] * dry + fl * mix;
                right[i] = right[i] * dry + fr * mix;
            }
        }

        // 5b. Bitcrusher, Chopper, Demon Choir, Jet Flanger, Alien Wah
        self.bitcrush.process(left, right, p.bitcrush, p.bitcrush_amt);
        self.chopper.process(left, right, p.chopper, p.chopper_rate, p.chopper_depth);
        self.chorus.process(left, right, p.chorus, p.chorus_depth, p.chorus_mix);
        self.flanger.process(left, right, p.flanger, p.flanger_rate, p.flanger_depth);
        self.alien_wah.process(left, right, p.alien_wah, p.alien_rate, p.alien_depth);

        // 6. Ear Destroyer (apocalyptic bass-boosted distortion, safely brickwalled <= -0.5 dBFS!)
        self.ear_destroyer.process(left, right, p.ear_destroyer, p.ear_destroyer_amt);

        // 7. Cave / Hall Reverb (independent OR legacy VoiceFxMode::Cave) — infinite cathedral tail up to 0.965!
        let rev_on = p.reverb || (p.fx_mode == VoiceFxMode::Cave && fx_mix > 0.01);
        if rev_on {
            let mix = if p.reverb { p.reverb_mix.clamp(0.0, 1.0) } else { fx_mix };
            let size = if p.reverb { p.reverb_size.clamp(0.1, 1.0) } else { 0.85 };
            let feedback = 0.62 + size * 0.345;
            let damp = 0.42 - size * 0.24;
            let dry = 1.0 - mix * 0.35;
            for i in 0..len {
                let (xl, xr) = (left[i], right[i]);
                let mono_in = (xl + xr) * 0.16;
                let mut wl = 0.0_f32;
                let mut wr = 0.0_f32;
                for c in &mut self.combs_l { wl += c.process(mono_in, feedback, damp); }
                for c in &mut self.combs_r { wr += c.process(mono_in, feedback, damp); }
                for a in &mut self.ap_l { wl = a.process(wl); }
                for a in &mut self.ap_r { wr = a.process(wr); }
                left[i] = xl * dry + wl * mix;
                right[i] = xr * dry + wr * mix;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Complete Studio Voice DSP Strip Processor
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
    denoiser: StftSpectralDenoiser,
    gate: NoiseGate,
    deess_sc_l: Biquad,
    deess_sc_r: Biquad,
    deess_lp_l: f32,
    deess_lp_r: f32,
    deess_env: f32,
    tone_xy: ToneXyPad,
    voice_tone: VoiceTone,
    air_exciter: AirExciter,
    sub_bass: SubBassEnhancer,
    eq_l: [Biquad; 3],
    eq_r: [Biquad; 3],
    cur_eq: [f32; 3],
    comp_rms_sq: f32,
    comp_gr_db: f32,
    fun_fx: FunFxRack,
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
            denoiser: StftSpectralDenoiser::new(sr),
            gate: NoiseGate::new(sr),
            deess_sc_l: Biquad::bypass(),
            deess_sc_r: Biquad::bypass(),
            deess_lp_l: 0.0,
            deess_lp_r: 0.0,
            deess_env: 0.0,
            tone_xy: ToneXyPad::new(sr),
            voice_tone: VoiceTone::new(sr),
            air_exciter: AirExciter::new(sr),
            sub_bass: SubBassEnhancer::new(sr),
            eq_l: [Biquad::bypass(), Biquad::bypass(), Biquad::bypass()],
            eq_r: [Biquad::bypass(), Biquad::bypass(), Biquad::bypass()],
            cur_eq: [1.5, 1.0, 2.0],
            comp_rms_sq: 0.0,
            comp_gr_db: 0.0,
            fun_fx: FunFxRack::new(sr),
            ping_pong: PingPongDelay::new(sr),
            lim_gain: 1.0,
        };
        chain.recompute_filters();
        chain
    }

    pub fn set_params(&mut self, next: VoiceDspParams) {
        let prev = self.params;
        if (!prev.bypassed && next.bypassed) || (prev.bypassed && !next.bypassed) {
            self.denoiser.reset();
            self.fun_fx.reset_all();
            self.ping_pong.reset();
            self.comp_gr_db = 0.0;
        } else {
            if prev.denoise_enabled && !next.denoise_enabled {
                self.denoiser.reset();
            }
            if prev.ping_pong_enabled && !next.ping_pong_enabled {
                self.ping_pong.reset();
            }
            self.fun_fx.reset_disabled(&prev, &next);
        }
        let hp_dirty = (self.params.high_pass_hz - next.high_pass_hz).abs() > 0.5;
        let xy_dirty = (self.params.tone_x - next.tone_x).abs() > 0.005
            || (self.params.tone_y - next.tone_y).abs() > 0.005;
        let tone_dirty = (self.params.voice_tone_warmth - next.voice_tone_warmth).abs() > 0.01
            || (self.params.voice_tone_presence - next.voice_tone_presence).abs() > 0.01;
        let air_dirty = (self.params.air_exciter_range_khz - next.air_exciter_range_khz).abs() > 0.05;
        let sub_dirty = (self.params.sub_bass_freq_hz - next.sub_bass_freq_hz).abs() > 0.5;
        self.params = next;
        if hp_dirty {
            let hp = self.params.high_pass_hz.clamp(20.0, 260.0);
            self.hp_l.configure(BiquadKind::HighPass, self.sr, hp, 0.707, 0.0);
            self.hp_r.configure(BiquadKind::HighPass, self.sr, hp, 0.707, 0.0);
        }
        if xy_dirty {
            self.tone_xy.configure(self.params.tone_x, self.params.tone_y);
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

        self.cur_eq = [
            self.params.eq_low_db.clamp(-12.0, 12.0),
            self.params.eq_mid_db.clamp(-12.0, 12.0),
            self.params.eq_high_db.clamp(-12.0, 12.0),
        ];
        self.apply_eq_coeffs();
        self.tone_xy.configure(self.params.tone_x, self.params.tone_y);
        self.voice_tone.configure(self.params.voice_tone_warmth, self.params.voice_tone_presence);
        self.air_exciter.configure(self.params.air_exciter_range_khz);
        self.sub_bass.configure(self.params.sub_bass_freq_hz);
    }

    fn apply_eq_coeffs(&mut self) {
        self.eq_l[0].configure(BiquadKind::LowShelf, self.sr, 120.0, 0.707, self.cur_eq[0]);
        self.eq_r[0].configure(BiquadKind::LowShelf, self.sr, 120.0, 0.707, self.cur_eq[0]);
        self.eq_l[1].configure(BiquadKind::Peaking, self.sr, 1200.0, 1.0, self.cur_eq[1]);
        self.eq_r[1].configure(BiquadKind::Peaking, self.sr, 1200.0, 1.0, self.cur_eq[1]);
        self.eq_l[2].configure(BiquadKind::HighShelf, self.sr, 6000.0, 0.707, self.cur_eq[2]);
        self.eq_r[2].configure(BiquadKind::HighShelf, self.sr, 6000.0, 0.707, self.cur_eq[2]);
    }

    /// Process stereo planar buffers in-place (zero heap allocations) and return instant meters.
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

        // 1. High-pass filter (75 Hz rumble cut)
        if self.params.high_pass_hz >= 25.0 {
            for i in 0..len {
                left[i] = self.hp_l.process(left[i]);
                right[i] = self.hp_r.process(right[i]);
            }
        }

        // 2. Overlap-Add STFT Wiener + VAD Spectral Denoiser
        self.denoiser.process(left, right, self.params.denoise_enabled, self.params.denoise_strength);

        // 3. Broadcast Noise Gate (4 dB hysteresis + configurable hold/release)
        self.gate.process(
            left,
            right,
            self.params.gate_enabled,
            self.params.gate_threshold_db,
            self.params.gate_hold_ms,
            self.params.gate_release_ms,
        );

        // 4. Complementary De-Esser
        if self.params.deesser_enabled && self.params.deesser_amount > 0.01 {
            let amt = self.params.deesser_amount.clamp(0.0, 1.0);
            let atk = (-1.0 / (0.0015 * self.sr)).exp();
            let rel = (-1.0 / (0.045 * self.sr)).exp();
            let split = (1.0 - (-TAU * 3000.0 / self.sr).exp()).clamp(0.05, 0.85);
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

        // 5. Inverted-T (⊥) Tone / Color XY Pad + Voice Tone
        self.tone_xy.process(left, right, self.params.tone_x, self.params.tone_y);
        self.voice_tone.process(
            left,
            right,
            self.params.voice_tone_enabled,
            self.params.voice_tone_warmth,
            self.params.voice_tone_presence,
        );

        // 6. Air Exciter + Sub-Bass
        self.air_exciter.process(left, right, self.params.air_exciter_enabled, self.params.air_exciter_harmonics, self.params.air_exciter_mix);
        self.sub_bass.process(left, right, self.params.sub_bass_enabled, self.params.sub_bass_depth, self.params.sub_bass_mix);

        // 7. Smoothly zippered 3-Band EQ (120 Hz / 1.2 kHz / 6 kHz)
        if self.params.eq_enabled {
            let target = [
                self.params.eq_low_db.clamp(-12.0, 12.0),
                self.params.eq_mid_db.clamp(-12.0, 12.0),
                self.params.eq_high_db.clamp(-12.0, 12.0),
            ];
            let mut moved = false;
            for b in 0..3 {
                if (target[b] - self.cur_eq[b]).abs() > 0.02 {
                    self.cur_eq[b] += 0.25 * (target[b] - self.cur_eq[b]);
                    moved = true;
                }
            }
            if moved {
                self.apply_eq_coeffs();
            }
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

        // 8. Hybrid RMS+Peak Soft-Knee (8 dB) Program-Dependent Compressor + Calibrated Auto-Makeup
        if self.params.comp_enabled {
            let atk = (-1.0 / (0.004 * self.sr).max(1.0)).exp();
            let rel_fast = (-1.0 / (0.055 * self.sr).max(1.0)).exp();
            let rel_slow = (-1.0 / (0.130 * self.sr).max(1.0)).exp();
            let rms_a = 1.0 - (-1.0 / (0.012 * self.sr).max(1.0)).exp();
            let thresh = self.params.comp_threshold_db.clamp(-50.0, 0.0);
            let ratio = self.params.comp_ratio.clamp(1.0, 20.0);
            let slope = 1.0 - 1.0 / ratio;
            let knee = 8.0_f32;
            let auto_db = if self.params.comp_auto_makeup {
                ((-thresh - 10.0).max(0.0) * slope * 0.30).clamp(0.0, 9.0)
            } else {
                0.0
            };
            let makeup = db_to_lin((self.params.comp_makeup_db + auto_db).clamp(-12.0, 18.0));
            for i in 0..len {
                let pk = left[i].abs().max(right[i].abs());
                self.comp_rms_sq += rms_a * (pk * pk - self.comp_rms_sq);
                let rms = self.comp_rms_sq.max(0.0).sqrt();
                let det = 0.55 * pk + 0.45 * rms;
                let in_db = lin_to_db(det);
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
                // Program-dependent release: faster on sharp peaks, smooth on sustained vowels (zero pumping)
                let crest_t = if rms > 1e-4 { ((pk / rms - 1.5) / 3.0).clamp(0.0, 1.0) } else { 0.0 };
                let rel = rel_slow + crest_t * (rel_fast - rel_slow);
                let c = if target_gr < self.comp_gr_db { atk } else { rel };
                self.comp_gr_db = target_gr + c * (self.comp_gr_db - target_gr);
                let g = db_to_lin(self.comp_gr_db) * makeup;
                left[i] *= g;
                right[i] *= g;
            }
        } else {
            self.comp_gr_db = 0.0;
        }

        // 9. Independent Chainable Fun FX Rack
        let params_copy = self.params;
        self.fun_fx.process(left, right, &params_copy);

        // 10. Ping-Pong Stereo Delay
        self.ping_pong.process(
            left,
            right,
            self.params.ping_pong_enabled,
            self.params.ping_pong_time_ms,
            self.params.ping_pong_feedback,
            self.params.ping_pong_mix,
        );

        // 11. Transparent Brickwall Safety Limiter (-0.3 dBFS soft ceiling; -0.5 dBFS under Ear Destroyer)
        let eff_ceil_db = if self.params.ear_destroyer {
            self.params.limiter_ceiling_db.min(-0.5)
        } else {
            self.params.limiter_ceiling_db.clamp(-12.0, -0.3)
        };
        let ceil = db_to_lin(eff_ceil_db);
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
    fn dsp_gate_hysteresis_compressor_limiter_and_fx_process_cleanly() {
        let sr = 48_000.0;
        let mut chain = VoiceDspChain::new(sr);
        let mut p = VoiceDspParams::clean_studio();
        p.gate_threshold_db = -30.0;
        p.gate_hold_ms = 20.0;
        p.gate_release_ms = 60.0;
        p.denoise_enabled = false;
        chain.set_params(p);

        // Quiet signal below -30 dB gate stays closed
        let mut l = vec![0.0; 2048];
        let mut r = vec![0.0; 2048];
        let quiet = db_to_lin(-55.0);
        for i in 0..l.len() {
            let s = (TAU * 440.0 * i as f32 / sr).sin() * quiet;
            l[i] = s;
            r[i] = s;
        }
        assert!(!chain.process_block(&mut l, &mut r).gate_open);

        // Loud signal at -6 dB opens gate, triggers compression GR < 0, stays <= ceiling
        let loud = db_to_lin(-6.0);
        for i in 0..l.len() {
            let s = (TAU * 440.0 * i as f32 / sr).sin() * loud;
            l[i] = s;
            r[i] = s;
        }
        let m_loud = chain.process_block(&mut l, &mut r);
        assert!(m_loud.gate_open);
        assert!(m_loud.gr_db < -1.0, "expected compressor GR, got {}", m_loud.gr_db);
        let ceil = db_to_lin(p.limiter_ceiling_db) + 1e-4;
        assert!(l.iter().all(|s| s.is_finite() && s.abs() <= ceil));

        // Signal inside 4 dB hysteresis band (-32 dB: below open -30 dB, above close -34 dB) stays OPEN!
        let hyst = db_to_lin(-31.5);
        for i in 0..l.len() {
            let s = (TAU * 440.0 * i as f32 / sr).sin() * hyst;
            l[i] = s;
            r[i] = s;
        }
        assert!(chain.process_block(&mut l, &mut r).gate_open, "4 dB hysteresis should hold gate open");

        // Every legacy FX mode runs cleanly without NaN/Inf.
        for mode in VoiceFxMode::ALL {
            p.fx_mode = mode;
            p.fx_mix = 0.8;
            chain.set_params(p);
            for i in 0..l.len() {
                let s = (TAU * 320.0 * i as f32 / sr).sin() * 0.25;
                l[i] = s;
                r[i] = s;
            }
            let m = chain.process_block(&mut l, &mut r);
            assert!(m.out_db.is_finite());
            assert!(l.iter().all(|s| s.is_finite()) && r.iter().all(|s| s.is_finite()));
        }
    }

    #[test]
    fn stft_denoiser_attenuates_stationary_noise_over_12db_and_preserves_voice() {
        let sr = 48_000.0;
        let mut den = StftSpectralDenoiser::new(sr);
        let mut l = vec![0.0; 12_288];
        let mut r = vec![0.0; 12_288];
        let mut seed = 42_1337u32;
        for i in 0..l.len() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = ((seed >> 16) as f32 / 32768.0 - 1.0) * 0.012;
            l[i] = n;
            r[i] = n;
        }
        let in_rms = (l[4096..].iter().map(|x| x * x).sum::<f32>() / (l.len() - 4096) as f32).sqrt();
        den.process(&mut l, &mut r, true, 0.92);
        let out_rms = (l[4096..].iter().map(|x| x * x).sum::<f32>() / (l.len() - 4096) as f32).sqrt();
        let atten_db = lin_to_db(in_rms) - lin_to_db(out_rms);
        assert!(atten_db > 12.0, "expected >12 dB stationary noise suppression, got {atten_db:.1} dB");

        // Now feed a clear 440 Hz vocal tone + crisp 6 kHz consonant over the same noise floor -> BOTH stay crystal clear!
        for i in 0..4096 {
            let tone = (TAU * 440.0 * i as f32 / sr).sin() * 0.25 + (TAU * 6000.0 * i as f32 / sr).sin() * 0.12;
            l[i] = tone;
            r[i] = tone;
        }
        den.process(&mut l[..4096], &mut r[..4096], true, 0.92);
        let tone_rms = (l[1024..4096].iter().map(|x| x * x).sum::<f32>() / 3072.0).sqrt();
        assert!(tone_rms > 0.16, "speech + 6kHz consonant must be preserved crystal clear, got rms={tone_rms:.4}");
    }

    #[test]
    fn exaggerated_pitch_40st_autotune_and_5_new_fx_are_finite_and_audible() {
        let sr = 48_000.0;
        let make_wave = |n: usize| -> (Vec<f32>, Vec<f32>) {
            let mut l = vec![0.0; n];
            let mut r = vec![0.0; n];
            for i in 0..n {
                let s = (TAU * 235.0 * i as f32 / sr).sin() * 0.4;
                l[i] = s;
                r[i] = s;
            }
            (l, r)
        };

        // ±40 semitone pitch shift runs cleanly with zero NaN/Inf
        for semi in [-40.0_f32, 40.0_f32] {
            let mut pe = PitchEngine::new();
            let (mut l, mut r) = make_wave(4096);
            pe.process(&mut l, &mut r, semi, 1.0);
            assert!(l.iter().all(|s| s.is_finite()) && r.iter().all(|s| s.is_finite()));
            let energy: f32 = l[1024..].iter().map(|x| x * x).sum();
            assert!(energy > 1.0, "pitch {semi} st must produce strong finite output");
        }

        // Max 1.0 Autotune snaps cleanly with zero NaN/Inf
        let mut at = AutoTuneProcessor::new(sr);
        let (mut l, mut r) = make_wave(4096);
        at.process(&mut l, &mut r, true, 1.0, 0, 1);
        assert!(l.iter().all(|s| s.is_finite()) && r.iter().all(|s| s.is_finite()));

        // All 5 new Fun FX at 100% max produce audible delta & strictly finite output
        let (dry_l, _) = make_wave(4096);
        let check_delta = |name: &str, out: &[f32]| {
            assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 2.5), "{name} produced non-finite/huge sample");
            let diff: f32 = out[512..].iter().zip(&dry_l[512..]).map(|(a, b)| (a - b).abs()).sum::<f32>() / (out.len() - 512) as f32;
            assert!(diff > 0.01, "{name} at 100% max had negligible delta ({diff:.5})");
        };

        let mut bc = Bitcrusher::new();
        let (mut l, mut r) = make_wave(4096);
        bc.process(&mut l, &mut r, true, 1.0);
        check_delta("Bitcrusher", &l);

        let mut ch = Chopper::new(sr);
        let (mut l, mut r) = make_wave(4096);
        ch.process(&mut l, &mut r, true, 16.0, 1.0);
        check_delta("Chopper", &l);

        let mut dc = DemonChoir::new(sr);
        let (mut l, mut r) = make_wave(4096);
        dc.process(&mut l, &mut r, true, 1.0, 1.0);
        check_delta("DemonChoir", &l);

        let mut jf = JetFlanger::new(sr);
        let (mut l, mut r) = make_wave(4096);
        jf.process(&mut l, &mut r, true, 2.0, 1.0);
        check_delta("JetFlanger", &l);

        let mut aw = AlienWah::new(sr);
        let (mut l, mut r) = make_wave(4096);
        aw.process(&mut l, &mut r, true, 4.0, 1.0);
        check_delta("AlienWah", &l);
    }

    #[test]
    fn autotune_quantization_ear_destroyer_and_independent_fx_are_safe() {
        // C Major scale: C#(61) snaps to C(60) or D(62); F#(66) snaps to F(65) or G(67); A(69) stays 69.
        assert_eq!(snap_midi_to_scale(69.0, 0, 1), 69.0);
        assert_eq!(snap_midi_to_scale(60.3, 0, 1), 60.0);
        assert_eq!(snap_midi_to_scale(63.2, 0, 2), 63.0); // Eb is in C Minor!

        let sr = 48_000.0;
        let mut chain = VoiceDspChain::new(sr);
        let mut p = VoiceDspParams::clean_studio();
        p.gate_enabled = false;
        p.denoise_enabled = false;
        p.tone_x = -0.6;
        p.tone_y = 0.75;
        p.autotune = true;
        p.autotune_speed = 1.0;
        p.pitch_shift = true;
        p.pitch_semitones = 40.0;
        p.robot = true;
        p.megaphone = true;
        p.reverb = true;
        p.bitcrush = true;
        p.chopper = true;
        p.chorus = true;
        p.flanger = true;
        p.alien_wah = true;
        p.ear_destroyer = true;
        p.ear_destroyer_amt = 1.0;
        chain.set_params(p);

        let mut l = vec![0.0; 4096];
        let mut r = vec![0.0; 4096];
        for i in 0..l.len() {
            let s = (TAU * 235.0 * i as f32 / sr).sin() * 0.45;
            l[i] = s;
            r[i] = s;
        }
        let m = chain.process_block(&mut l, &mut r);
        assert!(m.out_db.is_finite());
        let ceil = db_to_lin(-0.5) + 1e-3;
        assert!(l.iter().all(|s| s.is_finite() && s.abs() <= ceil), "Ear Destroyer must be strictly brickwalled <= -0.5 dBFS");
        assert!(r.iter().all(|s| s.is_finite() && s.abs() <= ceil));
    }

    #[test]
    fn coda_voice_tone_air_exciter_sub_bass_and_ping_pong_work_cleanly() {
        let sr = 48_000.0;
        let mut chain = VoiceDspChain::new(sr);
        let mut p = VoiceDspParams::from_core(&lumo_core::config::VoiceDspSettings::broadcast_warm(), 0.0);
        p.gate_enabled = false;
        p.denoise_enabled = false;
        p.ping_pong_enabled = true;
        p.ping_pong_time_ms = 120.0;
        p.ping_pong_feedback = 0.55;
        p.ping_pong_mix = 0.6;
        chain.set_params(p);

        let mut l = vec![0.0; 12_000];
        let mut r = vec![0.0; 12_000];
        for i in 0..1024 {
            let s = (TAU * 220.0 * i as f32 / sr).sin() * 0.35;
            l[i] = s;
            r[i] = s;
        }
        let m = chain.process_block(&mut l, &mut r);
        assert!(m.out_db > -30.0);
        assert!(l.iter().all(|x| x.is_finite()) && r.iter().all(|x| x.is_finite()));
        let bounce_energy: f32 = l[5700..6600].iter().map(|x| x * x).sum();
        assert!(bounce_energy > 0.01, "expected ping-pong echo bounce, got energy={bounce_energy}");
    }

    #[test]
    fn disabled_pitch_legacy_radio_and_master_bypass_are_strictly_dry() {
        // 1. pitch_shift=false with stale pitch_semitones=24.0 must NEVER run PitchEngine!
        let mut s = lumo_core::config::VoiceDspSettings::clean_studio();
        s.high_pass = false;
        s.gate_on = false;
        s.denoise_on = false;
        s.deesser_on = false;
        s.compressor_on = false;
        s.eq_on = false;
        s.fun_fx.pitch_shift = false;
        s.pitch_semitones = 24.0;
        // 2. Hidden legacy VoiceFx::Radio must NEVER bleed when all Fun FX toggles are OFF!
        s.fx = lumo_core::config::VoiceFx::Radio;
        s.fx_mix = 1.0;

        let p = VoiceDspParams::from_core(&s, 0.0);
        assert!(!p.pitch_shift, "stale pitch_semitones must never enable PitchShift");
        assert_eq!(p.fx_mode, VoiceFxMode::Studio, "legacy fx must stay Studio");
        assert_eq!(p.fx_mix, 0.0, "legacy fx_mix must stay 0.0");

        let sr = 48_000.0;
        let mut chain = VoiceDspChain::new(sr);
        chain.set_params(p);
        let dry: Vec<f32> = (0..1024).map(|i| (TAU * 330.0 * i as f32 / sr).sin() * 0.25).collect();
        let (mut l, mut r) = (dry.clone(), dry.clone());
        chain.process_block(&mut l, &mut r);
        let max_err = l.iter().zip(&dry).map(|(a, b)| (a - b).abs()).fold(0.0_f32, f32::max);
        assert!(max_err < 1e-5, "disabled FX must pass signal dry, max_err={max_err}");

        // 3. Master bypass (fx_enabled = false) passes signal through bit-identically!
        let mut bp = VoiceDspParams::clean_studio();
        bp.bypassed = true;
        bp.ear_destroyer = true;
        bp.reverb = true;
        bp.chorus = true;
        chain.set_params(bp);
        let (mut l2, mut r2) = (dry.clone(), dry.clone());
        chain.process_block(&mut l2, &mut r2);
        assert_eq!(l2, dry);
        assert_eq!(r2, dry);

        // 4. Toggling Reverb/Chorus/Ping-Pong/Pitch OFF flushes delay buffers (zero bleed into silence)!
        let mut wet = VoiceDspParams::from_core(&s, 0.0);
        wet.reverb = true;
        wet.reverb_mix = 0.9;
        wet.chorus = true;
        wet.chorus_mix = 0.9;
        wet.ping_pong_enabled = true;
        wet.ping_pong_mix = 0.9;
        wet.pitch_shift = true;
        wet.pitch_semitones = 7.0;
        chain.set_params(wet);
        let (mut wl, mut wr) = (dry.clone(), dry.clone());
        chain.process_block(&mut wl, &mut wr);

        wet.reverb = false;
        wet.chorus = false;
        wet.ping_pong_enabled = false;
        wet.pitch_shift = false;
        chain.set_params(wet);
        let mut sil_l = vec![0.0; 1024];
        let mut sil_r = vec![0.0; 1024];
        chain.process_block(&mut sil_l, &mut sil_r);
        let bleed = sil_l.iter().chain(&sil_r).map(|x| x.abs()).fold(0.0_f32, f32::max);
        assert!(bleed < 1e-6, "turning FX OFF must flush delay buffers with zero bleed, got {bleed}");
    }
}
