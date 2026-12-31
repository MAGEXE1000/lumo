//! The desktop picture: which it is, what it looks like, procedural wallpapers, and changing it.
use crate::image::{self, Pixels};
use crate::util::take;
use lumo_core::color::Color;
use std::path::PathBuf;
use windows::core::*;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetSystemMetrics, SendMessageTimeoutW,
    SystemParametersInfoW, SMTO_NORMAL, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
};

fn desktop() -> Result<IDesktopWallpaper> {
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
}

/// The 6 native procedural wallpaper presets rendered directly by Smooth (zero bundled bitmaps).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    Horizon,
    Dunes,
    Silk,
    Pebbles,
    Contours,
    Aurora,
}

impl Preset {
    pub const ALL: [Preset; 6] = [
        Preset::Horizon,
        Preset::Dunes,
        Preset::Silk,
        Preset::Pebbles,
        Preset::Contours,
        Preset::Aurora,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Preset::Horizon => "horizon",
            Preset::Dunes => "dunes",
            Preset::Silk => "silk",
            Preset::Pebbles => "pebbles",
            Preset::Contours => "contours",
            Preset::Aurora => "aurora",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Preset::Horizon => "Horizon",
            Preset::Dunes => "Dunes",
            Preset::Silk => "Silk",
            Preset::Pebbles => "Pebbles",
            Preset::Contours => "Contours",
            Preset::Aurora => "Aurora",
        }
    }

    pub fn from_id(s: &str) -> Option<Preset> {
        match s.trim().to_ascii_lowercase().as_str() {
            "horizon" => Some(Preset::Horizon),
            "dunes" => Some(Preset::Dunes),
            "silk" => Some(Preset::Silk),
            "pebbles" => Some(Preset::Pebbles),
            "contours" => Some(Preset::Contours),
            "aurora" => Some(Preset::Aurora),
            _ => None,
        }
    }

    /// Signature default accent color when the user selects Auto (`A`).
    pub const fn default_accent(self) -> Color {
        match self {
            Preset::Horizon => lumo_core::color::rgb(0x38BDF8),
            Preset::Dunes => lumo_core::color::rgb(0xFB7A5A),
            Preset::Silk => lumo_core::color::rgb(0xA78BFA),
            Preset::Pebbles => lumo_core::color::rgb(0x64748B),
            Preset::Contours => lumo_core::color::rgb(0x34D399),
            Preset::Aurora => lumo_core::color::rgb(0x34D399),
        }
    }
}

/// The picture shown at a point of the desktop, or a plain colour if there is none.
pub enum Picture {
    File(String),
    Colour(u8, u8, u8),
}
/// Fast zero-COM wallpaper lookup from Windows registry (used on single-monitor setups to avoid
/// loading Explorer's IDesktopWallpaper COM proxy stub).
fn from_registry() -> Option<Picture> {
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;
    if let Some(path) = crate::util::reg_text(HKEY_CURRENT_USER, r"Control Panel\Desktop", "WallPaper") {
        if !path.is_empty() && std::path::Path::new(&path).is_file() {
            return Some(Picture::File(path));
        }
        if !path.is_empty() {
            if let Some(a) = std::env::var_os("APPDATA") {
                let p = std::path::Path::new(&a).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
                if p.is_file() {
                    return Some(Picture::File(p.to_string_lossy().into_owned()));
                }
            }
        }
    }
    if let Some(rgb) = crate::util::reg_text(HKEY_CURRENT_USER, r"Control Panel\Colors", "Background") {
        let mut it = rgb.split_whitespace().filter_map(|n| n.parse::<u8>().ok());
        if let (Some(r), Some(g), Some(b)) = (it.next(), it.next(), it.next()) {
            return Some(Picture::Colour(r, g, b));
        }
    }
    None
}

