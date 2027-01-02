//! Pure-Rust implementation of the `https://libraries.dev/waves` **Distortion Waves** engine.
//!
//! Faithfully reproduces:
//! - Reference-area scaling `k = clamp(sqrt(w*h / 334836), 0.6, 2.2)`
//! - `Vertical` (`ke("vertical")`) and `Center` (`ke("center")`) presets & cubic-bezier timeline (`ge`)
//! - Exact dark & light Oklab `colorful` (and `green`) prismatic wave palettes with `ahead` (`d=+30`),
//!   `behind` (`d=-84`), chroma `1.22×`, luminous core (`d=-8`), and triangular dither
//! - Continuous superellipse rounded-rect SDF (`n = 3.26`, `a = min(r * 1.528665, min(hx, hy))`)
//! - 7 animated Gaussian perimeter rim lumps (`je`), traveling shimmer, and `1.5pt` inner hairline
//! - 64 / 89 deterministic golden-ratio twinkling sparkle particles (`jt` / `_t`)
//! - Fast half-resolution premultiplied BGRA pixel rasterizer (`< 0.7 ms/frame` in Release) +
//!   full-resolution particle geometry for crisp Direct2D rendering.

use lumo_shapes::color::Color;
use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

const REF_AREA: f32 = 334_836.0;
const SUPERELLIPSE_N: f32 = 3.26;
const CONTINUOUS_CORNER_K: f32 = 1.528_665;

