//! Photorealistic 3D-lit volumetric weather sprites & live atmospheric effects.
//!
//! Pure-Rust procedural cumulus clouds, radiant sun, and cratered crescent moon are
//! synthesized lazily ONCE per variant into premultiplied BGRA `Bitmap` caches
//! (~140–200 KB each, 0% runtime CPU per frame). Lightweight live D2D overlays
//! animate parallax drift, falling diagonal rain streaks, branching lightning bolts,
//! drifting snowflakes, and twinkling night stars.

use lumo_compose::{Bitmap, Painter};
use lumo_core::color::{rgb, Color};
use lumo_core::feeds::Sky;
use lumo_core::{rect, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SpriteKind {
    CloudSunlit,
    CloudOvercast,
    CloudDarkBack,
    CloudRain,
    CloudStorm,
    CloudSnow,
    CloudNight,
    Sun,
    MoonDark,
    MoonLight,
}

/// Pure CPU premultiplied BGRA sprite `(w, h, bgra)` — zero COM/D2D pointers kept in TLS so
/// thread teardown on process exit never fast-fails (`0xC000000D`).
type CachedSprite = (u32, u32, Vec<u8>);

thread_local! {
    static CACHE: RefCell<HashMap<SpriteKind, CachedSprite>> = RefCell::new(HashMap::new());
}

fn rgba_to_bgra(w: u32, h: u32, rgba: &[u8]) -> CachedSprite {
    debug_assert_eq!(rgba.len(), (w * h * 4) as usize);
    let mut bgra = Vec::with_capacity(rgba.len());
    for p in rgba.as_chunks::<4>().0 {
        let a = p[3] as u16;
        let r = ((p[0] as u16 * a + 127) / 255) as u8;
        let g = ((p[1] as u16 * a + 127) / 255) as u8;
        let b = ((p[2] as u16 * a + 127) / 255) as u8;
        bgra.extend_from_slice(&[b, g, r, p[3]]);
    }
    (w, h, bgra)
}

fn sprite(kind: SpriteKind) -> Rc<Bitmap> {
    let (w, h, bgra) = CACHE.with(|c| {
        if let Some(s) = c.borrow().get(&kind) {
            return s.clone();
        }
        let s = build_sprite(kind);
        c.borrow_mut().insert(kind, s.clone());
        s
    });
    Bitmap::new(w, h, bgra)
}

/// Release cached volumetric weather sprites if memory trim is requested while Weather is closed.
#[allow(dead_code)]
pub fn trim_cache() {
    CACHE.with(|c| {
        c.borrow_mut().clear();
    });
}

// ---------------------------------------------------------------------------
// Fast deterministic smooth value noise & 4-octave fBm
// ---------------------------------------------------------------------------

#[inline]
fn hash2(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(374_761_393)
        ^ (y as u32).wrapping_mul(668_265_263)
        ^ seed.wrapping_mul(2_246_822_519);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0x00FF_FFFF) as f32 / 16_777_215.0
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn vnoise(x: f32, y: f32, seed: u32) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let fx = x - xi as f32;
    let fy = y - yi as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash2(xi, yi, seed);
    let b = hash2(xi + 1, yi, seed);
    let c = hash2(xi, yi + 1, seed);
    let d = hash2(xi + 1, yi + 1, seed);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uy
}

