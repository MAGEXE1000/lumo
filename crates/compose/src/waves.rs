//! Pure-monochrome true-shape luminous shimmer engine for **Drop**.
//!
//! Uses exact Euclidean rounded-rectangle geometry (`sd_rounded_box`) matching `rad_px`
//! verbatim — true semicircular pill when anchored to `Island::Pill`, exact rounded square
//! when anchored to `What::DropPreview`, with **zero squircle distortion** and **zero RGB
//! chroma tint**:
//! - Tight outer halo padding (`PAD_DIP = 14.0`), no oversized dark backdrop box.
//! - Pure monochrome silver-white wavefront (`r == g == b` on every pixel).
//! - Soft bright inner/edge hairline shimmer + delicate outward luminous halo ring that glides
//!   smoothly from the border and dissolves cleanly to `alpha = 0.0` over `0.95s` with zero snap.
//! - Subtle full-resolution white micro-glint sparkles hugging the exact rounded-box contour.

use lumo_shapes::color::Color;
use std::f32::consts::{PI, TAU};

/// Total duration of the monochrome luminous shimmer sweep (`0.95s`, smooth ease to 0).
pub const SHIMMER_DURATION: f32 = 0.95;

/// Deterministic quasirandom sequence constants for perimeter micro-glints.
const GLINT_SEQ: [f64; 6] = [
    0.754_877_666_2,
    0.819_172_513_4,
    0.671_043_606_7,
    0.414_213_562_4,
    0.618_033_988_7,
    0.472_135_955_0,
];

/// Monochrome shimmer configuration.
#[derive(Clone, Copy, Debug)]
pub struct WaveConfig {
    pub dark: bool,
    pub duration: f32,
    pub halo_strength: f32,
    pub hairline_strength: f32,
    pub sheen_strength: f32,
    pub particle_count: usize,
}

impl WaveConfig {
    /// Default pure-monochrome luminous shimmer preset (`0.95s`).
    pub fn shimmer(dark: bool) -> Self {
        Self {
            dark,
            duration: SHIMMER_DURATION,
            halo_strength: if dark { 0.72 } else { 0.42 },
            hairline_strength: if dark { 0.92 } else { 0.56 },
            sheen_strength: if dark { 0.16 } else { 0.10 },
            particle_count: 24,
        }
    }

    #[inline]
    pub fn total_duration(&self) -> f32 {
        self.duration
    }
}

/// Timeline snapshot produced by `wave_step()`.
#[derive(Clone, Copy, Debug)]
pub struct WaveStep {
    /// Raw elapsed seconds (`0.0..=duration`).
    pub time: f32,
    /// Normalized overall progress `0.0..=1.0`.
    pub progress: f32,
    /// Smooth cubic-out halo expansion progress `0.0..=1.0`.
    pub travel: f32,
    /// Outward luminous halo ring envelope (`0.0..=1.0`).
    pub halo_alpha: f32,
    /// Crisp border hairline shimmer envelope (`0.0..=1.0`).
    pub hairline_alpha: f32,
    /// Soft inner rim catchlight sheen (`0.0..=1.0`).
    pub sheen_alpha: f32,
    /// Perimeter micro-glint sparkle envelope (`0.0..=1.0`).
    pub particle_alpha: f32,
}

/// One crisp full-resolution pure-monochrome micro-glint particle.
#[derive(Clone, Copy, Debug)]
pub struct WaveParticle {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub alpha: f32,
    pub color: Color,
}