pub fn current(x: i32, y: i32) -> Picture {
    if crate::util::monitors().len() <= 1 {
        if let Some(pic) = from_registry() {
            return pic;
        }
    }
    let read = || -> Result<Picture> {
        unsafe {
            let d = desktop()?;
            let mut path = String::new();
            for i in 0..d.GetMonitorDevicePathCount()? {
                let m = d.GetMonitorDevicePathAt(i)?;
                let r: RECT = d.GetMonitorRECT(PCWSTR(m.0)).unwrap_or_default();
                let here = x >= r.left && x < r.right && y >= r.top && y < r.bottom;
                let p = if here { d.GetWallpaper(PCWSTR(m.0)).map(take).unwrap_or_default() } else { String::new() };
                CoTaskMemFree(Some(m.0 as _));
                if here {
                    path = p;
                    break;
                }
            }
            if path.is_empty() {
                path = d.GetWallpaper(PCWSTR::null()).map(take).unwrap_or_default();
            }
            if !path.is_empty() && std::path::Path::new(&path).is_file() {
                return Ok(Picture::File(path));
            }
            // Live wallpapers leave a copy of a frame here, and so does Windows itself.
            if let Some(a) = std::env::var_os("APPDATA") {
                let p = std::path::Path::new(&a).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
                if !path.is_empty() && p.is_file() {
                    return Ok(Picture::File(p.to_string_lossy().into_owned()));
                }
            }
            let c = d.GetBackgroundColor()?.0;
            Ok(Picture::Colour(c as u8, (c >> 8) as u8, (c >> 16) as u8))
        }
    };
    read().unwrap_or(Picture::Colour(20, 22, 30))
}

/// The desktop at `w`×`h`, cropped the way Windows fills the screen.
pub fn pixels(p: &Picture, w: u32, h: u32) -> Pixels {
    let plain = |r: u8, g: u8, b: u8| Pixels { w, h, bgra: [b, g, r, 255].repeat((w * h) as usize) };
    let cap = (w.max(h).saturating_mul(3) / 2).max(w.max(h));
    match p {
        Picture::Colour(r, g, b) => plain(*r, *g, *b),
        Picture::File(f) => match image::load(f, cap) {
            Ok(i) => crop(&i, w, h),
            Err(_) => plain(20, 22, 30),
        },
    }
}
fn crop(i: &Pixels, w: u32, h: u32) -> Pixels {
    let k = (w as f32 / i.w as f32).max(h as f32 / i.h as f32);
    let (sw, sh) = ((w as f32 / k) as u32, (h as f32 / k) as u32);
    let (x, y) = ((i.w - sw.min(i.w)) / 2, (i.h - sh.min(i.h)) / 2);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for r in 0..h {
        let sy = (y + (r as f32 / k) as u32).min(i.h - 1);
        for c in 0..w {
            let sx = (x + (c as f32 / k) as u32).min(i.w - 1);
            let at = ((sy * i.w + sx) * 4) as usize;
            out.extend_from_slice(&i.bgra[at..at + 4]);
        }
    }
    Pixels { w, h, bgra: out }
}

/// Ensure Windows desktop wallpaper fit mode is **Fill** (`WallpaperStyle = 10`, `TileWallpaper = 0`,
/// `DWPOS_FILL`) so static wallpapers NEVER appear tiny in the top-left corner or centered at 1:1
/// on high-DPI monitors!
fn ensure_fill_wallpaper_style() {
    let _ = crate::util::reg_set_text(HKEY_CURRENT_USER, r"Control Panel\Desktop", "WallpaperStyle", "10");
    let _ = crate::util::reg_set_text(HKEY_CURRENT_USER, r"Control Panel\Desktop", "TileWallpaper", "0");
    unsafe {
        if let Ok(d) = desktop() {
            let _ = d.SetPosition(DWPOS_FILL);
        }
    }
}

pub fn set(path: &str) -> bool {
    ensure_fill_wallpaper_style();
    if unsafe { desktop().and_then(|d| d.SetWallpaper(PCWSTR::null(), &HSTRING::from(path))).is_ok() } {
        return true;
    }
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(wide.as_ptr() as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE).is_ok() }
}

fn generated_wallpaper_path() -> PathBuf {
    crate::util::data_dir().join("wallpaper.png")
}

fn original_backup_meta_path() -> PathBuf {
    crate::util::data_dir().join("wallpaper-original.txt")
}

fn original_backup_copy_path() -> PathBuf {
    crate::util::data_dir().join("wallpaper-original.png")
}

/// Returns whether Smooth has saved a backup of the user's pre-Smooth desktop wallpaper.
pub fn has_original_wallpaper() -> bool {
    original_backup_meta_path().is_file() || original_backup_copy_path().is_file()
}

