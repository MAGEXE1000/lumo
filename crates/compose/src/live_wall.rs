//! Flagship Studio & Zero-CPU DirectComposition GPU Live Wallpaper Engine.
//!
//! Provides 6 curated atmospheric studio-grade wallpapers (`WallScene`) that render cleanly as:
//! 1. **Inline Settings gallery cards** (`draw_wall_preview`) with rounded corners and animated phase,
//! 2. **Full-resolution static wallpapers** (`render_wall_rgba`) with Interleaved Gradient Noise
//!    blue-noise dithering so dark gradients have zero 8-bit banding, and
//! 3. **60–120Hz DirectComposition GPU live wallpapers** (`LiveWallpaper`) backed by 5 compact
//!    layered D2D surfaces (`~1.63 MB` total RAM, well below `< 2.5 MB`) driven exclusively by
//!    looping compositor keyframes (`0% CPU`, and `0% GPU/CPU` when `.set_paused(true)` is called).
use crate::gfx::{Gfx, Layer};
use crate::glass::span;
use crate::painter::{Bitmap, Painter};
use lumo_shapes::color::{rgb, Color};
use lumo_shapes::Rect;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;
use std::time::Duration;
use windows::core::*;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

/// The 6 flagship studio wallpapers available as both static dithered art and GPU live scenes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WallScene {
    ObsidianSilk,
    NorthernAurora,
    AlpineTwilight,
    AmberHorizon,
    DeepCaustics,
    CelestialMesh,
}

impl WallScene {
    pub const ALL: &'static [WallScene] = &[
        WallScene::ObsidianSilk,
        WallScene::NorthernAurora,
        WallScene::AlpineTwilight,
        WallScene::AmberHorizon,
        WallScene::DeepCaustics,
        WallScene::CelestialMesh,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            WallScene::ObsidianSilk => "obsidian-silk",
            WallScene::NorthernAurora => "northern-aurora",
            WallScene::AlpineTwilight => "alpine-twilight",
            WallScene::AmberHorizon => "amber-horizon",
            WallScene::DeepCaustics => "deep-caustics",
            WallScene::CelestialMesh => "celestial-mesh",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            WallScene::ObsidianSilk => "Obsidian Silk",
            WallScene::NorthernAurora => "Northern Aurora",
            WallScene::AlpineTwilight => "Alpine Twilight",
            WallScene::AmberHorizon => "Amber Horizon",
            WallScene::DeepCaustics => "Deep Caustics",
            WallScene::CelestialMesh => "Celestial Mesh",
        }
    }

    pub const fn subtitle(self) -> &'static str {
        match self {
            WallScene::ObsidianSilk => "Velvet carbon waves",
            WallScene::NorthernAurora => "Emerald polar ribbons",
            WallScene::AlpineTwilight => "Glacial dusk ridges",
            WallScene::AmberHorizon => "Warm solar dusk",
            WallScene::DeepCaustics => "Abyssal light webs",
            WallScene::CelestialMesh => "Luminous nebula folds",
        }
    }

    pub const fn palette_stops(self) -> &'static [Color] {
        const OBSIDIAN: [Color; 4] = [rgb(0x06080e), rgb(0x162035), rgb(0x4f6894), rgb(0xaec6ec)];
        const AURORA: [Color; 4] = [rgb(0x040a16), rgb(0x0b3a4a), rgb(0x14e6a8), rgb(0x8d52f8)];
        const ALPINE: [Color; 4] = [rgb(0x0e1938), rgb(0x3f4e84), rgb(0xdc8b96), rgb(0xf7c39a)];
        const AMBER: [Color; 4] = [rgb(0x120912), rgb(0x4c1a28), rgb(0xe0582c), rgb(0xffd68a)];
        const CAUSTICS: [Color; 4] = [rgb(0x030d1b), rgb(0x072c48), rgb(0x1482a8), rgb(0x7ff5ff)];
        const CELESTIAL: [Color; 4] = [rgb(0x110b27), rgb(0x3a63ff), rgb(0xd44bff), rgb(0x6eeeff)];
        match self {
            WallScene::ObsidianSilk => &OBSIDIAN,
            WallScene::NorthernAurora => &AURORA,
            WallScene::AlpineTwilight => &ALPINE,
            WallScene::AmberHorizon => &AMBER,
            WallScene::DeepCaustics => &CAUSTICS,
            WallScene::CelestialMesh => &CELESTIAL,
        }
    }
}

#[inline]
fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp01((x - e0) / (e1 - e0));
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let k = clamp01(t);
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
    ]
}

#[inline]
fn add3(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}

#[inline]
fn screen3(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    let s = clamp01(k);
    [
        1.0 - (1.0 - a[0]) * (1.0 - b[0] * s),
        1.0 - (1.0 - a[1]) * (1.0 - b[1] * s),
        1.0 - (1.0 - a[2]) * (1.0 - b[2] * s),
    ]
}

/// Fast deterministic hash (`0..1`) for organic starlight & micro-detail.
#[inline]
fn hash2(x: u32, y: u32) -> f32 {
    let mut n = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00ff_ffff) as f32 / 16_777_216.0
}

/// Interleaved Gradient Noise (Jorge Jimenez) — blue-noise-like spatial distribution
/// that completely eliminates 8-bit color banding across dark silk & sky gradients.
#[inline]
fn ign(x: u32, y: u32) -> f32 {
    let v = 52.982_918 * ((x as f32 * 0.067_110_56 + y as f32 * 0.005_837_15).fract());
    v.fract() - 0.5
}

/// Smooth 2D value noise with cubic Hermite interpolation (fast, artifact-free).
#[inline]
fn vnoise(x: f32, y: f32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uy = fy * fy * (3.0 - 2.0 * fy);
    let h = |gx: i32, gy: i32| hash2(gx.wrapping_add(1024) as u32, gy.wrapping_add(2048) as u32);
    let a = h(ix, iy);
    let b = h(ix + 1, iy);
    let c = h(ix, iy + 1);
    let d = h(ix + 1, iy + 1);
    a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy
}

/// 3-octave smooth fBm for organic aurora folds, mist, and alpine ridgelines.
#[inline]
fn fbm3(x: f32, y: f32) -> f32 {
    let n1 = vnoise(x, y);
    let n2 = vnoise(x * 2.03 + 7.1, y * 2.03 + 11.4);
    let n3 = vnoise(x * 4.07 + 19.3, y * 4.07 + 3.7);
    n1 * 0.57 + n2 * 0.29 + n3 * 0.14
}

/// Ridged multifractal 1D mountain profile for dramatic, craggy alpine peaks (never wavy sine hills).
#[inline]
fn alpine_ridge(u: f32, seed: f32) -> f32 {
    let r1 = 1.0 - (vnoise(u * 2.6 + seed, seed * 0.43) * 2.0 - 1.0).abs();
    let r2 = 1.0 - (vnoise(u * 5.8 + seed * 1.9, seed * 1.17) * 2.0 - 1.0).abs();
    let r3 = 1.0 - (vnoise(u * 13.4 + seed * 3.1, seed * 2.09) * 2.0 - 1.0).abs();
    (r1 * r1) * 0.56 + (r2 * r2) * 0.30 + (r3 * r3) * 0.14
}

struct AlpineLayer {
    base_y: f32,
    amp: f32,
    seed: f32,
    peak_u: f32,
    peak_h: f32,
    body_c: [f32; 3],
    mist_c: [f32; 3],
}

