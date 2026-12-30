//! Native Win32 custom animated cursor packs & "Cursor problem" compatibility fix.
//!
//! Zero bloat: generates crisp 48×48 anti-aliased 32-bit BGRA `.cur` pointers and smooth 12-frame
//! `.ani` busy/app-starting spinners into `%LOCALAPPDATA%\Lumo\cursors\<pack>\` on demand and
//! applies them through Win32 `LoadImageW` + `SetSystemCursor`. Restores Windows defaults cleanly
//! via `SPI_SETCURSORS` on switch or exit.
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::HSTRING;
use windows::Win32::UI::WindowsAndMessaging::{
    ClipCursor, DestroyCursor, LoadImageW, SetSystemCursor, SystemParametersInfoW, HCURSOR,
    IMAGE_CURSOR, LR_DEFAULTSIZE, LR_LOADFROMFILE, OCR_APPSTARTING, OCR_CROSS, OCR_HAND,
    OCR_IBEAM, OCR_NORMAL, OCR_WAIT, SPIF_SENDCHANGE, SPI_SETCURSORS, SPI_SETCURSORSHADOW,
    SYSTEM_CURSOR_ID,
};

const CURSOR_PX: u32 = 48;
const ANI_FRAMES: usize = 12;
const ANI_JIFFIES: u32 = 4; // ~66 ms per frame (15 FPS smooth spinner)

static CUSTOM_APPLIED: AtomicBool = AtomicBool::new(false);
static SHADOW_DISABLED: AtomicBool = AtomicBool::new(false);

/// Built-in custom cursor packs rendered programmatically with anti-aliased alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorPack {
    #[default]
    WindowsDefault,
    LumoDark,
    LumoLight,
    MinimalDot,
    AccentGlow,
}

impl CursorPack {
    pub const ALL: [CursorPack; 5] = [
        CursorPack::WindowsDefault,
        CursorPack::LumoDark,
        CursorPack::LumoLight,
        CursorPack::MinimalDot,
        CursorPack::AccentGlow,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            CursorPack::WindowsDefault => "system",
            CursorPack::LumoDark => "lumo-dark",
            CursorPack::LumoLight => "lumo-light",
            CursorPack::MinimalDot => "minimal-dot",
            CursorPack::AccentGlow => "accent-glow",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            CursorPack::WindowsDefault => "Windows Default",
            CursorPack::LumoDark => "Lumo Dark",
            CursorPack::LumoLight => "Lumo Light",
            CursorPack::MinimalDot => "Minimal Dot",
            CursorPack::AccentGlow => "Accent Glow",
        }
    }

    pub fn from_name(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "lumodark" | "lumo-dark" | "lumo_dark" | "dark" => CursorPack::LumoDark,
            "lumolight" | "lumo-light" | "lumo_light" | "light" => CursorPack::LumoLight,
            "minimaldot" | "minimal-dot" | "minimal_dot" | "dot" => CursorPack::MinimalDot,
            "accentglow" | "accent-glow" | "accent_glow" | "glow" => CursorPack::AccentGlow,
            _ => CursorPack::WindowsDefault,
        }
    }

    pub const fn from_core(style: lumo_core::config::CursorStyle) -> Self {
        match style {
            lumo_core::config::CursorStyle::System => CursorPack::WindowsDefault,
            lumo_core::config::CursorStyle::LumoDark => CursorPack::LumoDark,
            lumo_core::config::CursorStyle::LumoLight => CursorPack::LumoLight,
            lumo_core::config::CursorStyle::MinimalDot => CursorPack::MinimalDot,
            lumo_core::config::CursorStyle::AccentGlow => CursorPack::AccentGlow,
        }
    }
}

#[derive(Clone, Copy)]
struct Palette {
    fill: [u8; 4],   // RGBA
    stroke: [u8; 4], // RGBA
    glow: [u8; 4],   // RGBA
    accent: [u8; 4], // RGBA
    minimal_dot: bool,
}