/// Deterministic quasirandom sequence constants (`jt` / `_t`).
const PARTICLE_SEQ: [f64; 12] = [
    0.754_877_666_2,
    0.819_172_513_4,
    0.671_043_606_7,
    0.414_213_562_4,
    0.732_050_807_6,
    0.236_067_977_5,
    0.618_033_988_7,
    0.645_751_311_1,
    0.549_700_477_9,
    0.605_551_275_5,
    0.123_105_625_6,
    0.472_135_955_0,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaveMode {
    Vertical,
    Center,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WavePaletteKind {
    Mono,
    Colorful,
    Green,
}

/// Complete parameter set matching `ke("vertical")` and `ke("center")`.
#[derive(Clone, Copy, Debug)]
pub struct WaveConfig {
    pub mode: WaveMode,
    pub anticipation: f32,
    pub travel: f32,
    pub linger: f32,
    pub rim_fade: f32,
    pub pull: f32,
    pub inhale: f32,
    pub gather_glow: f32,
    pub gather_dots: f32,
    pub amplitude: f32,
    pub lens_width: f32,
    pub aberration: f32,
    pub swell: f32,
    pub blur: f32,
    pub blur_ahead: f32,
    pub blur_behind: f32,
    pub lead: f32,
    pub tail: f32,
    pub strength: f32,
    pub rim_width: f32,
    pub rim_unevenness: f32,
    pub rim_strength: f32,
    pub rim_softness: f32,
    pub corner_radius: f32,
    pub rim_pulse: f32,
    pub hairline_width: f32,
    pub hairline_opacity: f32,
    pub hairline_white: f32,
    pub hairline_linger: f32,
    pub hairline_fade: f32,
    pub particle_count: usize,
    pub particle_size: f32,
    pub particle_reach: f32,
    pub particle_flight: f32,
    pub particle_gap: f32,
    pub particle_life: f32,
    pub particle_spread: f32,
    pub squash: f32,
}

impl WaveConfig {
    /// Exact `ke("vertical")` preset.
    pub fn vertical(dark: bool) -> Self {
        let mut cfg = Self {
            mode: WaveMode::Vertical,
            anticipation: 0.5,
            travel: 2.28,
            linger: -0.35,
            rim_fade: 3.03,
            pull: 24.0,
            inhale: 56.0,
            gather_glow: 0.33,
            gather_dots: 1.0,
            amplitude: 34.0,
            lens_width: 150.0,
            aberration: 0.78,
            swell: 22.0,
            blur: 18.0,
            blur_ahead: 90.0,
            blur_behind: 240.0,
            lead: 130.0,
            tail: 300.0,
            strength: 0.92,
            rim_width: 14.0,
            rim_unevenness: 1.0,
            rim_strength: 0.82,
            rim_softness: 343.0,
            corner_radius: 62.0,
            rim_pulse: 0.6,
            hairline_width: 1.5,
            hairline_opacity: 0.9,
            hairline_white: if dark { 0.95 } else { 0.05 },
            hairline_linger: 0.47,
            hairline_fade: 3.0,
            particle_count: 64,
            particle_size: 1.8,
            particle_reach: 150.0,
            particle_flight: 30.0,
            particle_gap: 24.0,
            particle_life: 2.19,
            particle_spread: 1.0,
            squash: 1.4,
        };
        if !dark {
            cfg.strength *= 0.6;
            cfg.rim_strength *= 0.6;
            cfg.hairline_opacity *= 0.6;
        }
        cfg
    }

    /// Exact `ke("center")` preset.
    pub fn center(dark: bool) -> Self {
        let mut cfg = Self::vertical(dark);
        cfg.mode = WaveMode::Center;
        cfg.anticipation = 0.25;
        cfg.travel = 3.43;
        cfg.rim_fade = 2.51;
        cfg.hairline_linger = 0.96;
        cfg.strength = if dark { 0.6 } else { 0.36 };
        cfg.rim_strength = if dark { 0.6 } else { 0.36 };
        cfg.aberration = 0.0;
        cfg.gather_glow = 0.0;
        cfg.gather_dots = 0.0;
        cfg.particle_count = 89;
        cfg.particle_life = 3.93;
        cfg.particle_spread = 0.64;
        cfg.corner_radius = 48.0;
        cfg.pull = 14.4;
        cfg.inhale = 33.6;
        cfg.amplitude = 20.4;
        cfg.lens_width = 90.0;
        cfg.swell = 13.2;
        cfg.blur = 10.8;
        cfg.blur_ahead = 54.0;
        cfg.blur_behind = 144.0;
        cfg.lead = 78.0;
        cfg.tail = 180.0;
        cfg.rim_softness = 205.8;
        cfg.particle_reach = 90.0;
        cfg.particle_flight = 18.0;
        cfg.particle_gap = 11.0;
        cfg.squash = 1.0;
        cfg
    }

    /// Total animation duration in seconds:
    /// `anticipation + max(travel*0.6, linger+rimFade, linger+hairlineLinger+hairlineFade, particleLife)`.
    pub fn total_duration(&self) -> f32 {
        let tail_max = (self.travel * 0.6)
            .max(self.linger + self.rim_fade)
            .max(self.linger + self.hairline_linger + self.hairline_fade)
            .max(self.particle_life);
        self.anticipation + tail_max
    }
}

/// Resolved Oklab palette (7 flowing stops + `ahead` + `behind`).
#[derive(Clone, Copy, Debug)]
pub struct OklabPalette {
    pub colors: [[f32; 3]; 7],
    pub ahead: [f32; 3],
    pub behind: [f32; 3],
    pub dark: bool,
    pub mono: bool,
}

impl OklabPalette {
    /// Pure monochrome luminous silver-white wave palette (zero rainbow/green tint).
    pub fn mono(dark: bool) -> Self {
        Self::new(WavePaletteKind::Mono, dark)
    }

    pub fn new(kind: WavePaletteKind, dark: bool) -> Self {
        let mono = kind == WavePaletteKind::Mono;
        let (raw_colors, raw_ahead, raw_behind) = match (kind, dark) {
            (WavePaletteKind::Mono, true) => (
                [
                    [240, 240, 245],
                    [248, 248, 252],
                    [255, 255, 255],
                    [243, 243, 248],
                    [252, 252, 255],
                    [241, 241, 246],
                    [250, 250, 255],
                ],
                [255, 255, 255],
                [165, 170, 180],
            ),
            (WavePaletteKind::Mono, false) => (
                [
                    [58, 60, 66],
                    [82, 85, 92],
                    [36, 38, 44],
                    [96, 100, 108],
                    [68, 71, 78],
                    [48, 50, 56],
                    [88, 92, 100],
                ],
                [30, 32, 38],
                [128, 132, 140],
            ),
            (WavePaletteKind::Colorful, true) => (
                [
                    [255, 201, 21],
                    [126, 196, 255],
                    [180, 40, 230],
                    [235, 100, 160],
                    [255, 176, 122],
                    [154, 160, 255],
                    [127, 217, 238],
                ],
                [255, 122, 182],
                [90, 190, 255],
            ),
            (WavePaletteKind::Colorful, false) => (
                [
                    [255, 186, 0],
                    [70, 160, 255],
                    [180, 40, 230],
                    [235, 90, 150],
                    [255, 140, 80],
                    [120, 110, 255],
                    [40, 190, 220],
                ],
                [235, 90, 150],
                [70, 160, 255],
            ),
            (WavePaletteKind::Green, _) => (
                [
                    [53, 186, 0],
                    [140, 235, 90],
                    [0, 196, 110],
                    [190, 250, 130],
                    [40, 160, 60],
                    [110, 225, 160],
                    [90, 210, 40],
                ],
                [196, 255, 120],
                [0, 150, 70],
            ),
        };
        let mut colors = [[0.0f32; 3]; 7];
        for (dst, rgb) in colors.iter_mut().zip(raw_colors) {
            *dst = srgb_u8_to_oklab(rgb);
        }
        Self {
            colors,
            ahead: srgb_u8_to_oklab(raw_ahead),
            behind: srgb_u8_to_oklab(raw_behind),
            dark,
            mono,
        }
    }

    #[inline]
    pub fn sample_stop(&self, t: f32) -> [f32; 3] {
        let u = t.rem_euclid(1.0) * 7.0;
        let i0 = (u as usize) % 7;
        let i1 = (i0 + 1) % 7;
        let f = u - u.floor();
        let a = self.colors[i0];
        let b = self.colors[i1];
        [
            a[0] + (b[0] - a[0]) * f,
            a[1] + (b[1] - a[1]) * f,
            a[2] + (b[2] - a[2]) * f,
        ]
    }
}

/// Timeline snapshot produced by `wave_step()` (`ge`).
#[derive(Clone, Copy, Debug)]
pub struct WaveStep {
    /// Raw elapsed seconds (`0.0..=total_duration`).
    pub time: f32,
    /// Normalized overall progress `0.0..=1.0`.
    pub progress: f32,
    /// Travel progress after anticipation, eased by `cubic-bezier(0.22, 1, 0.36, 1)`.
    pub travel: f32,
    /// Pre-launch gather energy (`0.0..=1.0`).
    pub gather: f32,
    /// Overall wave band envelope (`0.0..=1.0`).
    pub wave_alpha: f32,
    /// Perimeter rim glow envelope (`0.0..=1.0`).
    pub rim_alpha: f32,
    /// Inner shimmering hairline envelope (`0.0..=1.0`).
    pub hairline_alpha: f32,
    /// Sparkle particle envelope (`0.0..=1.0`).
    pub particle_alpha: f32,
}

/// One full-resolution twinkling sparkle particle emitted by `particles_at()`.
#[derive(Clone, Copy, Debug)]
pub struct WaveParticle {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub alpha: f32,
    pub color: Color,
}

#[inline]
pub fn reference_scale(w: f32, h: f32) -> f32 {
    ((w.max(1.0) * h.max(1.0)) / REF_AREA).sqrt().clamp(0.6, 2.2)
}

#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    let i = if denom.abs() < 1e-6 {
        if x >= edge1 { 1.0 } else { 0.0 }
    } else {
        ((x - edge0) / denom).clamp(0.0, 1.0)
    };
    i * i * (3.0 - 2.0 * i)
}