struct LiveLayerMotion {
    idx: usize,
    drift_frac: (f32, f32),
    drift_s: f32,
    scale_range: (f32, f32),
    scale_s: f32,
    rot_deg: (f32, f32),
    rot_s: f32,
    op_range: (f32, f32),
    op_s: f32,
}

/// Soft radial atmospheric light pool centered at `(cx, cy)` with anisotropic radii `(rx, ry)`.
#[inline]
fn radial_glow(u: f32, v: f32, cx: f32, cy: f32, rx: f32, ry: f32) -> f32 {
    let dx = (u - cx) / rx;
    let dy = (v - cy) / ry;
    (-(dx * dx + dy * dy)).exp()
}

/// Evaluate one studio wallpaper pixel at normalized `(u, v)` in `0..1` and animation `phase`.
fn eval_scene(scene: WallScene, u: f32, v: f32, phase: f32) -> [f32; 3] {
    let ph = phase * TAU;
    match scene {
        WallScene::ObsidianSilk => {
            // Deep obsidian carbon-indigo gradient canvas.
            let mut col = mix3([0.022, 0.028, 0.048], [0.055, 0.074, 0.118], v * 0.78 + u * 0.22);
            // Subtle architectural sapphire light pool from upper-right & lower-left depth.
            let pool1 = radial_glow(u, v, 0.74 + 0.04 * ph.sin(), 0.26 + 0.03 * ph.cos(), 0.52, 0.42);
            let pool2 = radial_glow(u, v, 0.22 - 0.03 * ph.cos(), 0.80, 0.48, 0.36);
            col = add3(col, [0.08, 0.14, 0.28], pool1 * 0.65);
            col = add3(col, [0.04, 0.07, 0.16], pool2 * 0.55);

            // 3 sweeping sculpted satin silk ribbons curving across the frame.
            let w1 = 0.58 - 0.28 * u + 0.13 * (u * 3.6 + ph * 0.5 + 0.4).sin() + 0.045 * (u * 7.2 - ph * 0.3).cos();
            let d1 = v - w1;
            let body1 = smoothstep(-0.34, 0.02, d1) * (1.0 - smoothstep(0.0, 0.30, d1));
            let crest1 = (-(d1 * d1) / 0.0022).exp();
            let rim1 = (-(d1 + 0.008).powi(2) / 0.00028).exp();
            col = mix3(col, [0.10, 0.14, 0.23], body1 * 0.88);
            col = add3(col, [0.24, 0.34, 0.52], crest1 * 0.52);
            col = add3(col, [0.68, 0.80, 0.98], rim1 * 0.44 * (0.45 + 0.55 * (1.0 - (u - 0.62).abs())));

            let w2 = 0.74 - 0.20 * u + 0.10 * (u * 4.4 - ph * 0.4 + 2.1).sin();
            let d2 = v - w2;
            let body2 = smoothstep(-0.22, 0.01, d2) * (1.0 - smoothstep(0.0, 0.24, d2));
            let crest2 = (-(d2 * d2) / 0.0014).exp();
            let rim2 = (-(d2 + 0.005).powi(2) / 0.00018).exp();
            col = mix3(col, [0.06, 0.085, 0.145], body2 * 0.92);
            col = add3(col, [0.18, 0.26, 0.42], crest2 * 0.45);
            col = add3(col, [0.58, 0.72, 0.94], rim2 * 0.32);

            let w3 = 0.34 - 0.16 * u + 0.09 * (u * 3.1 + ph * 0.35 + 4.0).sin();
            let d3 = v - w3;
            let rim3 = (-(d3 * d3) / 0.0016).exp();
            col = add3(col, [0.20, 0.28, 0.45], rim3 * 0.26);

            // Soft edge vignette so desktop chrome floats effortlessly.
            let vig = 1.0 - 0.24 * ((u - 0.5).powi(2) + (v - 0.5).powi(2));
            [clamp01(col[0] * vig), clamp01(col[1] * vig), clamp01(col[2] * vig)]
        }
        WallScene::NorthernAurora => {
            // Deep Arctic polar midnight sky.
            let mut col = mix3([0.014, 0.032, 0.078], [0.032, 0.095, 0.155], smoothstep(0.0, 0.92, v));
            let warp = fbm3(u * 2.8 + ph * 0.18, v * 1.4 + 1.2);
            let curtain_y = 0.42 + 0.12 * (u * 4.2 + ph * 0.5).sin() + 0.09 * (warp - 0.5);
            let dist = v - curtain_y;

            // Vertical aurora ray striations rising upward from the bright lower curtain edge.
            let rays = 0.55 + 0.45 * (u * 24.0 + warp * 5.8 + ph * 0.7).sin() * (u * 11.0 - ph * 0.3).cos();
            let lower_edge = smoothstep(0.11, -0.02, dist) * (-(dist.min(0.0) * 3.2).powi(2) * 0.72).exp();
            let upper_plume = smoothstep(0.08, -0.34, dist) * (1.0 - smoothstep(-0.42, -0.06, dist)).max(0.25);
            let primary = clamp01(lower_edge * (0.68 + 0.42 * rays));

            // Luminous emerald -> cyan lower ribbon, violet-indigo upper crown.
            let ribbon_col = mix3([0.06, 0.92, 0.66], [0.12, 0.78, 0.94], smoothstep(0.22, 0.78, u));
            col = screen3(col, ribbon_col, primary * 0.86);
            let crown_mask = smoothstep(0.06, -0.32, dist) * (1.0 - smoothstep(-0.46, -0.10, dist)).max(0.35);
            col = screen3(col, [0.58, 0.30, 0.98], crown_mask * (0.48 + 0.42 * rays) * (0.35 + 0.65 * smoothstep(0.25, 0.88, u)));
            let _ = upper_plume;

            // Secondary distant aurora wave sweeping across upper-right.
            let c2 = 0.25 + 0.09 * (u * 3.4 - ph * 0.4 + 1.5).sin() + 0.06 * (warp - 0.5);
            let d2 = v - c2;
            let wave2 = (-(d2 * d2) / 0.0065).exp() * smoothstep(0.12, 0.85, u);
            col = screen3(col, [0.22, 0.86, 0.76], wave2 * 0.42 * (0.6 + 0.4 * rays));

            // Ambient emerald reflection glow low over the dark alpine silhouette.
            let ridge = 0.855
                - 0.055 * (u * 5.2 + 0.7).sin().abs()
                - 0.032 * fbm3(u * 6.5, 1.8)
                - 0.025 * (1.0 - (u - 0.22).abs() * 3.0).max(0.0);
            let mist = (-(v - ridge).powi(2) / 0.008).exp();
            col = add3(col, [0.06, 0.26, 0.30], mist * 0.38);
            let mountain = smoothstep(ridge - 0.004, ridge + 0.004, v);
            col = mix3(col, [0.014, 0.024, 0.044], mountain * 0.94);

            [clamp01(col[0]), clamp01(col[1]), clamp01(col[2])]
        }
        WallScene::AlpineTwilight => {
            // Serene twilight sky: deep cobalt zenith -> periwinkle -> rose-gold alpenglow horizon.
            let sky_mid = mix3([0.050, 0.092, 0.220], [0.245, 0.305, 0.515], smoothstep(0.0, 0.46, v));
            let mut col = mix3(sky_mid, [0.880, 0.560, 0.595], smoothstep(0.32, 0.62, v));
            col = mix3(col, [0.975, 0.785, 0.625], smoothstep(0.50, 0.68, v));
            // Soft solar-dusk atmospheric bloom right behind the center-left mountain pass.
            let sun = radial_glow(u, v, 0.36 + 0.03 * ph.sin(), 0.56, 0.38, 0.20);
            col = add3(col, [0.98, 0.74, 0.56], sun * 0.28);

            // Soft drifting high-altitude twilight cirrus veil.
            let cloud = fbm3(u * 4.5 + ph * 0.14, v * 8.0 + 0.4);
            let cirrus = smoothstep(0.52, 0.80, cloud) * smoothstep(0.08, 0.28, v) * (1.0 - smoothstep(0.38, 0.56, v));
            col = mix3(col, [0.96, 0.80, 0.84], cirrus * 0.26);

            // 4 dramatic overlapping atmospheric-perspective alpine mountain ranges with craggy peaks & valley mist!
            let layers = [
                AlpineLayer { base_y: 0.60, amp: 0.24, seed: 1.4, peak_u: 0.24, peak_h: 0.13, body_c: [0.30, 0.32, 0.52], mist_c: [0.88, 0.68, 0.74] },
                AlpineLayer { base_y: 0.69, amp: 0.22, seed: 4.7, peak_u: 0.74, peak_h: 0.14, body_c: [0.18, 0.22, 0.39], mist_c: [0.54, 0.48, 0.67] },
                AlpineLayer { base_y: 0.79, amp: 0.19, seed: 8.3, peak_u: 0.42, peak_h: 0.10, body_c: [0.10, 0.13, 0.26], mist_c: [0.28, 0.31, 0.49] },
                AlpineLayer { base_y: 0.89, amp: 0.15, seed: 12.6, peak_u: 0.86, peak_h: 0.08, body_c: [0.048, 0.068, 0.145], mist_c: [0.13, 0.17, 0.30] },
            ];
            for layer in layers {
                let crag = alpine_ridge(u, layer.seed);
                let summit = (1.0 - ((u - layer.peak_u).abs() / 0.22).min(1.0)).powf(1.45) * layer.peak_h;
                let ridge = layer.base_y - layer.amp * crag - summit;
                let m = smoothstep(ridge - 0.0028, ridge + 0.0028, v);
                if m > 0.001 {
                    let depth = clamp01((v - ridge) / 0.22);
                    // Subtle sunlit left-slope / shadowed right-slope facet shading.
                    let slope = alpine_ridge(u + 0.008, layer.seed) - crag;
                    let facet = clamp01(0.5 - slope * 9.0);
                    let rim = (-(v - ridge - 0.004).powi(2) / 0.00008).exp() * (0.40 + 0.60 * (1.0 - (u - 0.36).abs()));
                    let mut mcol = mix3(layer.body_c, layer.mist_c, smoothstep(0.45, 1.0, depth) * 0.42);
                    mcol = add3(mcol, [0.24, 0.18, 0.24], facet * (1.0 - depth) * 0.28);
                    mcol = add3(mcol, [0.99, 0.80, 0.72], rim * 0.32);
                    col = mix3(col, mcol, m);
                }
            }
            [clamp01(col[0]), clamp01(col[1]), clamp01(col[2])]
        }
        WallScene::AmberHorizon => {
            // Deep velvet espresso-plum sky into glowing molten terracotta & champagne sunset.
            let mut col = mix3([0.072, 0.036, 0.078], [0.240, 0.078, 0.145], smoothstep(0.0, 0.58, v));
            let sun = radial_glow(u, v, 0.54 + 0.04 * ph.sin(), 0.52 + 0.02 * ph.cos(), 0.54, 0.34);
            let core = radial_glow(u, v, 0.54 + 0.04 * ph.sin(), 0.50, 0.26, 0.16);
            col = add3(col, [0.88, 0.32, 0.16], sun * 0.85);
            col = add3(col, [1.00, 0.78, 0.42], core * 0.62);

            // Sweeping sculptural warm silk horizon folds.
            let f1 = 0.50 + 0.12 * (u * 3.2 - ph * 0.45 + 0.8).sin() + 0.04 * (u * 6.5).cos();
            let d1 = v - f1;
            let wave1 = smoothstep(-0.04, 0.08, d1) * (1.0 - smoothstep(0.08, 0.44, d1));
            let rim1 = (-(d1 * d1) / 0.0018).exp();
            col = mix3(col, [0.36, 0.12, 0.14], wave1 * 0.74);
            col = add3(col, [1.00, 0.62, 0.28], rim1 * 0.55);

            let f2 = 0.70 - 0.08 * u + 0.10 * (u * 3.8 + ph * 0.35 + 2.4).sin();
            let d2 = v - f2;
            let wave2 = smoothstep(-0.02, 0.06, d2);
            let rim2 = (-(d2 * d2) / 0.0012).exp();
            col = mix3(col, [0.13, 0.055, 0.088], wave2 * 0.86);
            col = add3(col, [0.96, 0.46, 0.24], rim2 * 0.46);

            let f3 = 0.86 + 0.06 * (u * 4.5 - ph * 0.25 + 4.1).sin();
            let d3 = v - f3;
            col = mix3(col, [0.065, 0.030, 0.055], smoothstep(-0.015, 0.04, d3) * 0.92);
            col = add3(col, [0.98, 0.72, 0.38], (-(d3 * d3) / 0.0008).exp() * 0.28);

            [clamp01(col[0]), clamp01(col[1]), clamp01(col[2])]
        }
        WallScene::DeepCaustics => {
            // Abyssal marine cathedral depth gradient.
            let mut col = mix3([0.042, 0.310, 0.455], [0.012, 0.052, 0.115], smoothstep(0.0, 0.94, v));
            let surface_glow = radial_glow(u, v, 0.48 + 0.05 * ph.sin(), 0.04, 0.62, 0.46);
            col = add3(col, [0.14, 0.68, 0.82], surface_glow * 0.62);

            // Diagonal volumetric underwater sunbeams piercing downward.
            let beam_coord = u * 7.8 - v * 2.4 + ph * 0.25;
            let rays = (0.5 + 0.5 * beam_coord.sin()).powf(3.2) * (0.55 + 0.45 * (beam_coord * 1.9 + 1.1).cos());
            let depth_fade = (1.0 - smoothstep(0.18, 0.95, v)) * (0.35 + 0.65 * (1.0 - (u - 0.5).abs()));
            col = screen3(col, [0.30, 0.88, 0.98], rays * depth_fade * 0.36);

            // Multi-scale organic caustic light web (primary cathedral network + crisp fine ripples).
            let sx = u * 10.5 + 0.55 * (v * 5.8 + ph * 0.4).sin();
            let sy = v * 7.6 + 0.55 * (u * 5.2 - ph * 0.35).cos();
            let c1 = (sx + sy * 0.85 + ph * 0.5).sin() * (sx * 0.72 - sy * 1.15 - ph * 0.3).cos();
            let c2 = (sx * 1.45 - sy * 0.65 - ph * 0.4).cos() * (sx * 0.55 + sy * 1.55 + ph * 0.6).sin();
            let c3 = (sx * 2.1 + sy * 1.3 + ph * 0.7).sin() * (sx * 1.6 - sy * 1.9 - ph * 0.5).cos();
            let web = (1.0 - (c1 + c2 * 0.85).abs().clamp(0.0, 1.0)).powf(6.0);
            let web_fine = (1.0 - (c2 * 0.7 + c3 * 0.7).abs().clamp(0.0, 1.0)).powf(7.5);
            let caustic_mask = (1.0 - smoothstep(0.24, 0.96, v)) * (0.38 + 0.62 * surface_glow);
            col = screen3(col, [0.18, 0.88, 0.96], web * caustic_mask * 0.62);
            col = screen3(col, [0.78, 0.99, 1.00], web_fine * caustic_mask * 0.52);

            [clamp01(col[0]), clamp01(col[1]), clamp01(col[2])]
        }
        WallScene::CelestialMesh => {
            // Apple-grade iridescent 3D folded mesh gradient over deep velvet cosmos.
            let mut col = mix3([0.036, 0.024, 0.098], [0.072, 0.036, 0.165], u * 0.5 + v * 0.5);

            // Domain-warped coordinates for sculptural organic mesh folds.
            let wx = u + 0.12 * (v * 3.8 + ph * 0.45).sin() + 0.05 * (u * 5.2 - ph * 0.3).cos();
            let wy = v + 0.11 * (u * 3.4 - ph * 0.40).cos() + 0.04 * (v * 6.0 + ph * 0.5).sin();

            let g_cobalt = radial_glow(wx, wy, 0.22, 0.36, 0.40, 0.36);
            let g_orchid = radial_glow(wx, wy, 0.74, 0.38, 0.38, 0.34);
            let g_coral = radial_glow(wx, wy, 0.56, 0.74, 0.38, 0.30);
            let g_cyan = radial_glow(wx, wy, 0.24, 0.72, 0.34, 0.28);

            col = screen3(col, [0.20, 0.38, 1.00], g_cobalt * 0.80);
            col = screen3(col, [0.84, 0.26, 1.00], g_orchid * 0.80);
            col = screen3(col, [0.98, 0.38, 0.64], g_coral * 0.56);
            col = screen3(col, [0.26, 0.88, 0.98], g_cyan * 0.52);

            // Sweeping iridescent silk fold crest across the middle.
            let fold = 0.56 - 0.18 * u + 0.14 * (u * 4.0 + ph * 0.45 + 0.6).sin();
            let df = v - fold;
            let ribbon = (-(df * df) / 0.0045).exp();
            let sheen = (-(df * df) / 0.00055).exp();
            let irid = mix3([0.42, 0.92, 1.00], [0.99, 0.68, 0.86], smoothstep(0.15, 0.85, u));
            col = screen3(col, irid, ribbon * 0.42);
            col = add3(col, [0.96, 0.94, 1.00], sheen * 0.26);

            // Deep cosmic corner framing so the central folded mesh glows with rich 3D depth.
            let vig = 1.0 - 0.36 * ((u - 0.5).powi(2) + (v - 0.5).powi(2));
            [clamp01(col[0] * vig), clamp01(col[1] * vig), clamp01(col[2] * vig)]
        }
    }
}