fn palette_for(pack: CursorPack) -> Palette {
    match pack {
        CursorPack::LumoDark | CursorPack::WindowsDefault => Palette {
            fill: [18, 20, 26, 255],
            stroke: [248, 250, 255, 255],
            glow: [0, 0, 0, 96],
            accent: [96, 175, 255, 255],
            minimal_dot: false,
        },
        CursorPack::LumoLight => Palette {
            fill: [250, 251, 255, 255],
            stroke: [22, 24, 30, 255],
            glow: [0, 0, 0, 72],
            accent: [37, 99, 235, 255],
            minimal_dot: false,
        },
        CursorPack::MinimalDot => Palette {
            fill: [24, 26, 34, 224],
            stroke: [255, 255, 255, 235],
            glow: [0, 0, 0, 88],
            accent: [96, 175, 255, 255],
            minimal_dot: true,
        },
        CursorPack::AccentGlow => Palette {
            fill: [14, 18, 28, 255],
            stroke: [186, 230, 255, 255],
            glow: [56, 189, 248, 175],
            accent: [56, 189, 248, 255],
            minimal_dot: false,
        },
    }
}

// ---------------------------------------------------------------------------
// 2D SDF Anti-Aliased Rasterizer (32-bit RGBA -> Win32 .cur & RIFF .ani)
// ---------------------------------------------------------------------------