/// Save the user's current desktop wallpaper before applying a procedural Smooth wallpaper
/// (idempotent: never overwrites an existing backup with Smooth's own generated `wallpaper.png`).
pub fn backup_original_wallpaper() -> bool {
    if has_original_wallpaper() {
        return true;
    }
    let dir = crate::util::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let own = generated_wallpaper_path();
    match current(0, 0) {
        Picture::File(path) => {
            if std::path::Path::new(&path).eq(own.as_path()) {
                return false;
            }
            if path.to_ascii_lowercase().ends_with("transcodedwallpaper") {
                // Copy TranscodedWallpaper into our data dir because Windows overwrites it when wallpaper changes!
                let dst = original_backup_copy_path();
                if std::fs::copy(&path, &dst).is_ok() {
                    let _ = std::fs::write(original_backup_meta_path(), dst.to_string_lossy().as_bytes());
                    return true;
                }
            }
            std::fs::write(original_backup_meta_path(), path.as_bytes()).is_ok()
        }
        Picture::Colour(r, g, b) => std::fs::write(original_backup_meta_path(), format!("color:{r},{g},{b}")).is_ok(),
    }
}

/// Restore the user's original desktop wallpaper saved by `backup_original_wallpaper()` (`"Put it back"`).
pub fn restore_original_wallpaper() -> bool {
    if let Ok(meta) = std::fs::read_to_string(original_backup_meta_path()) {
        let s = meta.trim();
        if let Some(rgb) = s.strip_prefix("color:") {
            let mut it = rgb.split(',').filter_map(|v| v.trim().parse::<u8>().ok());
            if let (Some(r), Some(g), Some(b)) = (it.next(), it.next(), it.next()) {
                let colorref = (r as u32) | ((g as u32) << 8) | ((b as u32) << 16);
                let ok = unsafe {
                    desktop()
                        .and_then(|d| {
                            let _ = d.SetWallpaper(PCWSTR::null(), w!(""));
                            d.SetBackgroundColor(windows::Win32::Foundation::COLORREF(colorref))
                        })
                        .is_ok()
                };
                if ok {
                    let _ = std::fs::remove_file(original_backup_meta_path());
                    return true;
                }
            }
        } else if !s.is_empty() && std::path::Path::new(s).is_file() && set(s) {
            return true;
        }
    }
    let copy = original_backup_copy_path();
    if copy.is_file() {
        return set(&copy.to_string_lossy());
    }
    false
}

// ---------------------------------------------------------------------------
// Fast Procedural Wallpaper Renderer (Horizon, Dunes, Silk, Pebbles, Contours, Aurora)
// ---------------------------------------------------------------------------

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn hash2(ix: i32, iy: i32) -> f32 {
    let mut n = (ix.wrapping_mul(374_761_393)).wrapping_add(iy.wrapping_mul(668_265_263)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0x00FF_FFFF) as f32 / 16_777_215.0
}

#[inline]
fn value_noise(x: f32, y: f32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let u = fx * fx * (3.0 - 2.0 * fx);
    let v = fy * fy * (3.0 - 2.0 * fy);
    let a = hash2(ix, iy);
    let b = hash2(ix + 1, iy);
    let c = hash2(ix, iy + 1);
    let d = hash2(ix + 1, iy + 1);
    (a + (b - a) * u) + ((c + (d - c) * u) - (a + (b - a) * u)) * v
}