/// Optional subtle full-resolution starlight pinpoints for night scenes (`NorthernAurora`, `CelestialMesh`).
#[inline]
fn star_sparkle(scene: WallScene, x: u32, y: u32, w: u32, h: u32) -> f32 {
    if !matches!(scene, WallScene::NorthernAurora | WallScene::CelestialMesh) {
        return 0.0;
    }
    let v = y as f32 / h.max(1) as f32;
    let sky_limit = if scene == WallScene::NorthernAurora { 0.68 } else { 0.92 };
    if v > sky_limit {
        return 0.0;
    }
    // Quantize onto a ~3px grid on high-res so stars remain legible rather than sub-pixel dust.
    let step = (w / 480).max(1);
    let gx = x / step;
    let gy = y / step;
    let hval = hash2(gx.wrapping_mul(17) ^ 0x51a7, gy.wrapping_mul(31) ^ 0x9c3d);
    let thresh = if scene == WallScene::NorthernAurora { 0.9972 } else { 0.9980 };
    if hval <= thresh {
        return 0.0;
    }
    let intensity = ((hval - thresh) / (1.0 - thresh)).powf(1.4);
    let sky_fade = 1.0 - smoothstep(sky_limit * 0.65, sky_limit, v);
    intensity * sky_fade * 0.72
}