/// Target canvas and exact rounded-rectangle card geometry in DIP.
#[derive(Clone, Copy, Debug)]
pub struct WaveRenderRect {
    /// Full overlay canvas width & height in DIP (`card + 2 * pad_dip`).
    pub canvas_w: f32,
    pub canvas_h: f32,
    /// Tight outer halo padding around the card in DIP (`14.0`).
    pub pad_dip: f32,
    /// Exact corner radius in DIP matching the card/pill `rad_px / scale` verbatim.
    pub corner_dip: f32,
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

#[inline]
pub fn ease_out_cubic(u: f32) -> f32 {
    let inv = 1.0 - u.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Exact Euclidean rounded-rectangle signed distance field matching Direct2D `FillRoundedRectangle`.
///
/// Negative inside the box, `0.0` strictly on the border, positive outside.
/// When `radius == hy`, produces an exact true semicircular pill (zero squircle distortion).
#[inline]
pub fn sd_rounded_box(px: f32, py: f32, hx: f32, hy: f32, radius: f32) -> f32 {
    let r = radius.clamp(0.0, hx.min(hy));
    let qx = px.abs() - (hx - r);
    let qy = py.abs() - (hy - r);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

/// Continuous normalized arc-length `s / P` in `[0.0, 1.0)` along an exact rounded rectangle.
#[inline]
pub fn perimeter_norm_at(px: f32, py: f32, hx: f32, hy: f32, radius: f32) -> f32 {
    let r = radius.clamp(0.0, hx.min(hy));
    let ex = (hx - r).max(0.0);
    let ey = (hy - r).max(0.0);
    let arc = 0.5 * PI * r;
    let p_total = (4.0 * (ex + ey + arc)).max(1e-4);

    let s = if py <= -ey && px.abs() <= ex {
        px + ex
    } else if px > ex && py < -ey {
        let ang = (py + ey).atan2(px - ex) + 0.5 * PI;
        2.0 * ex + ang.clamp(0.0, 0.5 * PI) * r
    } else if px >= ex && py.abs() <= ey {
        2.0 * ex + arc + (py + ey)
    } else if px > ex && py > ey {
        let ang = (py - ey).atan2(px - ex);
        2.0 * ex + arc + 2.0 * ey + ang.clamp(0.0, 0.5 * PI) * r
    } else if py >= ey && px.abs() <= ex {
        2.0 * ex + 2.0 * arc + 2.0 * ey + (ex - px)
    } else if px < -ex && py > ey {
        let ang = (py - ey).atan2(px + ex) - 0.5 * PI;
        4.0 * ex + 2.0 * arc + 2.0 * ey + ang.clamp(0.0, 0.5 * PI) * r
    } else if px <= -ex && py.abs() <= ey {
        4.0 * ex + 3.0 * arc + 2.0 * ey + (ey - py)
    } else if px < -ex && py < -ey {
        let mut ang = (py + ey).atan2(px + ex) + PI;
        if ang < 0.0 {
            ang += TAU;
        }
        4.0 * ex + 3.0 * arc + 4.0 * ey + ang.clamp(0.0, 0.5 * PI) * r
    } else {
        ((py.atan2(px) + PI) / TAU) * p_total
    };
    (s / p_total).rem_euclid(1.0)
}

/// Evaluate exact point + outward unit normal on the rounded-box contour at `s_norm in [0, 1)`.
fn perimeter_point_normal(s_norm: f32, hx: f32, hy: f32, radius: f32) -> (f32, f32, f32, f32) {
    let r = radius.clamp(0.0, hx.min(hy));
    let ex = (hx - r).max(0.0);
    let ey = (hy - r).max(0.0);
    let top_len = 2.0 * ex;
    let right_len = 2.0 * ey;
    let arc_len = 0.5 * PI * r;
    let p_total = (2.0 * top_len + 2.0 * right_len + 4.0 * arc_len).max(1e-4);
    let mut s = s_norm.rem_euclid(1.0) * p_total;

    // Top straight
    if s <= top_len {
        return (-ex + s, -hy, 0.0, -1.0);
    }
    s -= top_len;
    // Top-right arc
    if s <= arc_len && r > 1e-4 {
        let a = -0.5 * PI + (s / r);
        let (ca, sa) = (a.cos(), a.sin());
        return (ex + ca * r, -ey + sa * r, ca, sa);
    }
    s -= arc_len;
    // Right straight
    if s <= right_len {
        return (hx, -ey + s, 1.0, 0.0);
    }
    s -= right_len;
    // Bottom-right arc
    if s <= arc_len && r > 1e-4 {
        let a = s / r;
        let (ca, sa) = (a.cos(), a.sin());
        return (ex + ca * r, ey + sa * r, ca, sa);
    }
    s -= arc_len;
    // Bottom straight
    if s <= top_len {
        return (ex - s, hy, 0.0, 1.0);
    }
    s -= top_len;
    // Bottom-left arc
    if s <= arc_len && r > 1e-4 {
        let a = 0.5 * PI + (s / r);
        let (ca, sa) = (a.cos(), a.sin());
        return (-ex + ca * r, ey + sa * r, ca, sa);
    }
    s -= arc_len;
    // Left straight
    if s <= right_len {
        return (-hx, ey - s, -1.0, 0.0);
    }
    s -= right_len;
    // Top-left arc
    let a = PI + if r > 1e-4 { (s / r).min(0.5 * PI) } else { 0.0 };
    let (ca, sa) = (a.cos(), a.sin());
    (-ex + ca * r, -ey + sa * r, ca, sa)
}

/// Evaluate the smooth `0.95s` luminous shimmer timeline at `elapsed_sec`.
pub fn wave_step(cfg: &WaveConfig, elapsed_sec: f32) -> WaveStep {
    let total = cfg.total_duration().max(1e-4);
    let t = elapsed_sec.clamp(0.0, total);
    let p = (t / total).clamp(0.0, 1.0);
    if p >= 1.0 {
        return WaveStep {
            time: total,
            progress: 1.0,
            travel: 1.0,
            halo_alpha: 0.0,
            hairline_alpha: 0.0,
            sheen_alpha: 0.0,
            particle_alpha: 0.0,
        };
    }

    let travel = ease_out_cubic(p);
    // Smooth final ease-out guarantee so alpha glides cleanly to 0.0 with zero abrupt snap.
    let tail_clear = 1.0 - smoothstep(0.60, 1.0, p);

    let halo_in = smoothstep(0.0, 0.12, p);
    let halo_out = (1.0 - smoothstep(0.24, 1.0, p)).powf(1.35);
    let halo_alpha = (halo_in * halo_out * tail_clear).clamp(0.0, 1.0);

    let hl_in = smoothstep(0.0, 0.10, p);
    let hl_out = (1.0 - smoothstep(0.20, 1.0, p)).powf(1.45);
    let hairline_alpha = (hl_in * hl_out * tail_clear).clamp(0.0, 1.0);

    let sh_in = smoothstep(0.0, 0.14, p);
    let sh_out = 1.0 - smoothstep(0.18, 0.72, p);
    let sheen_alpha = (sh_in * sh_out).clamp(0.0, 1.0);

    let p_in = smoothstep(0.02, 0.18, p);
    let p_out = (1.0 - smoothstep(0.42, 1.0, p)).powf(1.25);
    let particle_alpha = (p_in * p_out * tail_clear).clamp(0.0, 1.0);

    WaveStep {
        time: t,
        progress: p,
        travel,
        halo_alpha,
        hairline_alpha,
        sheen_alpha,
        particle_alpha,
    }
}

/// Fast deterministic neutral dither in `[-0.5, 0.5]` (applied identically to R, G, B so `r == g == b`).
#[inline]
fn mono_dither(x: u32, y: u32) -> f32 {
    let mut h = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    let a = ((h & 0xFF) as f32) * (1.0 / 255.0);
    let b = (((h >> 8) & 0xFF) as f32) * (1.0 / 255.0);
    (a + b - 1.0) * 0.5
}

/// Render one frame of the true-shape pure-monochrome luminous shimmer into a premultiplied
/// BGRA buffer `(bw, bh, out)` (`r == g == b` on every single pixel, `< 0.3 ms/frame` in Release).
pub fn render_wave_bgra(
    rect: WaveRenderRect,
    cfg: &WaveConfig,
    step: &WaveStep,
    bw: u32,
    bh: u32,
    out: &mut Vec<u8>,
) {
    let pixel_count = (bw as usize) * (bh as usize);
    out.clear();
    out.resize(pixel_count * 4, 0);

    if step.progress >= 1.0
        || (step.halo_alpha <= 0.002 && step.hairline_alpha <= 0.002 && step.sheen_alpha <= 0.002)
    {
        return;
    }

    let card_w = (rect.canvas_w - rect.pad_dip * 2.0).max(8.0);
    let card_h = (rect.canvas_h - rect.pad_dip * 2.0).max(8.0);
    let hx = card_w * 0.5;
    let hy = card_h * 0.5;
    let rad = rect.corner_dip.clamp(0.0, hx.min(hy));
    let cx = rect.canvas_w * 0.5;
    let cy = rect.canvas_h * 0.5;

    let dx = rect.canvas_w / bw.max(1) as f32;
    let dy = rect.canvas_h / bh.max(1) as f32;

    // Outward halo glides smoothly across 0..0.78*pad_dip and clears completely before the buffer edge.
    let halo_center = step.travel * (rect.pad_dip * 0.68);
    let halo_width = 2.0 + 2.8 * step.travel;
    let inv_halo_w2 = 1.0 / (halo_width * halo_width);
    let max_out = (rect.pad_dip - 0.75).max(2.0);
    let lum: f32 = if cfg.dark { 1.0 } else { 0.18 };

    for py_i in 0..bh {
        let y_dip = (py_i as f32 + 0.5) * dy;
        let qy = y_dip - cy;
        let row_off = (py_i as usize) * (bw as usize) * 4;

        for px_i in 0..bw {
            let x_dip = (px_i as f32 + 0.5) * dx;
            let qx = x_dip - cx;

            let sdf = sd_rounded_box(qx, qy, hx, hy, rad);
            if sdf > max_out || sdf < -12.0 {
                continue;
            }

            // Smooth fade to zero right before outer canvas boundary so zero rectangular clip edge ever shows.
            let edge_guard = if sdf > 0.0 {
                1.0 - smoothstep(max_out * 0.62, max_out, sdf)
            } else {
                1.0
            };

            let s_norm = perimeter_norm_at(qx, qy, hx, hy, rad);
            let shimmer = 0.72 + 0.28 * (step.progress * 7.2 - s_norm * 4.0 * PI).sin();
            let glint = 0.5 + 0.5 * (step.progress * 9.5 - s_norm * TAU).sin();

            let mut a = 0.0f32;

            // 1. Delicate outward luminous halo ring gliding off the true rounded border.
            if step.halo_alpha > 0.002 && sdf >= -2.5 {
                let d_ring = sdf - halo_center;
                let ring = (-d_ring * d_ring * inv_halo_w2).exp();
                let ra = ring * step.halo_alpha * cfg.halo_strength * shimmer * edge_guard;
                a = a + ra * (1.0 - a);
            }

            // 2. Crisp 1.4 DIP luminous inner/edge hairline hugging `sdf == 0`.
            if step.hairline_alpha > 0.002 && (-2.4..=1.4).contains(&sdf) {
                let d_hl = (sdf + 0.45).abs();
                let hl = smoothstep(1.55, 0.0, d_hl);
                let ha = hl * step.hairline_alpha * cfg.hairline_strength * (0.68 + 0.32 * glint);
                a = a + ha * (1.0 - a);
            }

            // 3. Gentle frosted rim catchlight sheen strictly inside the border (`-10..0` DIP).
            if step.sheen_alpha > 0.002 && (-10.5..=0.0).contains(&sdf) {
                let inward = -sdf;
                let sh = (-inward * 0.32).exp() * smoothstep(10.5, 0.0, inward);
                let sa = sh * step.sheen_alpha * cfg.sheen_strength * shimmer;
                a = a + sa * (1.0 - a);
            }

            if a <= 0.002 {
                continue;
            }

            let dither = mono_dither(px_i, py_i) * (0.75 / 255.0);
            let a_c = (a + dither).clamp(0.0, 1.0);
            let v_u8 = ((lum * a_c) * 255.0 + 0.5).clamp(0.0, a_c * 255.0) as u8;
            let a_u8 = (a_c * 255.0 + 0.5) as u8;

            let o = row_off + (px_i as usize) * 4;
            out[o] = v_u8;
            out[o + 1] = v_u8;
            out[o + 2] = v_u8;
            out[o + 3] = a_u8;
        }
    }
}

#[inline]
fn seq_r(i: usize, idx: usize) -> f32 {
    (((i as f64 + 1.0) * GLINT_SEQ[idx]).fract()) as f32
}

/// Compute subtle pure-monochrome micro-glint sparkles hugging the exact rounded-box contour.
pub fn particles_at(rect: WaveRenderRect, cfg: &WaveConfig, step: &WaveStep) -> Vec<WaveParticle> {
    if step.progress >= 1.0 || step.particle_alpha <= 0.005 || cfg.particle_count == 0 {
        return Vec::new();
    }

    let card_w = (rect.canvas_w - rect.pad_dip * 2.0).max(8.0);
    let card_h = (rect.canvas_h - rect.pad_dip * 2.0).max(8.0);
    let hx = card_w * 0.5;
    let hy = card_h * 0.5;
    let rad = rect.corner_dip.clamp(0.0, hx.min(hy));
    let cx = rect.canvas_w * 0.5;
    let cy = rect.canvas_h * 0.5;
    let lum: f32 = if cfg.dark { 1.0 } else { 0.18 };
    let max_drift = (rect.pad_dip - 2.5).max(3.0);

    let mut out = Vec::with_capacity(cfg.particle_count);
    for i in 0..cfg.particle_count {
        let s_norm = seq_r(i, 0);
        let delay = seq_r(i, 1) * 0.22;
        let life = 0.52 + 0.36 * seq_r(i, 2);
        let age = step.progress - delay;
        if age <= 0.0 || age >= life {
            continue;
        }
        let u = (age / life).clamp(0.0, 1.0);
        let fade = smoothstep(0.0, 0.20, u) * (1.0 - smoothstep(0.45, 1.0, u));
        let twinkle = 0.55 + 0.45 * (step.time * (9.0 + seq_r(i, 3) * 7.0) + seq_r(i, 4) * TAU).sin();
        let alpha = (fade * twinkle * step.particle_alpha * if cfg.dark { 0.85 } else { 0.55 }).clamp(0.0, 1.0);
        if alpha <= 0.03 {
            continue;
        }

        let (px, py, nx, ny) = perimeter_point_normal(s_norm, hx, hy, rad);
        let drift = ease_out_cubic(u) * (max_drift * (0.45 + 0.55 * seq_r(i, 5)));
        let x = cx + px + nx * drift;
        let y = cy + py + ny * drift;
        if x < 1.5 || x > rect.canvas_w - 1.5 || y < 1.5 || y > rect.canvas_h - 1.5 {
            continue;
        }
        let radius = 0.85 + 0.85 * seq_r(i, 3);
        let color = Color { r: lum, g: lum, b: lum, a: alpha };
        out.push(WaveParticle { x, y, radius, alpha, color });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sd_rounded_box_matches_true_pill_and_rounded_square() {
        // True semicircular pill: width = 200 (hx = 100), height = 40 (hy = 20), radius = 20.
        assert!(sd_rounded_box(0.0, 0.0, 100.0, 20.0, 20.0) <= -19.9);
        // Straight top/bottom and exact semicircular left/right tips sit at sdf == 0.
        assert!(sd_rounded_box(0.0, 20.0, 100.0, 20.0, 20.0).abs() < 1e-4);
        assert!(sd_rounded_box(100.0, 0.0, 100.0, 20.0, 20.0).abs() < 1e-4);
        // 45° point on the semicircular right cap `(80 + 20*cos45, 20*sin45)` must have sdf == 0 (not squircle!).
        let c45 = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            sd_rounded_box(80.0 + 20.0 * c45, 20.0 * c45, 100.0, 20.0, 20.0).abs() < 1e-4,
            "pill cap must be a true circle, not a squircle"
        );
        // Exact rounded square corner `(hx - r + r*cos45, hy - r + r*sin45)` also sits strictly at sdf == 0.
        assert!(sd_rounded_box(132.0 + 18.0 * c45, 110.0 + 18.0 * c45, 150.0, 128.0, 18.0).abs() < 1e-4);
        // Bounding-box corner outside circular arc is strictly positive.
        assert!(sd_rounded_box(100.0, 20.0, 100.0, 20.0, 20.0) > 5.0);
    }

    #[test]
    fn shimmer_timeline_eases_cleanly_to_zero_over_095s() {
        let cfg = WaveConfig::shimmer(true);
        assert!((cfg.total_duration() - 0.95).abs() < 1e-4);

        let s0 = wave_step(&cfg, 0.0);
        assert_eq!(s0.progress, 0.0);

        let s20 = wave_step(&cfg, 0.20);
        assert!(s20.halo_alpha > 0.35, "halo active at t=0.20: {s20:?}");
        assert!(s20.hairline_alpha > 0.35, "hairline active at t=0.20: {s20:?}");

        let s75 = wave_step(&cfg, 0.75);
        assert!(s75.halo_alpha < s20.halo_alpha);
        assert!(s75.hairline_alpha < s20.hairline_alpha);

        let s_end = wave_step(&cfg, cfg.total_duration());
        assert_eq!(s_end.progress, 1.0);
        assert_eq!(s_end.halo_alpha, 0.0);
        assert_eq!(s_end.hairline_alpha, 0.0);
        assert_eq!(s_end.sheen_alpha, 0.0);
        assert_eq!(s_end.particle_alpha, 0.0);
    }

    #[test]
    fn renders_strict_monochrome_zero_chroma_pixels_and_clears_at_end() {
        // Test both a true semicircular pill and a DropPreview rounded square.
        let rects = [
            WaveRenderRect { canvas_w: 248.0, canvas_h: 68.0, pad_dip: 14.0, corner_dip: 20.0 },
            WaveRenderRect { canvas_w: 328.0, canvas_h: 284.0, pad_dip: 14.0, corner_dip: 18.0 },
        ];
        for rect in rects {
            for dark in [true, false] {
                let cfg = WaveConfig::shimmer(dark);
                let mut buf = Vec::new();

                let st_mid = wave_step(&cfg, cfg.total_duration() * 0.25);
                render_wave_bgra(rect, &cfg, &st_mid, 160, 80, &mut buf);
                let mut lit = 0usize;
                for px in buf.as_chunks::<4>().0 {
                    // Strict zero-chroma monochrome: B == G == R on EVERY pixel!
                    assert_eq!(px[0], px[1], "B != G in pixel {px:?}");
                    assert_eq!(px[1], px[2], "G != R in pixel {px:?}");
                    assert!(px[0] <= px[3], "premultiplied invariant violated: {px:?}");
                    if px[3] > 10 {
                        lit += 1;
                    }
                }
                assert!(lit > 40, "dark={dark} rect={rect:?} had too few lit pixels ({lit})");

                let pts = particles_at(rect, &cfg, &st_mid);
                assert!(!pts.is_empty(), "expected perimeter micro-glints");
                for pt in &pts {
                    assert_eq!(pt.color.r, pt.color.g);
                    assert_eq!(pt.color.g, pt.color.b);
                }

                let st_end = wave_step(&cfg, cfg.total_duration());
                render_wave_bgra(rect, &cfg, &st_end, 160, 80, &mut buf);
                assert!(buf.iter().all(|&b| b == 0), "p=1.0 must clear to all zeros");
                assert!(particles_at(rect, &cfg, &st_end).is_empty());
            }
        }
    }
}