#[inline]
fn fbm3(mut x: f32, mut y: f32) -> f32 {
    let mut v = 0.0;
    let mut amp = 0.55;
    for _ in 0..3 {
        v += amp * value_noise(x, y);
        let nx = x * 1.85 - y * 0.65 + 7.1;
        let ny = x * 0.65 + y * 1.85 + 3.4;
        x = nx;
        y = ny;
        amp *= 0.5;
    }
    v
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Render a procedural wallpaper preset at `(w, h)` parameterized by `accent` (or `None` for the
/// preset's signature palette). Fast enough for both `240×140` thumbnails (`< 4 ms`) and `1920×1080`
/// desktop wallpapers (`< 120 ms` on a background thread).
pub fn render_preset(preset: Preset, accent: Option<Color>, w: u32, h: u32) -> Pixels {
    let (w, h) = (w.max(1), h.max(1));
    let acc = accent.unwrap_or_else(|| preset.default_accent());
    let (ar, ag, ab) = (acc.r, acc.g, acc.b);
    let aspect = w as f32 / h as f32;
    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];

    for py in 0..h {
        let v = (py as f32 + 0.5) / h as f32;
        let row_off = (py as usize) * (w as usize) * 4;
        for px in 0..w {
            let u = (px as f32 + 0.5) / w as f32;
            let (r, g, b) = match preset {
                Preset::Horizon => {
                    // Deep space starfield + curved planetary horizon with vibrant atmospheric limb glow.
                    let cx = (u - 0.5) * aspect;
                    let cy = v - 2.32;
                    let dist = (cx * cx + cy * cy).sqrt();
                    let radius = 1.62;
                    let alt = dist - radius;
                    if alt < 0.0 {
                        // Dark planet silhouette with subtle rim reflection.
                        let rim = (-alt * 42.0).exp() * 0.25;
                        (0.015 + ar * rim, 0.018 + ag * rim, 0.025 + ab * rim)
                    } else {
                        let limb = (-alt * 28.0).exp();
                        let halo = (-alt * 6.5).exp() * (0.45 + 0.55 * (-cx * cx * 2.2).exp());
                        let sky_r = 0.012 + ar * (halo * 0.42 + limb * 0.85) + limb * limb * 0.45;
                        let sky_g = 0.018 + ag * (halo * 0.46 + limb * 0.88) + limb * limb * 0.45;
                        let sky_b = 0.032 + ab * (halo * 0.52 + limb * 0.92) + limb * limb * 0.48;
                        // Crisp deterministic starfield in upper sky.
                        let gx = (u * 95.0).floor() as i32;
                        let gy = (v * 58.0).floor() as i32;
                        let hval = hash2(gx, gy);
                        let star = if hval > 0.985 && alt > 0.08 {
                            let sx = (u * 95.0).fract() - 0.5;
                            let sy = (v * 58.0).fract() - 0.5;
                            let d2 = sx * sx + sy * sy;
                            ((-d2 * 45.0).exp() * ((hval - 0.985) * 55.0)).min(0.85) * smoothstep(0.08, 0.26, alt)
                        } else {
                            0.0
                        };
                        (sky_r + star, sky_g + star, sky_b + star)
                    }
                }
                Preset::Dunes => {
                    // Warm twilight sky, crisp glowing sun/moon disc, and layered sculpted sand dunes.
                    let sx = (u - 0.67) * aspect;
                    let sy = v - 0.34;
                    let sd = (sx * sx + sy * sy).sqrt();
                    let sun = 1.0 - smoothstep(0.072, 0.082, sd);
                    let sun_glow = (-sd * 5.2).exp() * 0.55;
                    let sky_t = smoothstep(0.0, 0.52, v);
                    let mut r = 0.06 + (0.14 + ar * 0.42) * sky_t + ar * sun_glow + sun * 0.92;
                    let mut g = 0.04 + (0.08 + ag * 0.26) * sky_t + ag * sun_glow * 0.85 + sun * 0.84;
                    let mut b = 0.05 + (0.06 + ab * 0.20) * sky_t + ab * sun_glow * 0.65 + sun * 0.72;
                    // 4 layered undulating dune ridges from horizon downward.
                    for layer in 0..4 {
                        let lf = layer as f32;
                        let base_y = 0.44 + lf * 0.14;
                        let ridge = base_y
                            + (u * (5.0 + lf * 1.4) + lf * 1.7).sin() * (0.036 - lf * 0.004)
                            + (u * (11.0 - lf * 1.3) + lf * 2.9).cos() * 0.015;
                        if v >= ridge {
                            let slope = (u * (5.0 + lf * 1.4) + lf * 1.7).cos();
                            let depth = ((v - ridge) * 7.0).clamp(0.0, 1.0);
                            let shade = (0.34 - lf * 0.06) * (1.0 - depth * 0.65) + slope.max(0.0) * 0.18 * (1.0 - depth * 0.5);
                            let rim = (-(v - ridge) * 48.0).exp() * (0.22 - lf * 0.03);
                            r = 0.03 + ar * (shade * 0.72 + rim);
                            g = 0.025 + ag * (shade * 0.56 + rim * 0.85);
                            b = 0.025 + ab * (shade * 0.46 + rim * 0.75);
                        }
                    }
                    (r, g, b)
                }
                Preset::Silk => {
                    // Flowing diagonal satin/silk ribbons with soft velvet specular highlights.
                    let x = u * aspect;
                    let y = v;
                    let warp = fbm3(x * 1.6 + 1.2, y * 1.6 + 0.8);
                    let wave1 = ((x * 2.8 + y * 2.2 + warp * 2.4) * std::f32::consts::TAU * 0.35).sin();
                    let wave2 = ((x * 1.7 - y * 2.6 + warp * 1.9) * std::f32::consts::TAU * 0.30).cos();
                    let fold = (wave1 * 0.62 + wave2 * 0.38).clamp(-1.0, 1.0);
                    let sheen = (fold * 0.5 + 0.5).powf(2.2);
                    let spec = smoothstep(0.55, 0.98, fold * 0.5 + 0.5).powf(1.8) * 0.48;
                    let r = 0.03 + ar * (0.14 + sheen * 0.70) + spec * (0.55 + ar * 0.45);
                    let g = 0.025 + ag * (0.12 + sheen * 0.66) + spec * (0.55 + ag * 0.45);
                    let b = 0.045 + ab * (0.16 + sheen * 0.74) + spec * (0.58 + ab * 0.42);
                    (r, g, b)
                }
                Preset::Pebbles => {
                    // Sculpted smooth obsidian/glass metaball pebbles lit from top-left.
                    const BLOBS: [(f32, f32, f32); 6] = [
                        (0.24, 0.56, 0.23),
                        (0.45, 0.54, 0.19),
                        (0.61, 0.40, 0.21),
                        (0.55, 0.72, 0.15),
                        (0.28, 0.22, 0.085),
                        (0.84, 0.74, 0.13),
                    ];
                    let x = u * aspect;
                    let y = v;
                    let mut field = 0.0f32;
                    let mut gx = 0.0f32;
                    let mut gy = 0.0f32;
                    for (bx, by, br) in BLOBS {
                        let dx = x - bx * aspect;
                        let dy = y - by;
                        let d2 = dx * dx + dy * dy + 0.0008;
                        let r2 = br * br;
                        let contrib = r2 / d2;
                        field += contrib;
                        let gscale = -2.0 * contrib / d2;
                        gx += dx * gscale;
                        gy += dy * gscale;
                    }
                    let bg_r = 0.055 + ar * 0.08 + (1.0 - v) * 0.02;
                    let bg_g = 0.072 + ag * 0.09 + (1.0 - v) * 0.025;
                    let bg_b = 0.084 + ab * 0.10 + (1.0 - v) * 0.03;
                    if field > 0.96 {
                        let edge = smoothstep(0.96, 1.08, field);
                        let gmag = (gx * gx + gy * gy).sqrt().max(0.001);
                        let nx = (gx / gmag) * (1.0 - smoothstep(1.0, 3.8, field) * 0.65);
                        let ny = (gy / gmag) * (1.0 - smoothstep(1.0, 3.8, field) * 0.65);
                        let nz = (1.0 - (nx * nx + ny * ny).min(0.95)).sqrt();
                        // Directional studio key light (-0.52, -0.62, 0.58)
                        let diff = (-nx * 0.52 - ny * 0.62 + nz * 0.58).max(0.0);
                        let spec = (-nx * 0.35 - ny * 0.45 + nz * 0.82).max(0.0).powf(18.0);
                        let pr = 0.05 + (0.14 + ar * 0.24) * diff + spec * (0.45 + ar * 0.35);
                        let pg = 0.065 + (0.17 + ag * 0.26) * diff + spec * (0.48 + ag * 0.35);
                        let pb = 0.078 + (0.19 + ab * 0.28) * diff + spec * (0.50 + ab * 0.35);
                        (
                            bg_r + (pr - bg_r) * edge,
                            bg_g + (pg - bg_g) * edge,
                            bg_b + (pb - bg_b) * edge,
                        )
                    } else {
                        // Subtle drop shadow underneath pebbles.
                        let shadow = smoothstep(0.62, 0.96, field) * 0.42;
                        (bg_r * (1.0 - shadow), bg_g * (1.0 - shadow), bg_b * (1.0 - shadow))
                    }
                }
                Preset::Contours => {
                    // Glowing topographic elevation contours over matte charcoal terrain.
                    let x = u * aspect * 3.1;
                    let y = v * 3.1;
                    let hval = fbm3(x, y);
                    let scaled = hval * 9.5;
                    let frac = (scaled - scaled.round()).abs();
                    let line = 1.0 - smoothstep(0.032, 0.072, frac);
                    let glow = (-frac * 14.0).exp() * 0.32;
                    let accent_boost = smoothstep(0.32, 0.78, hval);
                    let r = 0.042 + ar * (line * (0.35 + 0.65 * accent_boost) + glow * accent_boost);
                    let g = 0.052 + ag * (line * (0.35 + 0.65 * accent_boost) + glow * accent_boost);
                    let b = 0.058 + ab * (line * (0.35 + 0.65 * accent_boost) + glow * accent_boost);
                    (r, g, b)
                }
                Preset::Aurora => {
                    // Northern lights vertical curtains in emerald/accent + violet upper canopy + mountain silhouette.
                    let hill = 0.76 + (u * 4.6 + 0.8).sin() * 0.048 + (u * 10.5 + 1.4).cos() * 0.024;
                    if v > hill {
                        (0.014, 0.018, 0.024)
                    } else {
                        let curtain = fbm3(u * 4.2 + 0.4, v * 0.9 + 1.3);
                        let ribbon = ((u * 7.5 + curtain * 3.2).sin() * 0.5 + 0.5).powf(2.0);
                        let band_y = (-(v - 0.54).powi(2) * 18.0).exp();
                        let upper_y = (-(v - 0.28).powi(2) * 14.0).exp();
                        let shimmer = 0.6 + 0.4 * ((u * 46.0 + curtain * 8.0).sin() * 0.5 + 0.5);
                        let a_strength = ribbon * band_y * shimmer;
                        let v_strength = ribbon * upper_y * 0.72;
                        // Secondary complementary violet tint above the main accent curtain.
                        let vr = (0.48 + ar * 0.25).min(1.0);
                        let vg = (0.14 + ag * 0.15).min(1.0);
                        let vb = (0.68 + ab * 0.25).min(1.0);
                        let gx = (u * 90.0).floor() as i32;
                        let gy = (v * 52.0).floor() as i32;
                        let hval = hash2(gx, gy);
                        let star = if hval > 0.984 && v < 0.55 { ((hval - 0.984) * 45.0).min(0.65) } else { 0.0 };
                        let r = 0.020 + ar * a_strength * 0.78 + vr * v_strength * 0.52 + star;
                        let g = 0.026 + ag * a_strength * 0.86 + vg * v_strength * 0.45 + star;
                        let b = 0.044 + ab * a_strength * 0.80 + vb * v_strength * 0.58 + star;
                        (r, g, b)
                    }
                }
            };
            let idx = row_off + (px as usize) * 4;
            bgra[idx] = to_u8(b);
            bgra[idx + 1] = to_u8(g);
            bgra[idx + 2] = to_u8(r);
            bgra[idx + 3] = 255;
        }
    }
    Pixels { w, h, bgra }
}

/// Render a compact `240×140` preview thumbnail for Settings -> Wallpaper.
pub fn preview_preset(preset: Preset, accent: Option<Color>) -> Pixels {
    render_preset(preset, accent, 240, 140)
}

/// Back up the original desktop wallpaper (if not already backed up), render `preset` at the
/// primary monitor's native resolution (capped at `2560×1440` for speed/RAM), save to
/// `%LOCALAPPDATA%\Smooth\wallpaper.png`, and apply it as the Windows desktop wallpaper!
pub fn apply_preset(preset: Preset, accent: Option<Color>) -> Option<PathBuf> {
    let _ = backup_original_wallpaper();
    let (mw, mh) = crate::util::monitors()
        .into_iter()
        .next()
        .map(|m| (m.w.unsigned_abs().clamp(1280, 2560), m.h.unsigned_abs().clamp(720, 1440)))
        .unwrap_or((1920, 1080));
    let px = render_preset(preset, accent, mw, mh);
    let path = generated_wallpaper_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    image::save_png(&path, &px).ok()?;
    set(&path.to_string_lossy()).then_some(path)
}

/// Physical pixel geometry of the virtual desktop and primary monitor inside `WorkerW` client
/// coordinates. `WorkerW` spans the entire virtual desktop starting at `(virtual_x, virtual_y)`
/// in physical pixels, so any child HWND placed on a monitor at `(mon.x, mon.y)` must be placed
/// at `(mon.x - virtual_x, mon.y - virtual_y)` with `(mon.w, mon.h)` physical pixels — NEVER
/// raw DIPs and NEVER `(0, 0)` when a secondary monitor sits left/above the primary!
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerGeometry {
    /// Virtual desktop origin in screen physical pixels (`SM_XVIRTUALSCREEN`, `SM_YVIRTUALSCREEN`).
    pub virtual_x: i32,
    pub virtual_y: i32,
    /// Full virtual desktop dimensions in physical pixels (`SM_CXVIRTUALSCREEN`, `SM_CYVIRTUALSCREEN`).
    pub virtual_w: i32,
    pub virtual_h: i32,
    /// Primary monitor rect relative to `WorkerW`'s top-left client origin (in physical pixels).
    pub primary_rel_x: i32,
    pub primary_rel_y: i32,
    pub primary_w: i32,
    pub primary_h: i32,
}

impl WorkerGeometry {
    /// Convert a screen-space physical monitor rect `(x, y, w, h)` into `WorkerW` child client
    /// coordinates `(rel_x, rel_y, w, h)`.
    pub const fn monitor_in_worker(&self, mon_x: i32, mon_y: i32, mon_w: i32, mon_h: i32) -> (i32, i32, i32, i32) {
        (mon_x - self.virtual_x, mon_y - self.virtual_y, mon_w, mon_h)
    }
}

/// Query exact physical pixel geometry for `WorkerW` and the primary monitor (DPI-aware physical
/// pixels via `GetSystemMetrics` + `EnumDisplayMonitors`, never DIPs!).
pub fn worker_geometry() -> WorkerGeometry {
    let (vx, vy, vw, vh) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
        )
    };
    let monitors = crate::util::monitors();
    let primary = monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first());
    let (px, py, pw, ph) = primary.map_or((vx, vy, vw, vh), |m| (m.x, m.y, m.w.max(1), m.h.max(1)));
    WorkerGeometry {
        virtual_x: vx,
        virtual_y: vy,
        virtual_w: vw,
        virtual_h: vh,
        primary_rel_x: px - vx,
        primary_rel_y: py - vy,
        primary_w: pw,
        primary_h: ph,
    }
}