/// Convert linear-ish 0..1 RGB + blue-noise dither into crisp 8-bit sRGB channels.
#[inline]
fn dither_rgb8(rgb_f: [f32; 3], x: u32, y: u32, sparkle: f32) -> [u8; 3] {
    let d = ign(x, y) * (1.25 / 255.0);
    let q = |c: f32| (clamp01(c + sparkle + d) * 255.0).round() as u8;
    [q(rgb_f[0]), q(rgb_f[1]), q(rgb_f[2])]
}

/// Render a studio-grade wallpaper into straight RGBA bytes (`w * h * 4`) at full monitor
/// resolution with organic Interleaved Gradient Noise dithering so gradients never band.
pub fn render_wall_rgba(scene: WallScene, w: u32, h: u32) -> Vec<u8> {
    render_wall_rgba_at_phase(scene, w, h, 0.0)
}

fn render_wall_rgba_at_phase(scene: WallScene, w: u32, h: u32, phase: f32) -> Vec<u8> {
    let w = w.max(1);
    let h = h.max(1);
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];

    // Evaluate smooth low-frequency field on a studio grid (<= 768×432), then bilinearly upsample
    // and apply full-resolution IGN blue-noise dithering + starlight so even 4K renders fast!
    let gw = w.min(768);
    let gh = h.min(432);
    if gw == w && gh == h {
        let inv_w = 1.0 / (w.max(2) - 1) as f32;
        let inv_h = 1.0 / (h.max(2) - 1) as f32;
        for y in 0..h {
            let v = y as f32 * inv_h;
            let row = (y as usize) * (w as usize) * 4;
            for x in 0..w {
                let u = x as f32 * inv_w;
                let col = eval_scene(scene, u, v, phase);
                let sp = star_sparkle(scene, x, y, w, h);
                let [r, g, b] = dither_rgb8(col, x, y, sp);
                let i = row + (x as usize) * 4;
                out[i] = r;
                out[i + 1] = g;
                out[i + 2] = b;
                out[i + 3] = 255;
            }
        }
        return out;
    }

    let mut grid = vec![[0.0f32; 3]; (gw as usize) * (gh as usize)];
    let inv_gw = 1.0 / (gw.max(2) - 1) as f32;
    let inv_gh = 1.0 / (gh.max(2) - 1) as f32;
    for gy in 0..gh {
        let v = gy as f32 * inv_gh;
        let grow = (gy as usize) * (gw as usize);
        for gx in 0..gw {
            let u = gx as f32 * inv_gw;
            grid[grow + gx as usize] = eval_scene(scene, u, v, phase);
        }
    }

    let sx = (gw - 1) as f32 / (w.max(2) - 1) as f32;
    let sy = (gh - 1) as f32 / (h.max(2) - 1) as f32;
    let gwu = gw as usize;
    for y in 0..h {
        let fy = y as f32 * sy;
        let y0 = (fy.floor() as usize).min((gh - 1) as usize);
        let y1 = (y0 + 1).min((gh - 1) as usize);
        let ty = fy - y0 as f32;
        let row0 = y0 * gwu;
        let row1 = y1 * gwu;
        let out_row = (y as usize) * (w as usize) * 4;
        for x in 0..w {
            let fx = x as f32 * sx;
            let x0 = (fx.floor() as usize).min(gwu - 1);
            let x1 = (x0 + 1).min(gwu - 1);
            let tx = fx - x0 as f32;
            let c00 = grid[row0 + x0];
            let c10 = grid[row0 + x1];
            let c01 = grid[row1 + x0];
            let c11 = grid[row1 + x1];
            let col = [
                (c00[0] + (c10[0] - c00[0]) * tx) * (1.0 - ty) + (c01[0] + (c11[0] - c01[0]) * tx) * ty,
                (c00[1] + (c10[1] - c00[1]) * tx) * (1.0 - ty) + (c01[1] + (c11[1] - c01[1]) * tx) * ty,
                (c00[2] + (c10[2] - c00[2]) * tx) * (1.0 - ty) + (c01[2] + (c11[2] - c01[2]) * tx) * ty,
            ];
            let sp = star_sparkle(scene, x, y, w, h);
            let [r, g, b] = dither_rgb8(col, x, y, sp);
            let i = out_row + (x as usize) * 4;
            out[i] = r;
            out[i + 1] = g;
            out[i + 2] = b;
            out[i + 3] = 255;
        }
    }
    out
}