fn fbm(mut x: f32, mut y: f32, seed: u32) -> f32 {
    let mut sum = 0.0f32;
    let mut amp = 0.5f32;
    for i in 0..4u32 {
        sum += amp * vnoise(x, y, seed.wrapping_add(i * 131));
        x = x * 2.04 + 1.7;
        y = y * 2.04 - 0.9;
        amp *= 0.5;
    }
    sum
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

// ---------------------------------------------------------------------------
// Volumetric 3D-lit cumulus cloud generator
// ---------------------------------------------------------------------------

struct CloudTheme {
    w: u32,
    h: u32,
    seed: u32,
    /// Light direction (normalized, pointing toward light source).
    light: [f32; 3],
    /// Bright sunlit / rim-lit crest RGB (0..1).
    lit: [f32; 3],
    /// Mid body RGB (0..1).
    mid: [f32; 3],
    /// Deep underside shadow RGB (0..1).
    shadow: [f32; 3],
    /// Optional subtle inner cloud glow (storm belly electric tint).
    belly_glow: Option<([f32; 3], f32)>,
    /// Tall dramatic thunderhead silhouette.
    towering: bool,
    /// Slight translucency on wisps.
    edge_soft: f32,
}

/// Multi-puff spherical heightfield: returns positive thickness inside the cloud.
fn cloud_height(u: f32, v: f32, seed: u32, towering: bool) -> f32 {
    // Normalized coordinates roughly in u: [-1, 1], v: [-0.8, 0.8].
    // Base cumulus puffs arranged like a real billowing cauliflower cloud.
    let puffs: &[(f32, f32, f32, f32)] = if towering {
        &[
            (-0.52, 0.14, 0.36, 0.72),
            (-0.24, 0.08, 0.44, 0.90),
            (0.06, -0.18, 0.48, 1.00),
            (0.34, 0.04, 0.41, 0.84),
            (0.56, 0.18, 0.30, 0.65),
            (-0.14, -0.26, 0.36, 0.88),
            (0.22, -0.32, 0.34, 0.86),
            (0.00, 0.22, 0.56, 0.74),
        ]
    } else {
        &[
            (-0.54, 0.16, 0.33, 0.68),
            (-0.27, -0.05, 0.43, 0.90),
            (0.02, -0.22, 0.48, 1.00),
            (0.31, 0.03, 0.39, 0.82),
            (0.54, 0.18, 0.30, 0.64),
            (-0.10, -0.10, 0.40, 0.92),
            (0.20, -0.13, 0.35, 0.84),
            (-0.02, 0.22, 0.58, 0.68),
        ]
    };

    // Warp coordinates gently with low-frequency fBm so silhouette has organic cauliflower lobes.
    let n_lo = fbm(u * 2.6 + 4.1, v * 2.6 - 2.3, seed) - 0.5;
    let n_hi = fbm(u * 5.8 - 1.7, v * 5.8 + 5.2, seed.wrapping_add(77)) - 0.5;
    let uw = u + n_lo * 0.14 + n_hi * 0.055;
    let vw = v + n_lo * 0.11 + n_hi * 0.045;

    let mut d = 0.0f32;
    for &(px, py, pr, ph) in puffs {
        let dx = (uw - px) / pr;
        let dy = (vw - py) / (pr * 0.88);
        let r2 = dx * dx + dy * dy;
        if r2 < 1.0 {
            let dome = (1.0 - r2).sqrt() * ph;
            // Smooth max blending for plush joined cumulus billows.
            let k = 0.18;
            let h_diff = (d - dome).abs();
            let s = (k - h_diff).max(0.0) / k;
            d = d.max(dome) + s * s * k * 0.25;
        }
    }

    // Softly flatten the cloud underside (lifting condensation level).
    let flat_y = if towering { 0.40 } else { 0.36 };
    let base_cut = smoothstep(flat_y + 0.12, flat_y - 0.16, vw + n_lo * 0.07);
    // Add crisp internal billowing bump detail.
    let billow = fbm(uw * 4.4 + 9.0, vw * 4.4 + 3.0, seed.wrapping_add(313));
    (d * base_cut + (billow - 0.5) * 0.14 * d.clamp(0.0, 1.0)).max(0.0)
}

fn build_cloud(t: CloudTheme) -> CachedSprite {
    let (w, h) = (t.w, t.h);
    let mut field = vec![0.0f32; (w * h) as usize];
    let inv_w = 1.0 / (w as f32 - 1.0);
    let inv_h = 1.0 / (h as f32 - 1.0);
    let aspect = w as f32 / h as f32;

    for y in 0..h {
        let v = (y as f32 * inv_h * 2.0 - 1.0) * 0.86;
        let row = (y * w) as usize;
        for x in 0..w {
            let u = (x as f32 * inv_w * 2.0 - 1.0) * (0.94 * (aspect / 1.36));
            field[row + x as usize] = cloud_height(u, v, t.seed, t.towering);
        }
    }

    let [lx, ly, lz] = t.light;
    let l_len = (lx * lx + ly * ly + lz * lz).sqrt().max(1e-4);
    let (lx, ly, lz) = (lx / l_len, ly / l_len, lz / l_len);

    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let v = (y as f32 * inv_h * 2.0 - 1.0) * 0.86;
        let y0 = y.saturating_sub(2) as usize;
        let y1 = (y + 2).min(h - 1) as usize;
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let d = field[idx];
            if d <= 0.01 {
                continue;
            }
            let x0 = x.saturating_sub(2) as usize;
            let x1 = (x + 2).min(w - 1) as usize;

            // Surface normal from smoothed heightfield gradient.
            let gx = (field[y as usize * w as usize + x1] - field[y as usize * w as usize + x0]) * 6.4;
            let gy = (field[y1 * w as usize + x as usize] - field[y0 * w as usize + x as usize]) * 6.4;
            let nx = -gx;
            let ny = -gy;
            let nz = 1.0f32;
            let n_len = (nx * nx + ny * ny + nz * nz).sqrt();
            let (nx, ny, nz) = (nx / n_len, ny / n_len, nz / n_len);

            // Soft wrap-diffuse lighting so cumulus billows feel plush & translucent.
            let ndl = (nx * lx + ny * ly + nz * lz).clamp(-1.0, 1.0);
            let wrap = ((ndl + 0.55) / 1.55).clamp(0.0, 1.0);
            // Vertical ambient sky-to-ground gradient (bright crests, shadowed flat base).
            let vert = smoothstep(0.42, -0.34, v);
            // Self-shadow thickness cue: bright thin backlit wisps (subsurface feel).
            let rim = (1.0 - d.clamp(0.0, 1.0)).powf(1.8) * 0.22;
            // Subtle micro-puff shading variation.
            let detail = fbm(x as f32 * 0.065, y as f32 * 0.065, t.seed.wrapping_add(991));

            let light_fac = (wrap * 0.62 + vert * 0.42 + rim + (detail - 0.5) * 0.16).clamp(0.0, 1.0);
            let mut col = if light_fac < 0.48 {
                lerp3(t.shadow, t.mid, light_fac / 0.48)
            } else {
                lerp3(t.mid, t.lit, (light_fac - 0.48) / 0.52)
            };

            // Highlight upper backlit ridges slightly.
            let crest = smoothstep(0.66, 0.98, light_fac) * smoothstep(0.15, -0.25, v);
            col = lerp3(col, t.lit, crest * 0.45);

            // Optional internal electric glow inside the storm cloud belly.
            if let Some((gcol, strength)) = t.belly_glow {
                let u = (x as f32 * inv_w * 2.0 - 1.0) * (0.94 * (aspect / 1.36));
                let gdist = ((u * 1.4).powi(2) + ((v - 0.22) * 2.2).powi(2)).sqrt();
                let gf = (1.0 - gdist).clamp(0.0, 1.0).powf(2.0) * strength;
                col = lerp3(col, gcol, gf);
            }

            let alpha = smoothstep(0.015, t.edge_soft, d);
            let o = idx * 4;
            rgba[o] = to_u8(col[0]);
            rgba[o + 1] = to_u8(col[1]);
            rgba[o + 2] = to_u8(col[2]);
            rgba[o + 3] = to_u8(alpha);
        }
    }
    rgba_to_bgra(w, h, &rgba)
}