/// Return the primary monitor's exact physical resolution `(phys_w, phys_h)` (e.g. `2560x1440` or
/// `3840x2160` at 150%/200% DPI — NEVER scaled down by DPI!).
pub fn primary_physical_size() -> (u32, u32) {
    let g = worker_geometry();
    (g.primary_w.unsigned_abs().max(640), g.primary_h.unsigned_abs().max(360))
}

/// Locate the Windows desktop `WorkerW` host window positioned behind `SHELLDLL_DefView` (the
/// desktop icons) so a DirectComposition live wallpaper can render behind desktop icons cleanly!
pub fn find_desktop_worker_w() -> Option<HWND> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok()?;
        let mut _res = 0usize;
        // Ask Explorer to spawn/ensure the desktop WorkerW split layer behind SHELLDLL_DefView.
        let _ = SendMessageTimeoutW(progman, 0x052C, WPARAM(0x0000_000D), LPARAM(0x0000_0001), SMTO_NORMAL, 1000, Some(&mut _res));

        let mut worker: HWND = HWND::default();
        unsafe extern "system" fn enum_cb(top: HWND, lparam: LPARAM) -> BOOL {
            unsafe {
                if FindWindowExW(Some(top), None, w!("SHELLDLL_DefView"), None).is_ok() {
                    if let Ok(next_worker) = FindWindowExW(None, Some(top), w!("WorkerW"), None) {
                        *(lparam.0 as *mut HWND) = next_worker;
                        return BOOL(0);
                    }
                }
                BOOL(1)
            }
        }
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut worker as *mut HWND as isize));
        if !worker.0.is_null() {
            return Some(worker);
        }
        // Windows 11 24H2+ fallback: WorkerW can sit as a direct child of Progman behind SHELLDLL_DefView.
        if let Ok(child) = FindWindowExW(Some(progman), None, w!("WorkerW"), None) {
            if !child.0.is_null() {
                return Some(child);
            }
        }
        None
    }
}