#[inline]
fn blend_pixel(buf: &mut [u8], idx: usize, rgba: [u8; 4], cov: f32) {
    let a = (rgba[3] as f32 / 255.0) * cov.clamp(0.0, 1.0);
    if a <= 0.001 {
        return;
    }
    let dst_a = buf[idx + 3] as f32 / 255.0;
    let out_a = a + dst_a * (1.0 - a);
    if out_a <= 1e-5 {
        return;
    }
    for c in 0..3 {
        let src = rgba[c] as f32 / 255.0;
        let dst = buf[idx + c] as f32 / 255.0;
        let out = (src * a + dst * dst_a * (1.0 - a)) / out_a;
        buf[idx + c] = (out.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    buf[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
}

#[inline]
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

fn sd_polygon(px: f32, py: f32, pts: &[(f32, f32)]) -> f32 {
    let n = pts.len();
    let mut d = f32::MAX;
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (ax, ay) = pts[i];
        let (bx, by) = pts[j];
        d = d.min(sd_segment(px, py, ax, ay, bx, by));
        let cond = (ay > py) != (by > py) && px < (bx - ax) * (py - ay) / (by - ay + 1e-9) + ax;
        if cond {
            inside = !inside;
        }
        j = i;
    }
    if inside { -d } else { d }
}

fn render_arrow_rgba(pal: Palette, w: u32, h: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    if pal.minimal_dot {
        // Sleek floating translucent circle with precision center dot
        let cx = w as f32 * 0.5;
        let cy = h as f32 * 0.5;
        for y in 0..h {
            for x in 0..w {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                let idx = ((y * w + x) * 4) as usize;
                // Soft outer halo
                let glow_cov = ((12.5 - dist) / 3.0).clamp(0.0, 1.0);
                if glow_cov > 0.0 && dist > 8.5 {
                    blend_pixel(&mut rgba, idx, pal.glow, glow_cov * 0.6);
                }
                // Fill disk (r = 9.0)
                let fill_cov = (9.0 - dist + 0.5).clamp(0.0, 1.0);
                blend_pixel(&mut rgba, idx, pal.fill, fill_cov);
                // Crisp outer ring (r = 9.0, thickness = 1.6)
                let ring_cov = (1.1 - (dist - 9.0).abs()).clamp(0.0, 1.0);
                blend_pixel(&mut rgba, idx, pal.stroke, ring_cov);
                // Center precision dot (r = 2.0)
                let dot_cov = (2.1 - dist).clamp(0.0, 1.0);
                blend_pixel(&mut rgba, idx, pal.accent, dot_cov);
            }
        }
        return rgba;
    }

    // Crisp modern arrow polygon (hotspot at (4, 4))
    let poly: &[(f32, f32)] = &[
        (4.5, 3.5),
        (4.5, 31.0),
        (11.6, 24.4),
        (16.6, 35.0),
        (20.6, 33.2),
        (15.6, 22.8),
        (25.2, 22.2),
    ];
    for y in 0..h {
        for x in 0..w {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let d = sd_polygon(px, py, poly);
            let idx = ((y * w + x) * 4) as usize;
            // Subtle outer glow / drop shadow
            let d_glow = sd_polygon(px - 0.8, py - 1.2, poly);
            if d_glow > 0.0 && d_glow < 5.5 {
                let g = (1.0 - d_glow / 5.5).powi(2);
                blend_pixel(&mut rgba, idx, pal.glow, g);
            }
            // Border stroke (2.0px outward)
            let stroke_cov = (2.0 - d).clamp(0.0, 1.0);
            blend_pixel(&mut rgba, idx, pal.stroke, stroke_cov);
            // Interior fill
            let fill_cov = (-d + 0.35).clamp(0.0, 1.0);
            blend_pixel(&mut rgba, idx, pal.fill, fill_cov);
        }
    }
    rgba
}

fn render_ibeam_rgba(pal: Palette, w: u32, h: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let cx = w as f32 * 0.5;
    for y in 0..h {
        for x in 0..w {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let d = sd_segment(px, py, cx, 10.0, cx, 38.0)
                .min(sd_segment(px, py, cx - 5.5, 10.0, cx + 5.5, 10.0))
                .min(sd_segment(px, py, cx - 5.5, 38.0, cx + 5.5, 38.0));
            let idx = ((y * w + x) * 4) as usize;
            let stroke_cov = (2.6 - d).clamp(0.0, 1.0);
            let fill_cov = (1.3 - d).clamp(0.0, 1.0);
            blend_pixel(&mut rgba, idx, pal.stroke, stroke_cov);
            blend_pixel(&mut rgba, idx, pal.fill, fill_cov);
        }
    }
    rgba
}

fn render_cross_rgba(pal: Palette, w: u32, h: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    for y in 0..h {
        for x in 0..w {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let d = sd_segment(px, py, cx - 12.0, cy, cx - 3.5, cy)
                .min(sd_segment(px, py, cx + 3.5, cy, cx + 12.0, cy))
                .min(sd_segment(px, py, cx, cy - 12.0, cx, cy - 3.5))
                .min(sd_segment(px, py, cx, cy + 3.5, cx, cy + 12.0));
            let idx = ((y * w + x) * 4) as usize;
            blend_pixel(&mut rgba, idx, pal.stroke, (2.4 - d).clamp(0.0, 1.0));
            blend_pixel(&mut rgba, idx, pal.fill, (1.2 - d).clamp(0.0, 1.0));
        }
    }
    rgba
}

fn render_hand_rgba(pal: Palette, w: u32, h: u32) -> Vec<u8> {
    // Clean pointing badge cursor (hotspot at tip (16, 6))
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let poly: &[(f32, f32)] = &[
        (16.0, 6.0),
        (19.5, 6.0),
        (19.5, 17.5),
        (29.0, 19.0),
        (29.0, 30.5),
        (24.0, 36.5),
        (14.5, 36.5),
        (9.5, 29.0),
        (9.5, 22.0),
        (13.5, 22.0),
        (13.5, 17.5),
        (13.5, 8.0),
    ];
    for y in 0..h {
        for x in 0..w {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let d = sd_polygon(px, py, poly);
            let idx = ((y * w + x) * 4) as usize;
            if d > 0.0 && d < 4.5 {
                blend_pixel(&mut rgba, idx, pal.glow, (1.0 - d / 4.5).powi(2));
            }
            blend_pixel(&mut rgba, idx, pal.stroke, (1.9 - d).clamp(0.0, 1.0));
            blend_pixel(&mut rgba, idx, pal.fill, (-d + 0.35).clamp(0.0, 1.0));
        }
    }
    rgba
}

#[derive(Clone, Copy)]
struct SpinnerSpec {
    cx: f32,
    cy: f32,
    radius: f32,
    thickness: f32,
    angle: f32,
}

fn overlay_spinner(rgba: &mut [u8], w: u32, h: u32, spec: SpinnerSpec, pal: Palette) {
    for y in 0..h {
        for x in 0..w {
            let dx = (x as f32 + 0.5) - spec.cx;
            let dy = (y as f32 + 0.5) - spec.cy;
            let r = (dx * dx + dy * dy).sqrt();
            let ring_d = (r - spec.radius).abs();
            if ring_d > spec.thickness + 2.5 {
                continue;
            }
            let idx = ((y * w + x) * 4) as usize;
            // Subtle background track
            let track_cov = (spec.thickness * 0.75 - ring_d).clamp(0.0, 1.0);
            blend_pixel(rgba, idx, [pal.stroke[0], pal.stroke[1], pal.stroke[2], 70], track_cov);
            // Comet arc sweeping ~220 degrees
            let mut rel = (dy.atan2(dx) - spec.angle).rem_euclid(TAU);
            if rel > TAU * 0.62 {
                continue;
            }
            rel /= TAU * 0.62;
            let arc_cov = (spec.thickness - ring_d).clamp(0.0, 1.0) * (1.0 - rel * 0.75);
            blend_pixel(rgba, idx, pal.accent, arc_cov);
        }
    }
}

/// Encode 32-bit RGBA pixels into a standard Win32 `.cur` binary (32bpp BGRA DIB + 1bpp AND mask).
pub fn build_cur_bytes(w: u32, h: u32, hot_x: u16, hot_y: u16, rgba: &[u8]) -> Vec<u8> {
    let mask_row = (w.div_ceil(32) * 4) as usize;
    let xor_size = (w * h * 4) as usize;
    let and_size = mask_row * h as usize;
    let dib_size = 40 + xor_size + and_size;
    let mut out = Vec::with_capacity(6 + 16 + dib_size);

    // ICONDIR (6 bytes): reserved=0, type=2 (CUR), count=1
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());

    // ICONDIRENTRY (16 bytes)
    out.push(if w >= 256 { 0 } else { w as u8 });
    out.push(if h >= 256 { 0 } else { h as u8 });
    out.push(0); // color count
    out.push(0); // reserved
    out.extend_from_slice(&hot_x.to_le_bytes());
    out.extend_from_slice(&hot_y.to_le_bytes());
    out.extend_from_slice(&(dib_size as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes()); // image offset

    // BITMAPINFOHEADER (40 bytes) — height is 2*h for XOR + AND masks
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&((h * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&32u16.to_le_bytes()); // bpp
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(xor_size as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // XOR bitmap: bottom-up BGRA
    for y in (0..h).rev() {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let (r, g, b, a) = (rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]);
            out.push(b);
            out.push(g);
            out.push(r);
            out.push(a);
        }
    }

    // AND mask: bottom-up 1bpp (1 = transparent where alpha == 0)
    for y in (0..h).rev() {
        let mut row = vec![0u8; mask_row];
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            if rgba[idx + 3] == 0 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

/// Encode multiple `.cur` frames into a standard Win32 RIFF `ACON` `.ani` animated cursor file.
pub fn build_ani_bytes(frames: &[Vec<u8>], jiffies: u32) -> Vec<u8> {
    let mut fram_body = Vec::new();
    fram_body.extend_from_slice(b"fram");
    for f in frames {
        fram_body.extend_from_slice(b"icon");
        fram_body.extend_from_slice(&(f.len() as u32).to_le_bytes());
        fram_body.extend_from_slice(f);
        if f.len() % 2 == 1 {
            fram_body.push(0);
        }
    }

    // anih chunk (36 bytes): cbSize, nFrames, nSteps, cx, cy, cBitCount, nPlanes, JifRate, flags (AF_ICON = 1)
    let mut anih = [0u8; 36];
    let n = frames.len() as u32;
    let put = |buf: &mut [u8], at: usize, v: u32| buf[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(&mut anih, 0, 36);
    put(&mut anih, 4, n);
    put(&mut anih, 8, n);
    put(&mut anih, 12, 0);
    put(&mut anih, 16, 0);
    put(&mut anih, 20, 0);
    put(&mut anih, 24, 1);
    put(&mut anih, 28, jiffies.max(1));
    put(&mut anih, 32, 1); // AF_ICON

    let payload_len = 4 + (8 + anih.len()) + (8 + fram_body.len());
    let mut out = Vec::with_capacity(8 + payload_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(payload_len as u32).to_le_bytes());
    out.extend_from_slice(b"ACON");
    out.extend_from_slice(b"anih");
    out.extend_from_slice(&(anih.len() as u32).to_le_bytes());
    out.extend_from_slice(&anih);
    out.extend_from_slice(b"LIST");
    out.extend_from_slice(&(fram_body.len() as u32).to_le_bytes());
    out.extend_from_slice(&fram_body);
    out
}

fn pack_dir(pack: CursorPack) -> PathBuf {
    crate::util::data_dir().join("cursors").join(pack.id())
}

fn write_if_missing(path: &Path, bytes: &[u8]) -> bool {
    if path.is_file() && path.metadata().is_ok_and(|m| m.len() == bytes.len() as u64) {
        return true;
    }
    std::fs::write(path, bytes).is_ok()
}

fn ensure_pack_files(pack: CursorPack) -> Option<[(SYSTEM_CURSOR_ID, PathBuf); 6]> {
    let dir = pack_dir(pack);
    std::fs::create_dir_all(&dir).ok()?;
    let pal = palette_for(pack);
    let (arrow_hx, arrow_hy) = if pal.minimal_dot { (24, 24) } else { (4, 3) };

    let arrow_rgba = render_arrow_rgba(pal, CURSOR_PX, CURSOR_PX);
    let normal_cur = build_cur_bytes(CURSOR_PX, CURSOR_PX, arrow_hx, arrow_hy, &arrow_rgba);
    let ibeam_cur = build_cur_bytes(CURSOR_PX, CURSOR_PX, 24, 24, &render_ibeam_rgba(pal, CURSOR_PX, CURSOR_PX));
    let cross_cur = build_cur_bytes(CURSOR_PX, CURSOR_PX, 24, 24, &render_cross_rgba(pal, CURSOR_PX, CURSOR_PX));
    let hand_cur = build_cur_bytes(CURSOR_PX, CURSOR_PX, 17, 6, &render_hand_rgba(pal, CURSOR_PX, CURSOR_PX));

    // Smooth 12-frame animated `.ani` for Wait & AppStarting
    let mut wait_frames = Vec::with_capacity(ANI_FRAMES);
    let mut app_frames = Vec::with_capacity(ANI_FRAMES);
    for i in 0..ANI_FRAMES {
        let angle = (i as f32 / ANI_FRAMES as f32) * TAU;
        let mut wait_rgba = vec![0u8; (CURSOR_PX * CURSOR_PX * 4) as usize];
        overlay_spinner(
            &mut wait_rgba,
            CURSOR_PX,
            CURSOR_PX,
            SpinnerSpec { cx: 24.0, cy: 24.0, radius: 12.5, thickness: 2.4, angle },
            pal,
        );
        wait_frames.push(build_cur_bytes(CURSOR_PX, CURSOR_PX, 24, 24, &wait_rgba));

        let mut app_rgba = arrow_rgba.clone();
        overlay_spinner(
            &mut app_rgba,
            CURSOR_PX,
            CURSOR_PX,
            SpinnerSpec { cx: 32.0, cy: 32.0, radius: 7.5, thickness: 1.9, angle },
            pal,
        );
        app_frames.push(build_cur_bytes(CURSOR_PX, CURSOR_PX, arrow_hx, arrow_hy, &app_rgba));
    }
    let wait_ani = build_ani_bytes(&wait_frames, ANI_JIFFIES);
    let app_ani = build_ani_bytes(&app_frames, ANI_JIFFIES);

    let files = [
        (OCR_NORMAL, dir.join("normal.cur"), normal_cur),
        (OCR_IBEAM, dir.join("ibeam.cur"), ibeam_cur),
        (OCR_CROSS, dir.join("cross.cur"), cross_cur),
        (OCR_HAND, dir.join("hand.cur"), hand_cur),
        (OCR_WAIT, dir.join("wait.ani"), wait_ani),
        (OCR_APPSTARTING, dir.join("appstarting.ani"), app_ani),
    ];
    for (_, path, bytes) in &files {
        if !write_if_missing(path, bytes) {
            return None;
        }
    }
    let mut iter = files.into_iter().map(|(id, p, _)| (id, p));
    Some([
        iter.next()?,
        iter.next()?,
        iter.next()?,
        iter.next()?,
        iter.next()?,
        iter.next()?,
    ])
}

/// Apply or clear the `"Cursor problem"` compatibility fix (disables problematic DWM hardware
/// cursor shadows that glitch/clip on multi-DPI, VRR, or fullscreen borderless transitions, and
/// ensures cursor clipping is released).
pub fn apply_cursor_problem_fix(on: bool) -> bool {
    unsafe {
        if on {
            let _ = ClipCursor(None);
            let ok = SystemParametersInfoW(SPI_SETCURSORSHADOW, 0, None, SPIF_SENDCHANGE).is_ok();
            SHADOW_DISABLED.store(true, Ordering::SeqCst);
            ok
        } else if SHADOW_DISABLED.swap(false, Ordering::SeqCst) {
            SystemParametersInfoW(SPI_SETCURSORSHADOW, 0, Some(std::ptr::dangling_mut::<u8>() as *mut _), SPIF_SENDCHANGE).is_ok()
        } else {
            true
        }
    }
}

/// Apply a custom animated cursor pack (`WindowsDefault` restores system cursors cleanly) and
/// optionally enable the `"Cursor problem"` compatibility fix.
pub fn apply_cursor_pack(pack: CursorPack, cursor_problem: bool) -> bool {
    let _ = apply_cursor_problem_fix(cursor_problem);
    if pack == CursorPack::WindowsDefault {
        let ok = unsafe { SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_SENDCHANGE).is_ok() };
        CUSTOM_APPLIED.store(false, Ordering::SeqCst);
        return ok;
    }
    let Some(files) = ensure_pack_files(pack) else {
        return false;
    };
    let mut any = false;
    for (ocr_id, path) in files {
        let wide = HSTRING::from(path.as_os_str());
        unsafe {
            if let Ok(handle) = LoadImageW(None, &wide, IMAGE_CURSOR, 0, 0, LR_LOADFROMFILE | LR_DEFAULTSIZE) {
                let hcur = HCURSOR(handle.0);
                // SetSystemCursor takes ownership of `hcur` on success.
                if SetSystemCursor(hcur, ocr_id).is_ok() {
                    any = true;
                } else {
                    let _ = DestroyCursor(hcur);
                }
            }
        }
    }
    if any {
        CUSTOM_APPLIED.store(true, Ordering::SeqCst);
    }
    any
}

/// Restore standard Windows system cursors and cursor shadow cleanly (call on exit / `WM_CLOSE`).
pub fn restore_default_cursors() -> bool {
    let _ = apply_cursor_problem_fix(false);
    CUSTOM_APPLIED.store(false, Ordering::SeqCst);
    unsafe { SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_SENDCHANGE).is_ok() }
}

/// Fast zero-cost exit hook: restores Windows default cursors ONLY if Lumo applied a custom pack
/// or disabled cursor shadow during this session.
pub fn restore_if_custom() {
    if CUSTOM_APPLIED.load(Ordering::SeqCst) || SHADOW_DISABLED.load(Ordering::SeqCst) {
        let _ = restore_default_cursors();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_cur_and_riff_ani_headers_for_all_packs() {
        for pack in CursorPack::ALL {
            assert_eq!(CursorPack::from_name(pack.id()), pack);
            let pal = palette_for(pack);
            let arrow = render_arrow_rgba(pal, CURSOR_PX, CURSOR_PX);
            assert_eq!(arrow.len(), (CURSOR_PX * CURSOR_PX * 4) as usize);
            // Must contain both opaque pixels and transparent background pixels.
            assert!(arrow.as_chunks::<4>().0.iter().any(|p| p[3] > 200));
            assert!(arrow.as_chunks::<4>().0.iter().any(|p| p[3] == 0));

            let cur = build_cur_bytes(CURSOR_PX, CURSOR_PX, 4, 3, &arrow);
            // ICONDIR: reserved=0, type=2 (CUR), count=1
            assert_eq!(&cur[0..6], &[0, 0, 2, 0, 1, 0]);
            assert_eq!(cur[6], CURSOR_PX as u8);
            assert_eq!(cur[7], CURSOR_PX as u8);
            assert_eq!(u16::from_le_bytes([cur[10], cur[11]]), 4); // hot_x
            assert_eq!(u16::from_le_bytes([cur[12], cur[13]]), 3); // hot_y

            let ani = build_ani_bytes(&[cur.clone(), cur], ANI_JIFFIES);
            assert_eq!(&ani[0..4], b"RIFF");
            assert_eq!(&ani[8..12], b"ACON");
            assert_eq!(&ani[12..16], b"anih");
            assert_eq!(u32::from_le_bytes(ani[20..24].try_into().unwrap()), 36);
            assert_eq!(u32::from_le_bytes(ani[24..28].try_into().unwrap()), 2);
            assert!(ani.windows(4).any(|w| w == b"fram"));
            assert!(ani.windows(4).any(|w| w == b"icon"));
        }
    }
}