/// Draw a flagship studio wallpaper preview inside `r` with rounded corners `rad` and animated
/// `phase` (`0.0..1.0` seamless cycle). Uses organic domain-warped silk folds, atmospheric light
/// pools, and blue-noise dithering so gallery cards and full-screen previews look identical to the
/// flagship static & live desktop scenes.
pub fn draw_wall_preview(p: &Painter, r: Rect, scene: WallScene, rad: f32, phase: f32) {
    if r.w <= 1.0 || r.h <= 1.0 || !p.sees(r) {
        return;
    }
    let pw = (r.w * p.scale).round().clamp(32.0, 320.0) as u32;
    let ph = (r.h * p.scale).round().clamp(24.0, 200.0) as u32;
    let rgba = render_wall_rgba_at_phase(scene, pw, ph, phase);
    let bmp = Bitmap::from_rgba(pw, ph, &rgba);
    let clamped_rad = rad.min(r.w * 0.5).min(r.h * 0.5);
    p.image(&bmp, r, clamped_rad, 1.0);
    // Subtle precision hairline rim so dark scenes like Obsidian Silk stay crisp on dark glass.
    p.stroke(r, clamped_rad, 1.0, Color::WHITE.alpha(0.10));
}

/// Paint one compact translucent silk / aurora / caustic / nebula ribbon layer (`premultiplied BGRA`)
/// used by `LiveWallpaper` for zero-CPU DirectComposition GPU motion.
fn paint_live_overlay_bgra(scene: WallScene, layer_idx: usize, w: u32, h: u32) -> Vec<u8> {
    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    let stops = scene.palette_stops();
    let inv_w = 1.0 / (w.max(2) - 1) as f32;
    let inv_h = 1.0 / (h.max(2) - 1) as f32;

    let (c_primary, c_accent) = match layer_idx {
        1 => (stops[2], stops[3]),
        2 => (stops[3], stops[1]),
        3 => (stops[1], stops[2]),
        _ => (stops[3], Color::WHITE),
    };

    for y in 0..h {
        let v = y as f32 * inv_h;
        let row = (y as usize) * (w as usize) * 4;
        for x in 0..w {
            let u = x as f32 * inv_w;
            // Soft elliptical falloff toward layer edges so rotated/drifting layers never show borders.
            let edge_mask = radial_glow(u, v, 0.5, 0.5, 0.44, 0.42);
            let (alpha, blend) = match (scene, layer_idx) {
                (WallScene::ObsidianSilk, 1) => {
                    let wave = 0.52 - 0.20 * u + 0.14 * (u * 3.8 + 0.5).sin();
                    let d = v - wave;
                    let a = (-(d * d) / 0.012).exp() * 0.44 * edge_mask;
                    (a, smoothstep(0.15, 0.85, u))
                }
                (WallScene::ObsidianSilk, 2) => {
                    let wave = 0.46 + 0.16 * u + 0.11 * (u * 4.6 + 2.3).cos();
                    let d = v - wave;
                    let a = (-(d * d) / 0.006).exp() * 0.34 * edge_mask;
                    (a, 0.65)
                }
                (WallScene::NorthernAurora, 1) => {
                    let rays = 0.55 + 0.45 * (u * 22.0 + v * 3.0).sin();
                    let d = v - (0.44 + 0.10 * (u * 4.0).sin());
                    let a = (-(d * d) / 0.016).exp() * rays * 0.56 * edge_mask;
                    (a, smoothstep(0.2, 0.8, u))
                }
                (WallScene::NorthernAurora, 2) => {
                    let rays = 0.55 + 0.45 * (u * 16.0 - v * 2.5 + 1.4).cos();
                    let d = v - (0.34 - 0.08 * (u * 3.4).cos());
                    let a = (-(d * d) / 0.014).exp() * rays * 0.48 * edge_mask;
                    (a, smoothstep(0.75, 0.25, u))
                }
                (WallScene::AlpineTwilight, 1) => {
                    // Warm drifting twilight cirrus glow across the upper pass.
                    let n = fbm3(u * 4.2 + 1.3, v * 5.8 + 0.7);
                    let a = smoothstep(0.42, 0.82, n) * (1.0 - smoothstep(0.42, 0.76, v)) * 0.36 * edge_mask;
                    (a, smoothstep(0.2, 0.8, v))
                }
                (WallScene::AlpineTwilight, 2) => {
                    // Gentle valley mist drifting softly across mid-lower slopes.
                    let d = v - 0.64;
                    let a = (-(d * d) / 0.018).exp() * 0.30 * edge_mask;
                    (a, 0.4)
                }
                (WallScene::AmberHorizon, 1) => {
                    let d = v - (0.50 + 0.12 * (u * 3.6).sin());
                    let a = (-(d * d) / 0.015).exp() * 0.46 * edge_mask;
                    (a, smoothstep(0.2, 0.85, u))
                }
                (WallScene::AmberHorizon, 2) => {
                    let glow = radial_glow(u, v, 0.52, 0.48, 0.36, 0.24);
                    (glow * 0.44 * edge_mask, 0.75)
                }
                (WallScene::DeepCaustics, 1) => {
                    let c = (u * 9.0 + v * 6.0).sin() * (u * 6.0 - v * 8.0).cos();
                    let web = (1.0 - c.abs()).powf(5.0);
                    (web * 0.52 * edge_mask, smoothstep(0.0, 0.75, 1.0 - v))
                }
                (WallScene::DeepCaustics, 2) => {
                    let beams = (0.5 + 0.5 * (u * 8.5 - v * 2.8).sin()).powf(3.0);
                    (beams * (1.0 - v * 0.65) * 0.34 * edge_mask, 0.6)
                }
                (WallScene::CelestialMesh, 1) => {
                    let d = v - (0.52 - 0.16 * u + 0.14 * (u * 4.2 + 0.6).sin());
                    let a = (-(d * d) / 0.020).exp() * 0.52 * edge_mask;
                    (a, smoothstep(0.15, 0.85, u))
                }
                (WallScene::CelestialMesh, 2) => {
                    let p1 = radial_glow(u, v, 0.32, 0.42, 0.34, 0.30);
                    let p2 = radial_glow(u, v, 0.72, 0.58, 0.32, 0.28);
                    ((p1 + p2).min(1.0) * 0.46 * edge_mask, p2 / (p1 + p2 + 1e-4))
                }
                (_, 3) => {
                    let p = radial_glow(u, v, 0.38, 0.44, 0.38, 0.34);
                    (p * 0.34 * edge_mask, 0.5)
                }
                _ => {
                    let d = v - (0.48 + 0.10 * (u * PI * 1.5).sin());
                    let a = (-(d * d) / 0.008).exp() * 0.26 * edge_mask;
                    (a, smoothstep(0.1, 0.9, u))
                }
            };

            let col = c_primary.mix(c_accent, blend);
            let a = clamp01(alpha);
            // Premultiplied BGRA with subtle IGN dither so translucent GPU blends stay silky.
            let d = ign(x, y) * (0.8 / 255.0);
            let pm = |c: f32| (clamp01((c + d) * a) * 255.0).round() as u8;
            let i = row + (x as usize) * 4;
            bgra[i] = pm(col.b);
            bgra[i + 1] = pm(col.g);
            bgra[i + 2] = pm(col.r);
            bgra[i + 3] = (a * 255.0).round() as u8;
        }
    }
    bgra
}