/// Encode straight 32-bit RGBA pixels (`rgba.len() == w * h * 4`) to a crisp PNG inside
/// `%LOCALAPPDATA%\Lumo\wallpapers\<name>.png`, back up the user's original desktop wallpaper,
/// and apply it as the active Windows desktop wallpaper via `SystemParametersInfoW`.
pub fn save_rgba_as_wallpaper(rgba: &[u8], w: u32, h: u32, name: &str) -> std::result::Result<PathBuf, String> {
    let expected = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    if w == 0 || h == 0 || rgba.len() < expected {
        return Err("Invalid RGBA wallpaper buffer dimensions".into());
    }
    let _ = backup_original_wallpaper();
    let dir = crate::util::data_dir().join("wallpapers");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create wallpapers dir: {e}"))?;
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' })
        .collect();
    let stem = if clean.is_empty() { "lumo-wall".to_string() } else { clean };
    let path = dir.join(format!("{stem}.png"));

    // Convert RGBA -> premultiplied BGRA expected by `image::save_png`.
    let mut bgra = Vec::with_capacity(expected);
    for px in rgba[..expected].as_chunks::<4>().0 {
        let a = px[3] as u32;
        bgra.push(((px[2] as u32 * a) / 255) as u8);
        bgra.push(((px[1] as u32 * a) / 255) as u8);
        bgra.push(((px[0] as u32 * a) / 255) as u8);
        bgra.push(px[3]);
    }
    image::save_png(&path, &Pixels { w, h, bgra }).map_err(|e| format!("Could not encode PNG wallpaper: {e}"))?;
    if !set(&path.to_string_lossy()) {
        return Err("Windows rejected SPI_SETDESKWALLPAPER".into());
    }
    Ok(path)
}