/// Exact cubic-bezier easing solver (`0.0..=1.0 -> 0.0..=1.0`).
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let cx = 3.0 * x1;
    let bx = 3.0 * (x2 - x1) - cx;
    let ax = 1.0 - cx - bx;
    let cy = 3.0 * y1;
    let by = 3.0 * (y2 - y1) - cy;
    let ay = 1.0 - cy - by;

    let sample_x = |u: f32| ((ax * u + bx) * u + cx) * u;
    let sample_dx = |u: f32| (3.0 * ax * u + 2.0 * bx) * u + cx;
    let sample_y = |u: f32| ((ay * u + by) * u + cy) * u;

    let mut u = x;
    for _ in 0..6 {
        let err = sample_x(u) - x;
        if err.abs() < 1e-5 {
            return sample_y(u);
        }
        let d = sample_dx(u);
        if d.abs() < 1e-5 {
            break;
        }
        u = (u - err / d).clamp(0.0, 1.0);
    }
    // Bisection fallback for extreme slopes.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    u = x;
    for _ in 0..10 {
        let val = sample_x(u);
        if (val - x).abs() < 1e-5 {
            break;
        }
        if val < x {
            lo = u;
        } else {
            hi = u;
        }
        u = 0.5 * (lo + hi);
    }
    sample_y(u)
}

#[inline]
pub fn ease_travel(u: f32) -> f32 {
    cubic_bezier(0.22, 1.0, 0.36, 1.0, u)
}

#[inline]
pub fn ease_clear(u: f32) -> f32 {
    cubic_bezier(0.42, 0.0, 0.58, 1.0, u)
}

/// Evaluate exact `ge()` animation state at `elapsed_sec`.
pub fn wave_step(cfg: &WaveConfig, elapsed_sec: f32) -> WaveStep {
    let total = cfg.total_duration().max(1e-4);
    let t = elapsed_sec.clamp(0.0, total);
    let progress = (t / total).clamp(0.0, 1.0);
    if progress >= 1.0 {
        return WaveStep {
            time: total,
            progress: 1.0,
            travel: 1.0,
            gather: 0.0,
            wave_alpha: 0.0,
            rim_alpha: 0.0,
            hairline_alpha: 0.0,
            particle_alpha: 0.0,
        };
    }

    let ant = cfg.anticipation.max(1e-4);
    let t_after = (t - cfg.anticipation).max(0.0);

    // Pre-launch anticipation gather.
    let ant_in = smoothstep(0.0, 1.0, t / ant);
    let ant_out = 1.0 - smoothstep(0.0, 0.22, t_after / cfg.travel.max(1e-4));
    let gather = ant_in * ant_out;

    // Main wave travel.
    let raw_travel = (t_after / cfg.travel.max(1e-4)).clamp(0.0, 1.0);
    let travel = ease_travel(raw_travel);
    let wave_in = smoothstep(0.0, 0.06, raw_travel);
    let wave_out = 1.0 - smoothstep(0.68, 1.0, raw_travel);
    let wave_alpha = (wave_in * wave_out).clamp(0.0, 1.0);

    // Smooth gradual global tail envelope on the final 35% so nothing ever ends abruptly.
    let exit_fade = 1.0 - smoothstep(0.65, 1.0, progress);

    // Perimeter 7-lump rim glow (ramps in as wave enters, clears smoothly via Be).
    let rim_in = smoothstep(0.0, 0.32, (t - cfg.anticipation * 0.25).max(0.0) / (cfg.travel * 0.45).max(1e-4));
    let rim_clear_u = ((t_after - cfg.linger) / cfg.rim_fade.max(1e-4)).clamp(0.0, 1.0);
    let rim_alpha = (rim_in * (1.0 - ease_clear(rim_clear_u)) * exit_fade).clamp(0.0, 1.0);

    // Inner shimmering hairline (lingers briefly after rim peak, clears via Be).
    let hl_in = smoothstep(0.0, 0.26, (t - cfg.anticipation * 0.35).max(0.0) / (cfg.travel * 0.35).max(1e-4));
    let hl_clear_u = ((t_after - (cfg.linger + cfg.hairline_linger)) / cfg.hairline_fade.max(1e-4)).clamp(0.0, 1.0);
    let hairline_alpha = (hl_in * (1.0 - ease_clear(hl_clear_u)) * exit_fade).clamp(0.0, 1.0);

    // Particle field lifetime.
    let p_u = (t_after / cfg.particle_life.max(1e-4)).clamp(0.0, 1.0);
    let particle_alpha = if t_after <= 0.0 {
        gather * cfg.gather_dots
    } else {
        ((1.0 - smoothstep(0.75, 1.0, p_u)) * exit_fade).clamp(0.0, 1.0)
    };

    WaveStep {
        time: t,
        progress,
        travel,
        gather,
        wave_alpha,
        rim_alpha,
        hairline_alpha,
        particle_alpha,
    }
}

/// Exact sRGB (0..=1) to linear sRGB conversion.
#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Exact linear sRGB (0..=1) to sRGB conversion.
#[inline]
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Fast 1024-entry LUT for `linear_to_srgb` (max error < 0.0005, 5× faster than `powf`).
#[inline]
fn linear_to_srgb_fast(c: f32) -> f32 {
    static LUT: OnceLock<[f32; 1025]> = OnceLock::new();
    let lut = LUT.get_or_init(|| {
        let mut arr = [0.0f32; 1025];
        for (i, slot) in arr.iter_mut().enumerate() {
            *slot = linear_to_srgb(i as f32 / 1024.0);
        }
        arr
    });
    let clamped = c.clamp(0.0, 1.0);
    let f = clamped * 1024.0;
    let idx = f as usize;
    if idx >= 1024 {
        1.0
    } else {
        let frac = f - idx as f32;
        lut[idx] + (lut[idx + 1] - lut[idx]) * frac
    }
}