/// Zero-CPU DirectComposition GPU live wallpaper mounted onto a desktop `HWND` (e.g. WorkerW
/// behind desktop icons or a preview window).
///
/// Uses 5 compact layered Direct2D surfaces (`512×288` base + four `384×216` / `320×180` organic
/// silk/aurora/caustic layers = **`~1.63 MB` RAM total**, strictly `< 2.5 MB`) animated purely by
/// looping DirectComposition GPU keyframes (`0% CPU`). Calling `.set_paused(true)` stops every
/// compositor animation immediately (`0% GPU/CPU` when covered by a maximized window or game).
pub struct LiveWallpaper {
    gfx: Rc<Gfx>,
    target: Option<DesktopWindowTarget>,
    root: ContainerVisual,
    layers: Vec<Layer>,
    scene: WallScene,
    speed: f32,
    paused: bool,
    viewport: (f32, f32),
}

impl LiveWallpaper {
    /// Backing pixel sizes of the 5 layered D2D surfaces (total `1,714,176 B ≈ 1.63 MB < 2.5 MB`).
    const BASE_SIZE: (u32, u32) = (512, 288);
    const RIBBON_SIZE: (u32, u32) = (384, 216);
    const VEIL_SIZE: (u32, u32) = (320, 180);

    /// Mount a live GPU wallpaper onto `hwnd` (typically the desktop `WorkerW` HWND from
    /// `lumo_platform::wallpaper::find_desktop_worker_w()`).
    pub fn new(gfx: &Rc<Gfx>, hwnd: HWND, scene: WallScene, speed: f32) -> Result<Self> {
        let mut rc = RECT::default();
        let viewport = unsafe {
            if GetClientRect(hwnd, &mut rc).is_ok() && rc.right > rc.left && rc.bottom > rc.top {
                ((rc.right - rc.left) as f32, (rc.bottom - rc.top) as f32)
            } else {
                (1920.0, 1080.0)
            }
        };
        let c = &gfx.compositor;
        let target = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
        let root = c.CreateContainerVisual()?;
        root.SetSize(Vector2 { X: viewport.0, Y: viewport.1 })?;
        let clip = c.CreateInsetClip()?;
        root.SetClip(&clip)?;
        target.SetRoot(&root)?;

        let mut layers = Vec::with_capacity(5);
        let kids = root.Children()?;
        for _ in 0..5 {
            let l = gfx.layer()?;
            l.stretch()?;
            l.brush().SetBitmapInterpolationMode(CompositionBitmapInterpolationMode::Linear)?;
            kids.InsertAtTop(&l.visual)?;
            layers.push(l);
        }

        let lw = Self {
            gfx: gfx.clone(),
            target: Some(target),
            root,
            layers,
            scene,
            speed: speed.clamp(0.4, 2.0),
            paused: false,
            viewport,
        };
        lw.paint_layers()?;
        lw.layout_layers()?;
        lw.start_animations()?;
        lw.gfx.trim_scratch();
        Ok(lw)
    }

    pub fn scene(&self) -> WallScene {
        self.scene
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Total backing Direct2D surface pixel bytes across all active layers (`0` after `destroy()`).
    pub fn layer_bytes(&self) -> usize {
        self.layers.iter().map(Layer::pixel_bytes).sum()
    }

    /// Resize the desktop viewport (e.g. after a display resolution / DPI change).
    pub fn resize(&mut self, w: f32, h: f32) -> Result<()> {
        let w = w.max(64.0);
        let h = h.max(64.0);
        if (self.viewport.0 - w).abs() < 0.5 && (self.viewport.1 - h).abs() < 0.5 {
            return Ok(());
        }
        self.viewport = (w, h);
        self.root.SetSize(Vector2 { X: w, Y: h })?;
        self.layout_layers()?;
        if !self.paused {
            self.start_animations()?;
        }
        Ok(())
    }

    /// Switch to a different flagship `WallScene` and/or animation speed (`0.4..=2.0`).
    pub fn set_scene(&mut self, scene: WallScene, speed: f32) -> Result<()> {
        let clamped_speed = speed.clamp(0.4, 2.0);
        let scene_changed = self.scene != scene;
        let speed_changed = (self.speed - clamped_speed).abs() > 0.01;
        self.scene = scene;
        self.speed = clamped_speed;
        if scene_changed {
            self.paint_layers()?;
            self.gfx.trim_scratch();
        }
        if !self.paused && (scene_changed || speed_changed) {
            self.start_animations()?;
        }
        Ok(())
    }

    /// Pause or resume all DirectComposition GPU animations. When `paused == true`, calls
    /// `StopAnimation` immediately on every animated layer -> **0% GPU/CPU** while covered!
    pub fn set_paused(&mut self, paused: bool) -> Result<()> {
        if self.paused == paused {
            return Ok(());
        }
        self.paused = paused;
        if paused {
            self.stop_animations();
            Ok(())
        } else {
            self.start_animations()
        }
    }

    /// Stop all GPU animations, detach from the `DesktopWindowTarget`, and release every backing
    /// D2D surface immediately so VRAM/RAM drops to `0`.
    pub fn destroy(&mut self) {
        self.stop_animations();
        if let Ok(kids) = self.root.Children() {
            let _ = kids.RemoveAll();
        }
        for l in &self.layers {
            l.release();
        }
        self.layers.clear();
        if let Some(t) = self.target.take() {
            let _ = t.SetRoot(None);
        }
        self.gfx.trim_scratch();
    }

    fn paint_layers(&self) -> Result<()> {
        if self.layers.len() < 5 {
            return Ok(());
        }
        // Layer 0: full atmospheric opaque studio backdrop (`512×288`).
        let (bw, bh) = Self::BASE_SIZE;
        let base_rgba = render_wall_rgba(self.scene, bw, bh);
        let base_bmp = Bitmap::from_rgba(bw, bh, &base_rgba);
        self.layers[0].paint(bw as f32, bh as f32, 1.0, |p| {
            p.raw(bw, bh, &base_bmp.bgra);
        })?;
        self.layers[0].stretch()?;

        // Layers 1..=4: compact translucent organic silk / aurora / caustic / nebula waves.
        let specs = [
            (1, Self::RIBBON_SIZE),
            (2, Self::RIBBON_SIZE),
            (3, Self::VEIL_SIZE),
            (4, Self::VEIL_SIZE),
        ];
        for (idx, (lw, lh)) in specs {
            let px = paint_live_overlay_bgra(self.scene, idx, lw, lh);
            self.layers[idx].paint(lw as f32, lh as f32, 1.0, |p| {
                p.raw(lw, lh, &px);
            })?;
            self.layers[idx].stretch()?;
        }
        Ok(())
    }

    fn layout_layers(&self) -> Result<()> {
        if self.layers.len() < 5 {
            return Ok(());
        }
        let (w, h) = self.viewport;
        // Base layer fills the exact viewport cleanly (slight 2% overscan for subtle breathing).
        let base_v = &self.layers[0].visual;
        base_v.SetSize(Vector2 { X: w, Y: h })?;
        base_v.SetOffset(Vector3::default())?;
        base_v.SetCenterPoint(Vector3 { X: w * 0.5, Y: h * 0.5, Z: 0.0 })?;
        base_v.SetScale(Vector3 { X: 1.02, Y: 1.02, Z: 1.0 })?;
        base_v.SetOpacity(1.0)?;

        // Floating silk/aurora layers are oversized by 24% so drift & rotation never reveal an edge.
        let ow = w * 1.24;
        let oh = h * 1.24;
        let ox = -(ow - w) * 0.5;
        let oy = -(oh - h) * 0.5;
        for l in &self.layers[1..] {
            l.visual.SetSize(Vector2 { X: ow, Y: oh })?;
            l.visual.SetOffset(Vector3 { X: ox, Y: oy, Z: 0.0 })?;
            l.visual.SetCenterPoint(Vector3 { X: ow * 0.5, Y: oh * 0.5, Z: 0.0 })?;
            l.visual.SetScale(Vector3 { X: 1.0, Y: 1.0, Z: 1.0 })?;
            l.visual.SetRotationAngleInDegrees(0.0)?;
            l.visual.SetOpacity(0.85)?;
        }
        Ok(())
    }

    fn stop_animations(&self) {
        for l in &self.layers {
            let _ = l.visual.StopAnimation(h!("Offset"));
            let _ = l.visual.StopAnimation(h!("Scale"));
            let _ = l.visual.StopAnimation(h!("RotationAngleInDegrees"));
            let _ = l.visual.StopAnimation(h!("Opacity"));
        }
    }

    fn start_animations(&self) -> Result<()> {
        if self.layers.len() < 5 {
            return Ok(());
        }
        let c = &self.gfx.compositor;
        let sine = c.CreateCubicBezierEasingFunction(Vector2 { X: 0.42, Y: 0.0 }, Vector2 { X: 0.58, Y: 1.0 })?;
        let (w, h) = self.viewport;
        let ow = w * 1.24;
        let oh = h * 1.24;
        let ox = -(ow - w) * 0.5;
        let oy = -(oh - h) * 0.5;
        let spd = self.speed.clamp(0.4, 2.0);
        let dur = |secs: f32| span(Duration::from_secs_f32((secs / spd).clamp(4.0, 90.0)));

        // Subtle organic breath on base layer so the whole canvas feels gently alive.
        {
            let a = c.CreateVector3KeyFrameAnimation()?;
            a.InsertKeyFrame(0.0, Vector3 { X: 1.02, Y: 1.02, Z: 1.0 })?;
            a.InsertKeyFrameWithEasingFunction(0.5, Vector3 { X: 1.055, Y: 1.048, Z: 1.0 }, &sine)?;
            a.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: 1.02, Y: 1.02, Z: 1.0 }, &sine)?;
            a.SetDuration(dur(32.0))?;
            a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            self.layers[0].visual.StartAnimation(h!("Scale"), &a)?;
        }