fn build_sun() -> CachedSprite {
    let s = 160u32;
    let mut rgba = vec![0u8; (s * s * 4) as usize];
    let c = (s as f32 - 1.0) * 0.5;
    let disc_r = s as f32 * 0.27;
    for y in 0..s {
        for x in 0..s {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let dist = (dx * dx + dy * dy).sqrt();
            let norm = dist / (s as f32 * 0.5);

            // Wide golden feathered corona glow.
            let corona = (1.0 - (norm / 0.98)).max(0.0).powf(2.5) * 0.62;
            let inner_halo = (1.0 - (norm / 0.72)).max(0.0).powf(2.0) * 0.45;
            // Crisp anti-aliased glowing sun disc.
            let disc = smoothstep(disc_r + 1.8, disc_r - 1.5, dist);

            // Hot white-gold center tapering to rich warm amber edge.
            let r_frac = (dist / disc_r).clamp(0.0, 1.0);
            let core_rgb = lerp3([1.0, 0.99, 0.91], [1.0, 0.87, 0.36], r_frac.powf(1.5));
            let glow_rgb = lerp3([1.0, 0.86, 0.38], [0.98, 0.72, 0.16], norm.clamp(0.0, 1.0));

            let ga = (corona + inner_halo).clamp(0.0, 1.0);
            let a = (disc + ga * (1.0 - disc)).clamp(0.0, 1.0);
            let col = if a > 0.001 {
                lerp3(glow_rgb, core_rgb, disc)
            } else {
                [0.0, 0.0, 0.0]
            };
            let o = ((y * s + x) * 4) as usize;
            rgba[o] = to_u8(col[0]);
            rgba[o + 1] = to_u8(col[1]);
            rgba[o + 2] = to_u8(col[2]);
            rgba[o + 3] = to_u8(a);
        }
    }
    rgba_to_bgra(s, s, &rgba)
}

fn build_moon(dark_theme: bool) -> CachedSprite {
    let s = 160u32;
    let mut rgba = vec![0u8; (s * s * 4) as usize];
    let c = (s as f32 - 1.0) * 0.5;
    let r_out = s as f32 * 0.31;
    // Crescent subtraction circle offset toward upper-left.
    let cx2 = c - r_out * 0.42;
    let cy2 = c - r_out * 0.24;
    let r_in = r_out * 0.82;

    let (lit_hi, lit_lo, halo_col, maria_col) = if dark_theme {
        ([0.97, 0.98, 1.0], [0.76, 0.82, 0.93], [0.68, 0.78, 0.98], [0.60, 0.66, 0.78])
    } else {
        ([0.38, 0.36, 0.88], [0.24, 0.20, 0.68], [0.39, 0.40, 0.95], [0.18, 0.16, 0.55])
    };

    for y in 0..s {
        for x in 0..s {
            let dx = x as f32 - c;
            let dy = y as f32 - c;
            let dist = (dx * dx + dy * dy).sqrt();
            let dx2 = x as f32 - cx2;
            let dy2 = y as f32 - cy2;
            let dist2 = (dx2 * dx2 + dy2 * dy2).sqrt();

            let outer_a = smoothstep(r_out + 1.4, r_out - 1.2, dist);
            let cut = smoothstep(r_in - 1.2, r_in + 1.4, dist2);
            let body = outer_a * cut;

            // Gentle soft lunar halo around the outer silhouette.
            let halo_norm = (dist / (s as f32 * 0.49)).clamp(0.0, 1.0);
            let halo = (1.0 - halo_norm).powf(2.4) * if dark_theme { 0.36 } else { 0.22 };

            let mut col = halo_col;
            if body > 0.002 {
                // Spherical shading + subtle realistic maria/craters texture.
                let nx = (dx / r_out).clamp(-1.0, 1.0);
                let ny = (dy / r_out).clamp(-1.0, 1.0);
                let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
                let shade = (nx * 0.35 - ny * 0.25 + nz * 0.85).clamp(0.0, 1.0);
                let maria = fbm(dx * 0.065 + 3.1, dy * 0.065 - 1.4, 711);
                let craters = smoothstep(0.46, 0.68, maria);
                let base = lerp3(lit_lo, lit_hi, shade);
                let textured = lerp3(base, maria_col, craters * 0.36);
                col = lerp3(halo_col, textured, body.min(1.0));
            }
            let a = (body + halo * (1.0 - body)).clamp(0.0, 1.0);
            let o = ((y * s + x) * 4) as usize;
            rgba[o] = to_u8(col[0]);
            rgba[o + 1] = to_u8(col[1]);
            rgba[o + 2] = to_u8(col[2]);
            rgba[o + 3] = to_u8(a);
        }
    }
    rgba_to_bgra(s, s, &rgba)
}