/// Pictures to choose from: next to the current one, in Pictures\Wallpapers, and the ones that come with Windows.
pub fn choices(max: usize) -> Vec<String> {
    let mut dirs = vec![];
    if let Picture::File(f) = current(0, 0) {
        dirs.extend(std::path::Path::new(&f).parent().filter(|p| !p.ends_with("Themes")).map(|p| p.to_path_buf()));
    }
    if let Some(h) = std::env::var_os("USERPROFILE") {
        dirs.push(std::path::Path::new(&h).join(r"Pictures\Wallpapers"));
    }
    if let Some(w) = std::env::var_os("WINDIR") {
        let web = std::path::Path::new(&w).join(r"Web\Wallpaper");
        dirs.extend(std::fs::read_dir(web).into_iter().flatten().flatten().map(|d| d.path()));
    }
    let mut out: Vec<String> = vec![];
    for d in dirs {
        let mut v: Vec<_> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| ["jpg", "jpeg", "png", "bmp", "webp", "jxl"].contains(&e.to_string_lossy().to_lowercase().as_str())))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        v.sort();
        for p in v {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out.truncate(max);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_six_procedural_presets_with_distinct_pixels() {
        let mut hashes = std::collections::HashSet::new();
        for preset in Preset::ALL {
            assert_eq!(Preset::from_id(preset.id()), Some(preset));
            let px = preview_preset(preset, None);
            assert_eq!((px.w, px.h), (240, 140));
            assert_eq!(px.bgra.len(), 240 * 140 * 4);
            // Every preset must be opaque and have non-trivial tonal variance.
            assert!(px.bgra.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
            let min_luma = px.bgra.as_chunks::<4>().0.iter().map(|p| p[0].max(p[1]).max(p[2])).min().unwrap();
            let max_luma = px.bgra.as_chunks::<4>().0.iter().map(|p| p[0].max(p[1]).max(p[2])).max().unwrap();
            assert!(max_luma - min_luma >= 30, "{preset:?} looks flat: {min_luma}..{max_luma}");
            let sum = crate::util::sha256(&px.bgra);
            assert!(hashes.insert(sum), "{preset:?} produced duplicate pixels");
        }
        // Custom accent changes the output cleanly.
        let a = preview_preset(Preset::Horizon, Some(lumo_core::color::rgb(0x38BDF8)));
        let b = preview_preset(Preset::Horizon, Some(lumo_core::color::rgb(0xFB7A5A)));
        assert_ne!(a.bgra, b.bgra);
    }

    #[test]
    fn worker_geometry_converts_multi_monitor_physical_origin_cleanly() {
        // Secondary monitor sits at (-1920, 0) to the left of a 2560x1440 primary at (0, 0).
        let g = WorkerGeometry {
            virtual_x: -1920,
            virtual_y: 0,
            virtual_w: 4480,
            virtual_h: 1440,
            primary_rel_x: 1920,
            primary_rel_y: 0,
            primary_w: 2560,
            primary_h: 1440,
        };
        assert_eq!(g.monitor_in_worker(0, 0, 2560, 1440), (1920, 0, 2560, 1440));
        assert_eq!(g.monitor_in_worker(-1920, 0, 1920, 1080), (0, 0, 1920, 1080));
        let live_g = worker_geometry();
        assert!(live_g.primary_w >= 320 && live_g.primary_h >= 240);
        assert!(live_g.virtual_w >= live_g.primary_w && live_g.virtual_h >= live_g.primary_h);
    }
}