        // Prime-ratio periods across the 4 floating layers so motion never visibly repeats!
        let motions = [
            LiveLayerMotion { idx: 1, drift_frac: (0.048, -0.036), drift_s: 24.0, scale_range: (1.00, 1.09), scale_s: 19.0, rot_deg: (-3.2, 3.4), rot_s: 29.0, op_range: (0.68, 0.98), op_s: 17.0 },
            LiveLayerMotion { idx: 2, drift_frac: (-0.044, 0.032), drift_s: 21.0, scale_range: (1.02, 1.11), scale_s: 23.0, rot_deg: (3.6, -2.8), rot_s: 26.0, op_range: (0.56, 0.92), op_s: 15.0 },
            LiveLayerMotion { idx: 3, drift_frac: (0.036, 0.042), drift_s: 31.0, scale_range: (0.98, 1.10), scale_s: 27.0, rot_deg: (-2.4, 2.6), rot_s: 34.0, op_range: (0.44, 0.84), op_s: 18.0 },
            LiveLayerMotion { idx: 4, drift_frac: (-0.052, -0.024), drift_s: 28.0, scale_range: (1.00, 1.08), scale_s: 22.0, rot_deg: (2.2, -2.2), rot_s: 37.0, op_range: (0.32, 0.74), op_s: 14.0 },
        ];

        for m in motions {
            let v = &self.layers[m.idx].visual;
            let dx = w * m.drift_frac.0;
            let dy = h * m.drift_frac.1;

            let off = c.CreateVector3KeyFrameAnimation()?;
            off.InsertKeyFrame(0.0, Vector3 { X: ox - dx, Y: oy - dy, Z: 0.0 })?;
            off.InsertKeyFrameWithEasingFunction(0.5, Vector3 { X: ox + dx, Y: oy + dy, Z: 0.0 }, &sine)?;
            off.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: ox - dx, Y: oy - dy, Z: 0.0 }, &sine)?;
            off.SetDuration(dur(m.drift_s))?;
            off.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            v.StartAnimation(h!("Offset"), &off)?;

            let sc = c.CreateVector3KeyFrameAnimation()?;
            sc.InsertKeyFrame(0.0, Vector3 { X: m.scale_range.0, Y: m.scale_range.0, Z: 1.0 })?;
            sc.InsertKeyFrameWithEasingFunction(0.5, Vector3 { X: m.scale_range.1, Y: m.scale_range.1 * 0.985, Z: 1.0 }, &sine)?;
            sc.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: m.scale_range.0, Y: m.scale_range.0, Z: 1.0 }, &sine)?;
            sc.SetDuration(dur(m.scale_s))?;
            sc.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            v.StartAnimation(h!("Scale"), &sc)?;

            let rot = c.CreateScalarKeyFrameAnimation()?;
            rot.InsertKeyFrame(0.0, m.rot_deg.0)?;
            rot.InsertKeyFrameWithEasingFunction(0.5, m.rot_deg.1, &sine)?;
            rot.InsertKeyFrameWithEasingFunction(1.0, m.rot_deg.0, &sine)?;
            rot.SetDuration(dur(m.rot_s))?;
            rot.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            v.StartAnimation(h!("RotationAngleInDegrees"), &rot)?;

            let op = c.CreateScalarKeyFrameAnimation()?;
            op.InsertKeyFrame(0.0, m.op_range.0)?;
            op.InsertKeyFrameWithEasingFunction(0.5, m.op_range.1, &sine)?;
            op.InsertKeyFrameWithEasingFunction(1.0, m.op_range.0, &sine)?;
            op.SetDuration(dur(m.op_s))?;
            op.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            v.StartAnimation(h!("Opacity"), &op)?;
        }
        Ok(())
    }
}