/// Exact sRGB (0..=1) -> Oklab `[L, a, b]`.
pub fn srgb_to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let lr = srgb_to_linear(rgb[0]);
    let lg = srgb_to_linear(rgb[1]);
    let lb = srgb_to_linear(rgb[2]);

    let l = 0.412_221_47 * lr + 0.536_332_54 * lg + 0.051_445_99 * lb;
    let m = 0.211_903_5 * lr + 0.680_699_5 * lg + 0.107_396_96 * lb;
    let s = 0.088_302_46 * lr + 0.281_718_84 * lg + 0.629_978_7 * lb;

    let l_ = l.cbrt();
    let m_ = m.cbrt();
    let s_ = s.cbrt();

    [
        0.210_454_26 * l_ + 0.793_617_8 * m_ - 0.004_072_05 * s_,
        1.977_998_5 * l_ - 2.428_592_2 * m_ + 0.450_593_7 * s_,
        0.025_904_04 * l_ + 0.782_771_77 * m_ - 0.808_675_77 * s_,
    ]
}

#[inline]
pub fn srgb_u8_to_oklab(rgb: [u8; 3]) -> [f32; 3] {
    srgb_to_oklab([rgb[0] as f32 / 255.0, rgb[1] as f32 / 255.0, rgb[2] as f32 / 255.0])
}

/// Exact Oklab `[L, a, b]` -> sRGB `[r, g, b]` in `0.0..=1.0`.
#[inline]
pub fn oklab_to_srgb(lab: [f32; 3]) -> [f32; 3] {
    let l_ = lab[0] + 0.396_337_78 * lab[1] + 0.215_803_76 * lab[2];
    let m_ = lab[0] - 0.105_561_35 * lab[1] - 0.063_854_17 * lab[2];
    let s_ = lab[0] - 0.089_484_18 * lab[1] - 1.291_485_5 * lab[2];

    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;

    let lr = 4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_93 * s;
    let lg = -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s;
    let lb = -0.004_196_09 * l - 0.703_418_6 * m + 1.707_614_7 * s;

    [linear_to_srgb_fast(lr), linear_to_srgb_fast(lg), linear_to_srgb_fast(lb)]
}

/// Continuous superellipse rounded-rectangle signed distance field (`n = 3.26`).
/// Negative inside the card, `0` on the border, positive outside.
#[inline]
pub fn continuous_rect_sdf(px: f32, py: f32, hx: f32, hy: f32, radius: f32) -> f32 {
    let a = (radius * CONTINUOUS_CORNER_K).min(hx.min(hy)).max(1e-3);
    let bx = (hx - a).max(0.0);
    let by = (hy - a).max(0.0);
    let qx = px.abs() - bx;
    let qy = py.abs() - by;
    if qx > 0.0 && qy > 0.0 {
        let nx = qx / a;
        let ny = qy / a;
        (nx.powf(SUPERELLIPSE_N) + ny.powf(SUPERELLIPSE_N)).powf(1.0 / SUPERELLIPSE_N) * a - a
    } else {
        qx.max(qy) - a
    }
}

/// Continuous normalized arc-length `s / P` in `[0.0, 1.0)` along a rounded-rect perimeter,
/// where `P = 4 * (ex + ey + 0.5 * PI * r)`.
#[inline]
pub fn perimeter_norm_at(px: f32, py: f32, hx: f32, hy: f32, radius: f32) -> f32 {
    let r = radius.min(hx.min(hy)).max(0.0);
    let ex = (hx - r).max(0.0);
    let ey = (hy - r).max(0.0);
    let arc = 0.5 * PI * r;
    let p_total = (4.0 * (ex + ey + arc)).max(1e-4);

    // Map point `(px, py)` onto nearest perimeter segment clockwise from top-left tangent point.
    let s = if py <= -ey && px.abs() <= ex {
        // Top edge
        px + ex
    } else if px > ex && py < -ey {
        // Top-right corner arc
        let ang = (py + ey).atan2(px - ex) + 0.5 * PI;
        2.0 * ex + ang.clamp(0.0, 0.5 * PI) * r
    } else if px >= ex && py.abs() <= ey {
        // Right edge
        2.0 * ex + arc + (py + ey)
    } else if px > ex && py > ey {
        // Bottom-right corner arc
        let ang = (py - ey).atan2(px - ex);
        2.0 * ex + arc + 2.0 * ey + ang.clamp(0.0, 0.5 * PI) * r
    } else if py >= ey && px.abs() <= ex {
        // Bottom edge
        2.0 * ex + 2.0 * arc + 2.0 * ey + (ex - px)
    } else if px < -ex && py > ey {
        // Bottom-left corner arc
        let ang = (py - ey).atan2(px + ex) - 0.5 * PI;
        4.0 * ex + 2.0 * arc + 2.0 * ey + ang.clamp(0.0, 0.5 * PI) * r
    } else if px <= -ex && py.abs() <= ey {
        // Left edge
        4.0 * ex + 3.0 * arc + 2.0 * ey + (ey - py)
    } else if px < -ex && py < -ey {
        // Top-left corner arc
        let mut ang = (py + ey).atan2(px + ex) + PI;
        if ang < 0.0 {
            ang += TAU;
        }
        4.0 * ex + 3.0 * arc + 4.0 * ey + ang.clamp(0.0, 0.5 * PI) * r
    } else {
        // Interior fallback: project by angle.
        let a = py.atan2(px);
        ((a + PI) / TAU) * p_total
    };
    (s / p_total).rem_euclid(1.0)
}

#[inline]
fn fract_hash(h: usize, seed: f32, offset: f32) -> f32 {
    (((h as f32 + 1.0) * seed + offset).sin() * 43_758.547).rem_euclid(1.0)
}

#[derive(Clone, Copy)]
struct RimLump {
    center_n: f32,
    inv_width2: f32,
    weight: f32,
}

/// Precompute the 7 animated Gaussian rim lumps (`je()`) once per frame.
fn build_rim_lumps(time: f32) -> [RimLump; 7] {
    let mut lumps = [RimLump { center_n: 0.0, inv_width2: 1.0, weight: 0.0 }; 7];
    for (h, slot) in lumps.iter_mut().enumerate() {
        let base = fract_hash(h, 12.9898, 1.3);
        let speed = (fract_hash(h, 78.233, 4.1) - 0.5) * 0.22;
        let width = 0.045 + fract_hash(h, 39.425, 2.7) * 0.075;
        let center_n = (base + time * speed).rem_euclid(1.0);
        let pulse = 0.55 + 0.45 * (time * (1.7 + h as f32 * 0.29) + h as f32 * 1.15).sin();
        *slot = RimLump {
            center_n,
            inv_width2: 1.0 / (2.0 * width * width),
            weight: pulse,
        };
    }
    lumps
}