fn build_sprite(kind: SpriteKind) -> CachedSprite {
    match kind {
        SpriteKind::CloudSunlit => build_cloud(CloudTheme {
            w: 240,
            h: 176,
            seed: 17,
            light: [0.42, -0.78, 0.46],
            lit: [1.0, 0.995, 0.985],
            mid: [0.89, 0.93, 0.97],
            shadow: [0.64, 0.74, 0.86],
            belly_glow: None,
            towering: false,
            edge_soft: 0.24,
        }),
        SpriteKind::CloudOvercast => build_cloud(CloudTheme {
            w: 240,
            h: 176,
            seed: 43,
            light: [-0.30, -0.82, 0.48],
            lit: [0.96, 0.975, 0.995],
            mid: [0.81, 0.85, 0.90],
            shadow: [0.56, 0.62, 0.71],
            belly_glow: None,
            towering: false,
            edge_soft: 0.24,
        }),
        SpriteKind::CloudDarkBack => build_cloud(CloudTheme {
            w: 184,
            h: 136,
            seed: 89,
            light: [-0.25, -0.78, 0.56],
            lit: [0.74, 0.78, 0.83],
            mid: [0.52, 0.56, 0.62],
            shadow: [0.32, 0.36, 0.42],
            belly_glow: None,
            towering: false,
            edge_soft: 0.28,
        }),
        SpriteKind::CloudRain => build_cloud(CloudTheme {
            w: 240,
            h: 176,
            seed: 127,
            light: [0.22, -0.84, 0.48],
            lit: [0.79, 0.83, 0.88],
            mid: [0.55, 0.61, 0.68],
            shadow: [0.34, 0.40, 0.48],
            belly_glow: None,
            towering: true,
            edge_soft: 0.25,
        }),
        SpriteKind::CloudStorm => build_cloud(CloudTheme {
            w: 256,
            h: 188,
            seed: 211,
            light: [0.26, -0.85, 0.44],
            lit: [0.64, 0.69, 0.78],
            mid: [0.37, 0.42, 0.51],
            shadow: [0.19, 0.23, 0.31],
            belly_glow: Some(([0.62, 0.70, 0.98], 0.56)),
            towering: true,
            edge_soft: 0.24,
        }),
        SpriteKind::CloudSnow => build_cloud(CloudTheme {
            w: 240,
            h: 176,
            seed: 59,
            light: [-0.24, -0.82, 0.52],
            lit: [1.0, 1.0, 1.0],
            mid: [0.89, 0.93, 0.98],
            shadow: [0.67, 0.75, 0.86],
            belly_glow: None,
            towering: false,
            edge_soft: 0.24,
        }),
        SpriteKind::CloudNight => build_cloud(CloudTheme {
            w: 240,
            h: 176,
            seed: 73,
            light: [0.54, -0.70, 0.47],
            lit: [0.80, 0.83, 0.95],
            mid: [0.55, 0.59, 0.76],
            shadow: [0.30, 0.34, 0.52],
            belly_glow: None,
            towering: false,
            edge_soft: 0.26,
        }),
        SpriteKind::Sun => build_sun(),
        SpriteKind::MoonDark => build_moon(true),
        SpriteKind::MoonLight => build_moon(false),
    }
}

// ---------------------------------------------------------------------------
// Crisp D2D live atmospheric overlay primitives
// ---------------------------------------------------------------------------

fn draw_rain_streaks(p: &mut Painter, origin: Rect, phase: f32, count: usize, dark: bool, storm: bool) {
    let base_col = if dark { rgb(0xE2F0FF) } else { rgb(0x334155) };
    let w = origin.w;
    let fall_span = origin.h * 0.35;
    let start_y = origin.y + origin.h * 0.54;
    let left_pad = origin.x + w * 0.14;
    let span_x = w * 0.74;

    p.clip(rect(origin.x - 16.0, start_y - 2.0, origin.w + 26.0, origin.h * 0.45));
    for i in 0..count {
        let fi = i as f32;
        let lane = ((i * 37 + 13) % 100) as f32 / 100.0;
        let speed = 1.65 + (i % 5) as f32 * 0.22 + if storm { 0.35 } else { 0.0 };
        let prog = if phase == 0.0 {
            ((i * 53 + 7) % 100) as f32 / 100.0
        } else {
            (phase * speed + fi * 0.173).fract()
        };
        let len = (origin.h * (0.095 + (i % 4) as f32 * 0.025)).max(6.0);
        let dx = -len * 0.27;
        let x0 = left_pad + lane * span_x - prog * fall_span * 0.24;
        let y0 = start_y + prog * fall_span;
        let fade = (prog * 3.0).min(1.0) * (1.0 - (prog - 0.65).max(0.0) / 0.35).clamp(0.0, 1.0);
        let alpha = (if dark { 0.36 + (i % 3) as f32 * 0.16 } else { 0.28 + (i % 3) as f32 * 0.14 })
            * if phase == 0.0 { 0.85 } else { fade.max(0.20) };
        let sw = if i % 4 == 0 { 1.25 } else { 0.9 };
        p.line((x0, y0), (x0 + dx, y0 + len), sw, base_col.alpha(alpha));
    }
    p.unclip();
}