impl Drop for LiveWallpaper {
    fn drop(&mut self) {
        self.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Align, TextStyle};
    use lumo_shapes::rect;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, RegisterClassW, CS_HREDRAW, CS_VREDRAW, WINDOW_EX_STYLE, WNDCLASSW,
        WS_POPUP,
    };

    #[test]
    fn wall_scenes_render_clean_dithered_art_and_live_gpu_stays_under_budget() {
        assert_eq!(WallScene::ALL.len(), 6);
        for &scene in WallScene::ALL {
            assert!(!scene.id().is_empty());
            assert!(!scene.name().is_empty());
            assert!(!scene.subtitle().is_empty());
            assert!(scene.palette_stops().len() >= 4);

            // Full RGBA generator produces non-uniform, opaque, studio-grade pixels.
            let rgba = render_wall_rgba(scene, 160, 90);
            assert_eq!(rgba.len(), 160 * 90 * 4);
            let mut min_r = 255u8;
            let mut max_r = 0u8;
            let mut min_b = 255u8;
            let mut max_b = 0u8;
            for px in rgba.as_chunks::<4>().0 {
                assert_eq!(px[3], 255);
                min_r = min_r.min(px[0]);
                max_r = max_r.max(px[0]);
                min_b = min_b.min(px[2]);
                max_b = max_b.max(px[2]);
            }
            assert!(
                (max_r - min_r) > 25 || (max_b - min_b) > 25,
                "WallScene::{scene:?} looks flat!"
            );
        }

        // Upscaled path (> 768×432) produces exact length & full-res dithered pixels.
        let hd = render_wall_rgba(WallScene::ObsidianSilk, 960, 540);
        assert_eq!(hd.len(), 960 * 540 * 4);

        // Verify Direct2D preview cards + optional 1.5x contact sheet export + GPU LiveWallpaper.
        use windows::Win32::System::WinRT::*;
        let queue = DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        };
        let _q = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let gfx = Gfx::new().unwrap();
        for &scene in WallScene::ALL {
            let px = gfx
                .offscreen(240, 144, 1.5, |p| {
                    draw_wall_preview(p, rect(6.0, 6.0, 148.0, 84.0), scene, 12.0, 0.25);
                })
                .unwrap();
            assert!(px.as_chunks::<4>().0.iter().any(|b| b[3] > 200));
        }

        // Real hidden HWND test for DirectComposition LiveWallpaper lifecycle & < 2.5 MB RAM cap!
        unsafe extern "system" fn test_wnd_proc(
            h: HWND,
            m: u32,
            w: windows::Win32::Foundation::WPARAM,
            l: windows::Win32::Foundation::LPARAM,
        ) -> windows::Win32::Foundation::LRESULT {
            unsafe { windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, w, l) }
        }
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap();
            let cls = w!("LumoLiveWallTestClass");
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(test_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: cls,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                cls,
                w!("LumoLiveWallTest"),
                WS_POPUP,
                0,
                0,
                1280,
                720,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .unwrap();
            let mut lw = LiveWallpaper::new(&gfx, hwnd, WallScene::ObsidianSilk, 1.0).unwrap();
            assert_eq!(lw.scene(), WallScene::ObsidianSilk);
            assert!(!lw.is_paused());
            let bytes = lw.layer_bytes();
            assert!(
                bytes > 0 && bytes < 2_500_000,
                "LiveWallpaper backing RAM must stay < 2.5 MB, got {bytes} B"
            );
            lw.set_scene(WallScene::NorthernAurora, 1.25).unwrap();
            assert_eq!(lw.scene(), WallScene::NorthernAurora);
            lw.set_paused(true).unwrap();
            assert!(lw.is_paused());
            lw.set_paused(false).unwrap();
            assert!(!lw.is_paused());
            lw.resize(1920.0, 1080.0).unwrap();
            lw.destroy();
            assert_eq!(lw.layer_bytes(), 0);
            let _ = DestroyWindow(hwnd);
        }

        // Optional 1.5x flagship contact sheet PNG export when `LUMO_WALL_SHEET_OUT` is set.
        if let Ok(out_path) = std::env::var("LUMO_WALL_SHEET_OUT") {
            let scale = 1.5f32;
            let card_w = 248.0f32;
            let card_h = 148.0f32;
            let label_h = 40.0f32;
            let gap = 18.0f32;
            let pad = 22.0f32;
            let header_h = 40.0f32;
            let cols = 3usize;
            let rows = 2usize;
            let wd = pad * 2.0 + cols as f32 * card_w + (cols - 1) as f32 * gap;
            let hd = pad * 2.0 + header_h + rows as f32 * (card_h + label_h) + (rows - 1) as f32 * gap;
            let (pw, ph) = ((wd * scale).round() as u32, (hd * scale).round() as u32);
            let bgra = gfx
                .offscreen(pw, ph, scale, |p| {
                    p.fill(rect(0.0, 0.0, wd, hd), 0.0, rgb(0x090b10));
                    p.text(
                        "Lumo v0.9.0 — Flagship Studio & GPU Live Wallpapers (6 Scenes)",
                        rect(pad, pad, wd - pad * 2.0, 26.0),
                        TextStyle { size: 15.0, weight: 700, align: Align::Left, color: Color::WHITE, wrap: false },
                    );
                    for (idx, &scene) in WallScene::ALL.iter().enumerate() {
                        let c = idx % cols;
                        let r = idx / cols;
                        let x = pad + c as f32 * (card_w + gap);
                        let y = pad + header_h + r as f32 * (card_h + label_h + gap);
                        let preview_r = rect(x, y, card_w, card_h);
                        draw_wall_preview(p, preview_r, scene, 14.0, 0.0);
                        // Color palette chips in bottom-right of label row
                        p.text(
                            scene.name(),
                            rect(x + 2.0, y + card_h + 6.0, card_w - 66.0, 17.0),
                            TextStyle { size: 12.5, weight: 700, align: Align::Left, color: Color::WHITE, wrap: false },
                        );
                        p.text(
                            scene.subtitle(),
                            rect(x + 2.0, y + card_h + 22.0, card_w - 66.0, 15.0),
                            TextStyle { size: 10.5, weight: 500, align: Align::Left, color: Color::WHITE.alpha(0.62), wrap: false },
                        );
                        let stops = scene.palette_stops();
                        for (si, &sc) in stops.iter().take(4).enumerate() {
                            let cx = x + card_w - 8.0 - (3 - si) as f32 * 14.0;
                            let cy = y + card_h + 18.0;
                            p.circle(cx, cy, 5.0, sc);
                            p.arc(cx, cy, 5.0, 0.8, 0.0, 1.0, Color::WHITE.alpha(0.25));
                        }
                    }
                })
                .unwrap();
            unsafe {
                use windows::Win32::Foundation::GENERIC_WRITE;
                use windows::Win32::Graphics::Imaging::*;
                use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
                let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
                let bmp = f.CreateBitmapFromMemory(pw, ph, &GUID_WICPixelFormat32bppPBGRA, pw * 4, &bgra).unwrap();
                let conv = f.CreateFormatConverter().unwrap();
                conv.Initialize(&bmp, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).unwrap();
                let s = f.CreateStream().unwrap();
                s.InitializeFromFilename(&HSTRING::from(out_path.as_str()), GENERIC_WRITE.0).unwrap();
                let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).unwrap();
                enc.Initialize(&s, WICBitmapEncoderNoCache).unwrap();
                let mut fr = None;
                enc.CreateNewFrame(&mut fr, std::ptr::null_mut()).unwrap();
                let fr = fr.unwrap();
                fr.Initialize(None).unwrap();
                fr.SetSize(pw, ph).unwrap();
                let mut fmt = GUID_WICPixelFormat32bppBGRA;
                fr.SetPixelFormat(&mut fmt).unwrap();
                let src: IWICBitmapSource = conv.cast().unwrap();
                fr.WriteSource(&src, std::ptr::null()).unwrap();
                fr.Commit().unwrap();
                enc.Commit().unwrap();
            }
        }
    }
}