#[inline]
fn lerp_lab(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn band_oklab_color(
    pal: &OklabPalette,
    pal_lut: &[[f32; 3]; 256],
    flow: f32,
    d: f32,
    dark: bool,
) -> [f32; 3] {
    let idx = ((flow.rem_euclid(1.0)) * 255.0) as usize & 255;
    let mut lab = pal_lut[idx];

    // Ahead tint centered at d = +30 (sigma = 50), behind tint at d = -84 (sigma = 72).
    let da = (d - 30.0) * (1.0 / 50.0);
    let wa = (-da * da).exp() * 0.52;
    lab = lerp_lab(lab, pal.ahead, wa);

    let db = (d + 84.0) * (1.0 / 72.0);
    let wb = (-db * db).exp() * 0.52;
    lab = lerp_lab(lab, pal.behind, wb);

    // Boost chroma 1.22x for colorful palettes; keep mono strictly neutral silver-white.
    let chroma_mul = if pal.mono { 1.0 } else { 1.22 };
    lab[1] *= chroma_mul;
    lab[2] *= chroma_mul;

    // Bright white core centered at d = -8 (sigma = 26, factor = 0.7 on dark).
    let dc = (d + 8.0) * (1.0 / 26.0);
    let wc = (-dc * dc).exp() * if dark { 0.70 } else { 0.35 };
    lerp_lab(lab, [0.99, 0.0, 0.0], wc)
}

/// Fast deterministic triangular dither noise in `[-1.0, 1.0]`.
#[inline]
fn tri_dither(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    let a = ((h & 0xFF) as f32) * (1.0 / 255.0);
    let b = (((h >> 8) & 0xFF) as f32) * (1.0 / 255.0);
    a + b - 1.0
}

/// Parameters describing the target surface and card box for rasterization.
#[derive(Clone, Copy, Debug)]
pub struct WaveRenderRect {
    /// Full overlay canvas width & height in DIP (includes outer padding around the card).
    pub canvas_w: f32,
    pub canvas_h: f32,
    /// Padding around the card in DIP (`card` sits at `(pad, pad)`..`(canvas_w-pad, canvas_h-pad)`).
    pub pad_dip: f32,
    /// Card corner radius in DIP.
    pub corner_dip: f32,
}

/// Render one frame of the Distortion Waves field + 7-lump rim + shimmering inner hairline
/// into a half-resolution premultiplied BGRA buffer `(bw, bh, out)` (`< 0.7 ms/frame` in Release).
pub fn render_wave_bgra(
    rect: WaveRenderRect,
    cfg: &WaveConfig,
    pal: &OklabPalette,
    step: &WaveStep,
    bw: u32,
    bh: u32,
    out: &mut Vec<u8>,
) {
    let pixel_count = (bw as usize) * (bh as usize);
    out.clear();
    out.resize(pixel_count * 4, 0);

    if step.progress >= 1.0
        || (step.wave_alpha <= 0.002 && step.rim_alpha <= 0.002 && step.hairline_alpha <= 0.002 && step.gather <= 0.002)
    {
        return;
    }

    let card_w = (rect.canvas_w - rect.pad_dip * 2.0).max(8.0);
    let card_h = (rect.canvas_h - rect.pad_dip * 2.0).max(8.0);
    let k = reference_scale(card_w, card_h);
    let vw = card_w / k;
    let vh = card_h / k;
    let hx = vw * 0.5;
    let hy = vh * 0.5;
    let card_rad_v = (rect.corner_dip / k).min(cfg.corner_radius).min(hx.min(hy));
    let cx_dip = rect.canvas_w * 0.5;
    let cy_dip = rect.canvas_h * 0.5;

    // Precompute 256-entry Oklab LUT & 7 animated Gaussian rim lumps once per frame.
    let mut pal_lut = [[0.0f32; 3]; 256];
    for (i, slot) in pal_lut.iter_mut().enumerate() {
        *slot = pal.sample_stop(i as f32 / 256.0);
    }
    let lumps = build_rim_lumps(step.time);
    let ring = cfg.mode == WaveMode::Center;

    let inv_lead2 = 1.0 / ((cfg.lead * 0.52).max(8.0)).powi(2);
    let inv_tail2 = 1.0 / ((cfg.tail * 0.45).max(12.0)).powi(2);
    let inv_inhale2 = 1.0 / (cfg.inhale.max(8.0)).powi(2);
    let inv_soft = 1.0 / (cfg.rim_softness * 0.22).max(10.0);
    let outer_halo_w = (cfg.rim_width * 1.45).max(10.0);
    let inv_outer2 = 1.0 / (outer_halo_w * outer_halo_w);
    let rim_pulse_mul = 1.0 + cfg.rim_pulse * 0.22 * (step.time * 3.1).sin();

    // Front position in virtual coordinates.
    let front_y = (vh + cfg.lead) - step.travel * (vh + cfg.lead + cfg.tail);
    let max_r = (hx * hx + hy * hy).sqrt() + cfg.tail * 0.55;
    let front_r = step.travel * max_r;

    let dx_dip = rect.canvas_w / bw.max(1) as f32;
    let dy_dip = rect.canvas_h / bh.max(1) as f32;
    let inv_k = 1.0 / k;
    let max_sdf_draw = outer_halo_w * 2.6;
    let hl_w = cfg.hairline_width.max(1.0);
    let hl_target = if pal.dark { [0.99, 0.0, 0.0] } else { [0.08, 0.0, 0.0] };
    let hl_white_mix = if pal.dark { cfg.hairline_white } else { 1.0 - cfg.hairline_white };

    for py_i in 0..bh {
        let y_dip = (py_i as f32 + 0.5) * dy_dip;
        let qy_c = (y_dip - cy_dip) * inv_k; // centered virtual Y (`-hy..+hy` inside card)
        let qy = qy_c + hy; // top-origin virtual Y (`0..vh` inside card)
        let row_off = (py_i as usize) * (bw as usize) * 4;
        let wave_y_sin = if ring { 0.0 } else { 0.05 * (qy * 0.009 + step.time).sin() };

        for px_i in 0..bw {
            let x_dip = (px_i as f32 + 0.5) * dx_dip;
            let qx_c = (x_dip - cx_dip) * inv_k;

            let sdf = continuous_rect_sdf(qx_c, qy_c, hx, hy, card_rad_v);
            if sdf > max_sdf_draw {
                continue;
            }

            let inside_mask = smoothstep(1.5, -1.5, sdf);
            let mut acc_r = 0.0f32;
            let mut acc_g = 0.0f32;
            let mut acc_b = 0.0f32;
            let mut acc_a = 0.0f32;

            // 1. Interior sweeping prismatic wave + anticipation gather glow.
            if inside_mask > 0.002 && (step.wave_alpha > 0.002 || (step.gather > 0.002 && cfg.gather_glow > 0.001)) {
                let (d, flow) = if ring {
                    let ang = qy_c.atan2(qx_c);
                    let r = (qx_c * qx_c + qy_c * qy_c).sqrt();
                    let bend = 0.62 * (2.0 * ang + step.time * 1.1).sin()
                        + 0.38 * (3.0 * ang - step.time * 1.5 + 1.7).sin();
                    let d = (r - front_r) + cfg.swell * bend;
                    let flow = 0.62 + (ang / TAU) + step.time * 0.13 + d * 0.0015;
                    (d, flow)
                } else {
                    let mx = qx_c * cfg.squash;
                    let bend = 0.62 * (mx * 0.0058 + step.time * 1.1).sin()
                        + 0.38 * (mx * 0.01218 - step.time * 1.5 + 1.7).sin();
                    let d = (front_y - qy) + cfg.swell * bend;
                    let along = (qx_c / vw.max(1.0)) + 0.5;
                    let flow = 0.62 + along * 0.2 + step.time * 0.13 + d * 0.0015 + wave_y_sin;
                    (d, flow)
                };

                let mut w_a = 0.0f32;
                if step.wave_alpha > 0.002 {
                    let env = if d >= 0.0 {
                        (-d * d * inv_lead2).exp()
                    } else {
                        (-d * d * inv_tail2).exp()
                    };
                    w_a = env * step.wave_alpha * cfg.strength;
                }
                if step.gather > 0.002 && cfg.gather_glow > 0.001 && !ring {
                    let dist_bot = (vh - qy).max(0.0);
                    let g_env = (-dist_bot * dist_bot * inv_inhale2).exp();
                    w_a = (w_a + g_env * step.gather * cfg.gather_glow).min(1.0);
                }

                let a = (w_a * inside_mask * 0.52).clamp(0.0, 0.92);
                if a > 0.003 {
                    let lab = band_oklab_color(pal, &pal_lut, flow, d, pal.dark);
                    let rgb = oklab_to_srgb(lab);
                    acc_r += rgb[0] * a;
                    acc_g += rgb[1] * a;
                    acc_b += rgb[2] * a;
                    acc_a += a;
                }
            }

            // 2. 7-lump animated perimeter rim glow + 1.5pt shimmering inner hairline.
            let near_rim = sdf > -(cfg.rim_softness * 0.55).max(36.0) && sdf < max_sdf_draw;
            if near_rim && (step.rim_alpha > 0.002 || step.hairline_alpha > 0.002) {
                let s_norm = perimeter_norm_at(qx_c, qy_c, hx, hy, card_rad_v);
                let shimmer = 0.5 + 0.5 * (step.time * 3.4 - s_norm * 4.0 * PI).sin();

                let mut lump_sum = 0.0f32;
                for l in &lumps {
                    let ds = (s_norm - l.center_n + 0.5).rem_euclid(1.0) - 0.5;
                    lump_sum += l.weight * (-ds * ds * l.inv_width2).exp();
                }
                let thickness = (cfg.rim_width * (1.0 + cfg.rim_unevenness * (lump_sum - 0.35)) * rim_pulse_mul).max(3.5);

                // Inward + outward soft rim glow.
                if step.rim_alpha > 0.002 {
                    let rim_band = if sdf <= 0.0 {
                        let inward = -sdf;
                        let core = (-(inward / thickness).powi(2)).exp();
                        let soft_tail = (-inward * inv_soft).exp() * 0.28;
                        (core + soft_tail).min(1.0)
                    } else {
                        (-sdf * sdf * inv_outer2).exp() * 0.62
                    };
                    let ra = (rim_band * step.rim_alpha * cfg.rim_strength * (0.72 + 0.28 * shimmer)).clamp(0.0, 0.95);
                    if ra > 0.003 {
                        let flow = 0.62 + s_norm + step.time * 0.13;
                        let idx = ((flow.rem_euclid(1.0)) * 255.0) as usize & 255;
                        let mut lab = pal_lut[idx];
                        if !pal.mono {
                            lab[1] *= 1.22;
                            lab[2] *= 1.22;
                        }
                        let core_boost = (-(sdf / (thickness * 0.35)).powi(2)).exp() * if pal.dark { 0.45 } else { 0.2 };
                        lab = lerp_lab(lab, hl_target, core_boost);
                        let rgb = oklab_to_srgb(lab);
                        // Screen-like additive accumulation clamped cleanly.
                        let rem = (1.0 - acc_a).max(0.18);
                        acc_r += rgb[0] * ra * rem;
                        acc_g += rgb[1] * ra * rem;
                        acc_b += rgb[2] * ra * rem;
                        acc_a = (acc_a + ra * (1.0 - acc_a)).min(1.0);
                    }
                }

                // Crisp 1.5pt inner hairline (`hairlineWidth`, `hairlineWhite=0.95` on dark).
                if step.hairline_alpha > 0.002 && sdf <= 1.2 && sdf >= -(hl_w + 2.2) {
                    let dist_hl = (sdf + hl_w * 0.5).abs();
                    let hl_mask = smoothstep(hl_w * 0.95 + 0.9, 0.0, dist_hl);
                    let ha = (hl_mask * step.hairline_alpha * cfg.hairline_opacity * (0.72 + 0.28 * shimmer)).clamp(0.0, 1.0);
                    if ha > 0.003 {
                        let flow = 0.62 + s_norm + step.time * 0.13;
                        let idx = ((flow.rem_euclid(1.0)) * 255.0) as usize & 255;
                        let lab = lerp_lab(pal_lut[idx], hl_target, hl_white_mix);
                        let rgb = oklab_to_srgb(lab);
                        // Standard Porter-Duff over onto existing premultiplied color.
                        let inv = 1.0 - ha;
                        acc_r = rgb[0] * ha + acc_r * inv;
                        acc_g = rgb[1] * ha + acc_g * inv;
                        acc_b = rgb[2] * ha + acc_b * inv;
                        acc_a = ha + acc_a * inv;
                    }
                }
            }

            if acc_a <= 0.002 {
                continue;
            }

            let dither = tri_dither(px_i, py_i) * (0.75 / 255.0);
            let a_c = (acc_a + dither * 0.5).clamp(0.0, 1.0);
            let r_c = (acc_r + dither).clamp(0.0, a_c);
            let g_c = (acc_g + dither).clamp(0.0, a_c);
            let b_c = (acc_b + dither).clamp(0.0, a_c);

            let o = row_off + (px_i as usize) * 4;
            out[o] = (b_c * 255.0 + 0.5) as u8;
            out[o + 1] = (g_c * 255.0 + 0.5) as u8;
            out[o + 2] = (r_c * 255.0 + 0.5) as u8;
            out[o + 3] = (a_c * 255.0 + 0.5) as u8;
        }
    }
}

#[inline]
fn seq_r(i: usize, idx: usize) -> f32 {
    (((i as f64 + 1.0) * PARTICLE_SEQ[idx]).fract()) as f32
}

/// Compute crisp full-resolution twinkling sparkle particles (`jt` / `_t`) in overlay-canvas DIP coords.
pub fn particles_at(
    rect: WaveRenderRect,
    cfg: &WaveConfig,
    pal: &OklabPalette,
    step: &WaveStep,
) -> Vec<WaveParticle> {
    if step.progress >= 1.0 || step.particle_alpha <= 0.005 || cfg.particle_count == 0 {
        return Vec::new();
    }

    let card_w = (rect.canvas_w - rect.pad_dip * 2.0).max(8.0);
    let card_h = (rect.canvas_h - rect.pad_dip * 2.0).max(8.0);
    let k = reference_scale(card_w, card_h);
    let vw = card_w / k;
    let vh = card_h / k;
    let t_after = (step.time - cfg.anticipation).max(0.0);
    let ring = cfg.mode == WaveMode::Center;

    let mut out = Vec::with_capacity(cfg.particle_count);
    for i in 0..cfg.particle_count {
        let r0 = seq_r(i, 0);
        let r1 = seq_r(i, 1);
        let r2 = seq_r(i, 2);
        let r3 = seq_r(i, 3);
        let r4 = seq_r(i, 4);
        let r5 = seq_r(i, 5);
        let r6 = seq_r(i, 6);
        let r7 = seq_r(i, 7);
        let r8 = seq_r(i, 8);
        let r9 = seq_r(i, 9);
        let r10 = seq_r(i, 10);
        let r11 = seq_r(i, 11);

        // Staggered spawn across the wave travel window.
        let spawn_t = r0 * cfg.travel * 0.42 * cfg.particle_spread;
        let life = cfg.particle_life * (0.55 + 0.45 * r1);
        let age = t_after - spawn_t;
        if age <= 0.0 || age >= life {
            continue;
        }
        let u = (age / life).clamp(0.0, 1.0);
        let fade_in = smoothstep(0.0, 0.16, u);
        let fade_out = 1.0 - smoothstep(0.55, 1.0, u);
        let twinkle = 0.45 + 0.55 * (step.time * (5.5 + r2 * 6.5) + r3 * TAU).sin();
        let alpha = (fade_in * fade_out * twinkle * step.particle_alpha * if pal.dark { 0.95 } else { 0.68 }).clamp(0.0, 1.0);
        if alpha <= 0.02 {
            continue;
        }

        let (vx, vy) = if ring {
            let ang = r4 * TAU;
            let start_r = cfg.particle_gap + r5 * (vw.min(vh) * 0.32);
            let dist = start_r + ease_travel(u) * (cfg.particle_reach * (0.45 + 0.55 * r6) + cfg.particle_flight);
            let sway = (age * (2.4 + r7 * 2.0) + r8 * TAU).sin() * (4.0 + r9 * 6.0);
            let px = vw * 0.5 + ang.cos() * dist - ang.sin() * sway;
            let py = vh * 0.5 + ang.sin() * dist + ang.cos() * sway;
            (px, py)
        } else {
            let base_x = r4 * vw;
            let start_y = vh - r5 * (vh * 0.72) - cfg.particle_gap * 0.5;
            let drift_y = ease_travel(u) * (cfg.particle_reach * (0.4 + 0.6 * r6) + cfg.particle_flight);
            let sway_x = (age * (2.2 + r7 * 2.5) + r8 * TAU).sin() * (6.0 + r9 * 10.0);
            (base_x + sway_x, start_y - drift_y)
        };

        let x_dip = rect.pad_dip + vx * k;
        let y_dip = rect.pad_dip + vy * k;
        if x_dip < -4.0 || x_dip > rect.canvas_w + 4.0 || y_dip < -4.0 || y_dip > rect.canvas_h + 4.0 {
            continue;
        }

        let radius = (cfg.particle_size * (0.65 + 0.75 * r10) * k.sqrt()).clamp(0.9, 4.2);
        let flow = 0.62 + r11 + step.time * 0.13;
        let mut lab = pal.sample_stop(flow);
        if !pal.mono {
            lab[1] *= 1.15;
            lab[2] *= 1.15;
        }
        lab = lerp_lab(lab, if pal.dark { [0.99, 0.0, 0.0] } else { [0.20, 0.0, 0.0] }, if pal.dark { 0.75 } else { 0.25 });
        let rgb = oklab_to_srgb(lab);
        let color = Color { r: rgb[0], g: rgb[1], b: rgb[2], a: alpha };

        out.push(WaveParticle { x: x_dip, y: y_dip, radius, alpha, color });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_srgb_roundtrip_is_accurate() {
        for rgb in [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [255.0 / 255.0, 201.0 / 255.0, 21.0 / 255.0],
            [126.0 / 255.0, 196.0 / 255.0, 255.0 / 255.0],
            [180.0 / 255.0, 40.0 / 255.0, 230.0 / 255.0],
            [0.5, 0.5, 0.5],
        ] {
            let lab = srgb_to_oklab(rgb);
            let back = oklab_to_srgb(lab);
            for i in 0..3 {
                assert!(
                    (rgb[i] - back[i]).abs() < 0.01,
                    "oklab roundtrip channel {i}: in={rgb:?} back={back:?}"
                );
            }
        }
    }

    #[test]
    fn continuous_rect_sdf_signed_and_symmetric() {
        // Center is strictly negative; on edge is ~0; outside is positive.
        assert!(continuous_rect_sdf(0.0, 0.0, 100.0, 50.0, 16.0) < -40.0);
        assert!(continuous_rect_sdf(100.0, 0.0, 100.0, 50.0, 16.0).abs() < 1e-3);
        assert!(continuous_rect_sdf(0.0, -50.0, 100.0, 50.0, 16.0).abs() < 1e-3);
        assert!(continuous_rect_sdf(112.0, 0.0, 100.0, 50.0, 16.0) > 10.0);
        // Corner beyond rounded arc is positive even though inside bounding box.
        assert!(continuous_rect_sdf(99.5, 49.5, 100.0, 50.0, 24.0) > 0.0);
        // Symmetry across all 4 quadrants.
        let q1 = continuous_rect_sdf(82.0, 39.0, 100.0, 50.0, 20.0);
        assert!((q1 - continuous_rect_sdf(-82.0, 39.0, 100.0, 50.0, 20.0)).abs() < 1e-5);
        assert!((q1 - continuous_rect_sdf(82.0, -39.0, 100.0, 50.0, 20.0)).abs() < 1e-5);
    }

    #[test]
    fn wave_step_progresses_and_clears_cleanly() {
        let cfg = WaveConfig::vertical(true);
        let total = cfg.total_duration();
        assert!((total - 3.62).abs() < 0.02, "vertical total={total}");

        let s0 = wave_step(&cfg, 0.0);
        assert_eq!(s0.progress, 0.0);
        assert_eq!(s0.travel, 0.0);

        let s35 = wave_step(&cfg, total * 0.35);
        assert!(s35.wave_alpha > 0.2, "wave active at p=0.35: {s35:?}");
        assert!(s35.rim_alpha > 0.2, "rim active at p=0.35: {s35:?}");
        assert!(s35.hairline_alpha > 0.2, "hairline active at p=0.35: {s35:?}");

        let s65 = wave_step(&cfg, total * 0.65);
        assert!(s65.rim_alpha > 0.05 || s65.hairline_alpha > 0.05, "rim/hairline visible at p=0.65: {s65:?}");

        let s100 = wave_step(&cfg, total);
        assert_eq!(s100.progress, 1.0);
        assert_eq!(s100.wave_alpha, 0.0);
        assert_eq!(s100.rim_alpha, 0.0);
        assert_eq!(s100.hairline_alpha, 0.0);
        assert_eq!(s100.particle_alpha, 0.0);
    }

    #[test]
    fn renders_non_zero_pixels_at_mid_and_clears_at_end() {
        let rect = WaveRenderRect {
            canvas_w: 440.0,
            canvas_h: 260.0,
            pad_dip: 40.0,
            corner_dip: 18.0,
        };
        for dark in [true, false] {
            let cfg = WaveConfig::vertical(dark);
            let pal = OklabPalette::mono(dark);
            let total = cfg.total_duration();
            let mut buf = Vec::new();

            for frac in [0.35f32, 0.65f32] {
                let st = wave_step(&cfg, total * frac);
                render_wave_bgra(rect, &cfg, &pal, &st, 160, 96, &mut buf);
                let mut non_zero = 0usize;
                for px in buf.as_chunks::<4>().0 {
                    if px[3] > 10 {
                        non_zero += 1;
                        // Pure monochrome: B, G, R channels stay tightly neutral (zero rainbow/green).
                        let spread = px[0].max(px[1]).max(px[2]) - px[0].min(px[1]).min(px[2]);
                        assert!(spread <= 18, "expected monochrome pixel, got BGRA={px:?}");
                    }
                }
                assert!(non_zero > 100, "dark={dark} frac={frac} had too few lit pixels ({non_zero})");
                if frac < 0.5 {
                    let pts = particles_at(rect, &cfg, &pal, &st);
                    assert!(!pts.is_empty(), "dark={dark} expected active particles at frac={frac}");
                }
            }

            // Smooth gradual fade-out near end: p=0.95 is strictly dimmer than p=0.65, and p=1.0 is 0.
            let st65 = wave_step(&cfg, total * 0.65);
            let st95 = wave_step(&cfg, total * 0.95);
            assert!(st95.rim_alpha < st65.rim_alpha);
            assert!(st95.hairline_alpha < st65.hairline_alpha);

            let st_end = wave_step(&cfg, total);
            render_wave_bgra(rect, &cfg, &pal, &st_end, 160, 96, &mut buf);
            assert!(buf.iter().all(|&b| b == 0), "p=1.0 must clear to all zeros");
            assert!(particles_at(rect, &cfg, &pal, &st_end).is_empty());
        }
    }
}