fn draw_snow_flakes(p: &Painter, origin: Rect, phase: f32, count: usize, dark: bool) {
    let flake_col = if dark { rgb(0xF8FAFC) } else { rgb(0x64748B) };
    let start_y = origin.y + origin.h * 0.56;
    let fall_span = origin.h * 0.38;
    let left_pad = origin.x + origin.w * 0.10;
    let span_x = origin.w * 0.80;

    for i in 0..count {
        let fi = i as f32;
        let lane = ((i * 43 + 19) % 100) as f32 / 100.0;
        let speed = 0.28 + (i % 4) as f32 * 0.07;
        let prog = if phase == 0.0 {
            ((i * 61 + 11) % 100) as f32 / 100.0
        } else {
            (phase * speed + fi * 0.23).fract()
        };
        let sway = if phase == 0.0 {
            0.0
        } else {
            (phase * (1.2 + (i % 3) as f32 * 0.4) + fi * 1.3).sin() * 4.5
        };
        let fx = left_pad + lane * span_x + sway;
        let fy = start_y + prog * fall_span;
        let radius = if i % 5 == 0 {
            2.3
        } else if i % 3 == 0 {
            1.65
        } else {
            1.15
        };
        let fade = (1.0 - (prog - 0.72).max(0.0) / 0.28).clamp(0.0, 1.0);
        let alpha = (if dark { 0.55 + (i % 3) as f32 * 0.16 } else { 0.42 + (i % 3) as f32 * 0.14 })
            * if phase == 0.0 { 1.0 } else { fade.max(0.15) };
        p.circle(fx, fy, radius, flake_col.alpha(alpha));
    }
}

fn draw_polyline_glow(p: &Painter, pts: &[(f32, f32)], intensity: f32, dark: bool) {
    let halo = if dark { rgb(0x93C5FD) } else { rgb(0x6366F1) };
    let mid = if dark { rgb(0xDBEAFE) } else { rgb(0x4F46E5) };
    let core = if dark { rgb(0xFFFFFF) } else { rgb(0xEEF2FF) };
    for seg in pts.windows(2) {
        p.line(seg[0], seg[1], 4.8, halo.alpha(0.28 * intensity));
    }
    for seg in pts.windows(2) {
        p.line(seg[0], seg[1], 2.2, mid.alpha(0.68 * intensity));
    }
    for seg in pts.windows(2) {
        p.line(seg[0], seg[1], 1.15, core.alpha(0.98 * intensity));
    }
}

fn draw_branching_lightning(p: &Painter, origin: Rect, phase: f32, dark: bool) {
    // Organic periodic strike rhythm; stays brightly visible on static frame (`phase == 0.0`).
    let intensity = if phase == 0.0 {
        1.0
    } else {
        let m = (phase * 0.68).fract();
        if m < 0.08 {
            1.0
        } else if m < 0.14 {
            0.35
        } else if m < 0.21 {
            0.92
        } else if m < 0.36 {
            (0.92 * (1.0 - (m - 0.21) / 0.15)).max(0.22)
        } else {
            0.42
        }
    };

    let bx = origin.cx() + origin.w * 0.03;
    let by = origin.y + origin.h * 0.54;
    let h = origin.h * 0.42;
    let w = origin.w * 0.24;

    // Main jagged trunk.
    let trunk = [
        (bx, by),
        (bx - w * 0.22, by + h * 0.22),
        (bx + w * 0.08, by + h * 0.36),
        (bx - w * 0.14, by + h * 0.62),
        (bx + w * 0.04, by + h * 0.78),
        (bx - w * 0.06, by + h * 1.00),
    ];
    // Secondary forks mirroring Reference Image 3.
    let fork_left = [
        trunk[2],
        (bx - w * 0.26, by + h * 0.52),
        (bx - w * 0.42, by + h * 0.70),
    ];
    let fork_right = [
        trunk[2],
        (bx + w * 0.28, by + h * 0.54),
        (bx + w * 0.38, by + h * 0.72),
    ];
    let fork_low = [
        trunk[3],
        (bx + w * 0.16, by + h * 0.79),
        (bx + w * 0.24, by + h * 0.90),
    ];

    draw_polyline_glow(p, &trunk, intensity, dark);
    draw_polyline_glow(p, &fork_left, intensity * 0.72, dark);
    draw_polyline_glow(p, &fork_right, intensity * 0.68, dark);
    draw_polyline_glow(p, &fork_low, intensity * 0.55, dark);
}

// ---------------------------------------------------------------------------
// Public drawing entry points
// ---------------------------------------------------------------------------

/// Hero volumetric weather artwork (`148×116 DIP` Weather card or `74×58 DIP` Home strip).
pub fn draw_weather_art_themed(p: &mut Painter, r: Rect, sky: Sky, day: bool, phase: f32, dark: bool) {
    use Sky::*;
    let compact = r.h < 68.0;
    let drift_f = (phase * 0.65).sin() * (r.w * 0.022);
    let drift_b = (phase * 0.48 + 1.2).sin() * (r.w * 0.030);
    let bob = (phase * 0.85).sin() * (r.h * 0.015);

    match sky {
        Clear if day => {
            let sun = sprite(SpriteKind::Sun);
            let side = r.h * 0.96;
            p.image_fit(&sun, r.center(side, side).offset(0.0, bob * 0.6), 1.0);
        }
        Clear => {
            let moon = sprite(if dark { SpriteKind::MoonDark } else { SpriteKind::MoonLight });
            let side = r.h * 0.90;
            p.image_fit(&moon, r.center(side, side).offset(0.0, bob), 1.0);
        }
        Partly if day => {
            let sun = sprite(SpriteKind::Sun);
            let sun_s = r.h * 0.68;
            let sun_r = rect(r.right() - sun_s * 1.06 + drift_b * 0.4, r.y - sun_s * 0.08 + bob * 0.5, sun_s, sun_s);
            p.image_fit(&sun, sun_r, 1.0);

            let cloud = sprite(SpriteKind::CloudSunlit);
            let cw = r.w * 0.86;
            let ch = cw * (176.0 / 240.0);
            let cr = rect(r.x + drift_f, r.bottom() - ch * 0.92, cw, ch);
            p.image_fit(&cloud, cr, 1.0);
        }
        Partly => {
            let moon = sprite(if dark { SpriteKind::MoonDark } else { SpriteKind::MoonLight });
            let ms = r.h * 0.64;
            let mr = rect(r.right() - ms * 1.04 + drift_b * 0.3, r.y - ms * 0.02 + bob * 0.7, ms, ms);
            p.image_fit(&moon, mr, 1.0);

            let cloud = sprite(SpriteKind::CloudNight);
            let cw = r.w * 0.84;
            let ch = cw * (176.0 / 240.0);
            let cr = rect(r.x + drift_f, r.bottom() - ch * 0.90, cw, ch);
            p.image_fit(&cloud, cr, 1.0);
        }
        Cloudy | Fog => {
            let back = sprite(SpriteKind::CloudDarkBack);
            let bw = r.w * 0.58;
            let bh = bw * (136.0 / 184.0);
            p.image_fit(&back, rect(r.right() - bw * 0.94 + drift_b, r.y + r.h * 0.02, bw, bh), 0.92);

            let front = sprite(SpriteKind::CloudOvercast);
            let fw = r.w * 0.86;
            let fh = fw * (176.0 / 240.0);
            p.image_fit(&front, rect(r.x + drift_f, r.bottom() - fh * 0.92, fw, fh), 1.0);
        }
        Rain => {
            let back = sprite(SpriteKind::CloudDarkBack);
            let bw = r.w * 0.52;
            let bh = bw * (136.0 / 184.0);
            p.image_fit(&back, rect(r.right() - bw * 0.92 + drift_b, r.y, bw, bh), 0.75);

            let cloud = sprite(SpriteKind::CloudRain);
            let cw = r.w * 0.88;
            let ch = cw * (176.0 / 240.0);
            let cloud_r = rect(r.x + (r.w - cw) * 0.42 + drift_f, r.y - r.h * 0.04, cw, ch);
            p.image_fit(&cloud, cloud_r, 1.0);
            draw_rain_streaks(p, r, phase, if compact { 12 } else { 26 }, dark, false);
        }
        Storm => {
            let cloud = sprite(SpriteKind::CloudStorm);
            let cw = r.w * 0.92;
            let ch = cw * (188.0 / 256.0);
            let cloud_r = rect(r.x + (r.w - cw) * 0.45 + drift_f * 0.7, r.y - r.h * 0.08, cw, ch);
            p.image_fit(&cloud, cloud_r, 1.0);
            draw_rain_streaks(p, r, phase, if compact { 10 } else { 24 }, dark, true);
            draw_branching_lightning(p, r, phase, dark);
        }
        Snow => {
            let cloud = sprite(SpriteKind::CloudSnow);
            let cw = r.w * 0.88;
            let ch = cw * (176.0 / 240.0);
            let cloud_r = rect(r.x + (r.w - cw) * 0.48 + drift_f, r.y - r.h * 0.04, cw, ch);
            p.image_fit(&cloud, cloud_r, 1.0);
            draw_snow_flakes(p, r, phase, if compact { 12 } else { 26 }, dark);
        }
    }
}

/// Crisp miniature weather illustration for the 4-day forecast row (`~42×34 DIP`).
pub fn draw_mini_weather_art(p: &Painter, r: Rect, sky: Sky, day: bool, phase: f32, dark: bool) {
    use Sky::*;
    match sky {
        Clear if day => {
            let s = r.h * 0.88;
            p.image_fit(&sprite(SpriteKind::Sun), r.center(s, s), 1.0);
        }
        Clear => {
            let s = r.h * 0.84;
            p.image_fit(&sprite(if dark { SpriteKind::MoonDark } else { SpriteKind::MoonLight }), r.center(s, s), 1.0);
        }
        Partly if day => {
            let ss = r.h * 0.56;
            p.image_fit(&sprite(SpriteKind::Sun), rect(r.right() - ss * 1.12, r.y - 1.0, ss, ss), 1.0);
            let cw = r.w * 0.82;
            let ch = cw * (176.0 / 240.0);
            p.image_fit(&sprite(SpriteKind::CloudSunlit), rect(r.x + 1.0, r.bottom() - ch * 0.94, cw, ch), 1.0);
        }
        Partly => {
            let ms = r.h * 0.54;
            p.image_fit(&sprite(if dark { SpriteKind::MoonDark } else { SpriteKind::MoonLight }), rect(r.right() - ms * 1.08, r.y, ms, ms), 1.0);
            let cw = r.w * 0.80;
            let ch = cw * (176.0 / 240.0);
            p.image_fit(&sprite(SpriteKind::CloudNight), rect(r.x + 1.0, r.bottom() - ch * 0.94, cw, ch), 1.0);
        }
        Cloudy | Fog => {
            let bw = r.w * 0.58;
            let bh = bw * (136.0 / 184.0);
            p.image_fit(&sprite(SpriteKind::CloudDarkBack), rect(r.right() - bw * 0.92, r.y + 1.0, bw, bh), 0.90);
            let fw = r.w * 0.84;
            let fh = fw * (176.0 / 240.0);
            p.image_fit(&sprite(SpriteKind::CloudOvercast), rect(r.x + 1.0, r.bottom() - fh * 0.90, fw, fh), 1.0);
        }
        Rain => {
            let cw = r.w * 0.84;
            let ch = cw * (176.0 / 240.0);
            p.image_fit(&sprite(SpriteKind::CloudRain), rect(r.cx() - cw * 0.5, r.y - 2.0, cw, ch), 1.0);
            let col = (if dark { rgb(0xBAE6FD) } else { rgb(0x334155) }).alpha(0.82);
            for i in 0..4 {
                let x = r.cx() - 9.0 + i as f32 * 5.8;
                let y = r.y + r.h * 0.68 + ((phase * 1.4 + i as f32 * 0.3).fract() * 2.5);
                p.line((x, y), (x - 1.8, y + 5.2), 1.1, col);
            }
        }
        Snow => {
            let cw = r.w * 0.84;
            let ch = cw * (176.0 / 240.0);
            p.image_fit(&sprite(SpriteKind::CloudSnow), rect(r.cx() - cw * 0.5, r.y - 2.0, cw, ch), 1.0);
            let col = (if dark { rgb(0xFFFFFF) } else { rgb(0x64748B) }).alpha(0.92);
            for (i, dx) in [-7.5f32, 0.0, 7.5].into_iter().enumerate() {
                let y = r.y + r.h * 0.78 + ((phase * 0.6 + i as f32 * 0.35).fract() * 2.0);
                p.circle(r.cx() + dx, y, 1.55, col);
            }
        }
        Storm => {
            let cw = r.w * 0.86;
            let ch = cw * (188.0 / 256.0);
            p.image_fit(&sprite(SpriteKind::CloudStorm), rect(r.cx() - cw * 0.5, r.y - 3.0, cw, ch), 1.0);
            let bolt = [
                (r.cx() + 1.0, r.y + r.h * 0.58),
                (r.cx() - 2.5, r.y + r.h * 0.74),
                (r.cx() + 1.5, r.y + r.h * 0.74),
                (r.cx() - 1.5, r.y + r.h * 0.96),
            ];
            draw_polyline_glow(p, &bolt, 0.95, dark);
        }
    }
}

/// Rich atmospheric sky backdrop matching Reference Image 3 (dark obsidian & light porcelain modes).
#[allow(clippy::too_many_arguments)]
pub fn sky_backdrop_themed(
    p: &mut Painter,
    r: Rect,
    rad: f32,
    sky: Sky,
    day: bool,
    dark: bool,
    base: Color,
    phase: f32,
) {
    use Sky::*;
    let (top_tint, mid_tint) = if dark {
        match (sky, day) {
            (Clear, true) => (rgb(0x1B4F8F), rgb(0x15273D)),
            (Clear, false) => (rgb(0x0B132B), rgb(0x131B30)),
            (Partly, true) => (rgb(0x1D508E), rgb(0x1B2B40)),
            (Partly, false) => (rgb(0x091026), rgb(0x141A2C)),
            (Cloudy | Fog, _) => (rgb(0x36404E), rgb(0x1E2530)),
            (Rain, _) => (rgb(0x2B3B4E), rgb(0x18212C)),
            (Snow, _) => (rgb(0x304560), rgb(0x1B2736)),
            (Storm, _) => (rgb(0x25354E), rgb(0x172132)),
        }
    } else {
        match (sky, day) {
            (Clear, true) => (rgb(0xBAE6FD), rgb(0xE0F2FE)),
            (Clear, false) => (rgb(0xC7D2FE), rgb(0xE0E7FF)),
            (Partly, true) => (rgb(0xBAE6FD), rgb(0xE8F4FD)),
            (Partly, false) => (rgb(0xCBD5E1), rgb(0xE2E8F0)),
            (Cloudy | Fog, _) => (rgb(0xD5DCE6), rgb(0xE9EEF4)),
            (Rain, _) => (rgb(0xC5D8EA), rgb(0xE0EAF4)),
            (Snow, _) => (rgb(0xDCEAF6), rgb(0xEEF4FA)),
            (Storm, _) => (rgb(0xCFC9EE), rgb(0xE6E4F7)),
        }
    };
    let bot = base.mix(mid_tint, if dark { 0.25 } else { 0.18 });
    p.fill_gradient(r, rad, &[(0.0, top_tint), (0.48, mid_tint), (1.0, bot)], false);

    if matches!(sky, Storm) && phase > 0.0 {
        let m = (phase * 0.68).fract();
        if m < 0.07 || (m > 0.14 && m < 0.20) {
            p.fill(r, rad, rgb(0xDBEAFE).alpha(if dark { 0.08 } else { 0.05 }));
        }
    }

    p.clip(r);
    match sky {
        Rain | Storm => {
            let streak = (if dark { rgb(0xE2F0FF) } else { rgb(0x334155) }).alpha(if dark { 0.085 } else { 0.07 });
            for i in 0..16 {
                let speed = 0.55 + (i % 4) as f32 * 0.12;
                let fx = (((i * 73) % 100) as f32 / 100.0 - phase * 0.10).rem_euclid(1.0);
                let fy = (((i * 41) % 100) as f32 / 100.0 + phase * speed).rem_euclid(1.0);
                let x = r.x + fx * r.w;
                let y = r.y + fy * r.h - 14.0;
                p.line((x, y), (x - 5.5, y + 20.0), 1.0, streak);
            }
        }
        Snow => {
            for i in 0..24 {
                let speed = 0.10 + (i % 3) as f32 * 0.04;
                let fx = (((i * 67 + 11) % 98) as f32 / 100.0 + (phase * 0.8 + i as f32).sin() * 0.025).clamp(0.0, 1.0);
                let fy = (((i * 37 + 5) % 96) as f32 / 100.0 + phase * speed).rem_euclid(1.0);
                let col = if dark { rgb(0xF8FAFC) } else { rgb(0x64748B) };
                let flake = col.alpha((if dark { 0.18 } else { 0.14 }) + (i % 3) as f32 * 0.09);
                p.circle(r.x + fx * r.w, r.y + fy * r.h, if i % 4 == 0 { 1.85 } else { 1.15 }, flake);
            }
        }
        Clear | Partly if !day => {
            let star_base = if dark { rgb(0xE2E8F0) } else { rgb(0x4F46E5) };
            for i in 0..22 {
                let fx = 0.04 + hash2(i, 13, 907) * 0.92;
                let fy = 0.04 + hash2(i, 41, 1511) * 0.52;
                let tw = if phase == 0.0 {
                    if dark { 0.28 + (i % 3) as f32 * 0.14 } else { 0.16 }
                } else {
                    let s = (phase * (1.1 + (i % 5) as f32 * 0.35) + i as f32 * 1.9).sin() * 0.5 + 0.5;
                    if dark { 0.14 + 0.44 * s } else { 0.08 + 0.24 * s }
                };
                p.circle(r.x + fx * r.w, r.y + fy * r.h, if i % 5 == 0 { 1.45 } else { 0.95 }, star_base.alpha(tw));
            }
        }
        _ => {}
    }
    p.unclip();
}

/// Temperature-mapped vertical forecast bar colors matching Reference Image 3:
/// - Freezing/cold (`hi <= 4°C`): icy sky-blue -> deep blue
/// - Mild (`5..=18°C`): mint-emerald -> aqua-cyan
/// - Warm (`19..=26°C`): warm lime-yellow -> mint
/// - Hot (`>= 27°C`): sunlit gold -> warm amber
pub fn forecast_bar_stops(lo_c: f32, hi_c: f32, dark: bool) -> [(f32, Color); 2] {
    if hi_c <= 4.0 {
        if dark {
            [(0.0, rgb(0x7DD3FC)), (1.0, rgb(0x2563EB))]
        } else {
            [(0.0, rgb(0x38BDF8)), (1.0, rgb(0x1D4ED8))]
        }
    } else if hi_c >= 27.0 {
        if dark {
            [(0.0, rgb(0xFACC15)), (1.0, rgb(0xF97316))]
        } else {
            [(0.0, rgb(0xEAB308)), (1.0, rgb(0xEA580C))]
        }
    } else if hi_c >= 19.0 && lo_c >= 8.0 {
        if dark {
            [(0.0, rgb(0xBEF264)), (1.0, rgb(0x34D399))]
        } else {
            [(0.0, rgb(0x84CC16)), (1.0, rgb(0x10B981))]
        }
    } else if dark {
        [(0.0, rgb(0x6EE7B7)), (1.0, rgb(0x38BDF8))]
    } else {
        [(0.0, rgb(0x10B981)), (1.0, rgb(0x0284C7))]
    }
}
