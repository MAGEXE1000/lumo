//! Where pictures come from. A key is an app id, a path, or one of these prefixes.
use lumo_platform::image::Pixels;
use lumo_platform::{apps, image, wins};
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

/// Pixels of an app icon; depends on how fine the screens are.
pub static SIZE: AtomicI32 = AtomicI32::new(64);

/// Pictures that came with notifications.
pub const FACE: &str = "face:";

/// Pictures to look at closely: only a few of them are kept.
pub const BIG: &str = "big:";

/// Lazily rendered procedural wallpaper preview (`wallpreset:<preset_id>:<#rrggbb>`).
pub const WALL_PRESET: &str = "wallpreset:";

/// Real installed executable icon for an integrated AI/Vault brand (`brand:<name>`).
pub const BRAND: &str = "brand:";

/// High-resolution 4× supersampled mail provider brand badge (`mailbrand:<gmail|outlook|proton|yahoo|icloud|fastmail|imap>`).
pub const MAIL_BRAND: &str = "mailbrand:";

/// Slow; runs on a worker thread. `window` is one of the app's, if it has any.
pub fn load(key: &str, window: Option<isize>) -> Option<Pixels> {
    if let Some(slug) = key.strip_prefix(MAIL_BRAND) {
        return Some(render_mail_brand(slug));
    }
    if let Some(name) = key.strip_prefix(BRAND) {
        let exe = lumo_platform::ai_accounts::resolve_brand_exe(name)?;
        let px = SIZE.load(Relaxed).max(64);
        return apps::icon_for_app(&exe.to_string_lossy(), px);
    }
    if let Some(rest) = key.strip_prefix(WALL_PRESET) {
        let (preset_id, hex) = rest.split_once(':').unwrap_or((rest, ""));
        let preset = lumo_platform::wallpaper::Preset::from_id(preset_id)?;
        let accent = lumo_core::color::Color::parse(hex);
        return Some(lumo_platform::wallpaper::preview_preset(preset, accent));
    }
    if let Some(p) = key.strip_prefix("preview:") {
        return apps::preview(p, 256);
    }
    if let Some(p) = key.strip_prefix(BIG) {
        return image::load(p, crate::jobs::BIG).ok().or_else(|| apps::preview(p, 256));
    }
    if let Some(p) = key.strip_prefix("wall:") {
        return image::load(p, 280).ok();
    }
    if let Some(p) = key.strip_prefix(FACE) {
        return image::load(p, 128).ok();
    }
    if key.starts_with("tray:") || key.is_empty() {
        return None;
    }
    let ext = std::path::Path::new(key).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // An icon chosen by the user.
    if key.contains(":\\") && ["png", "jpg", "jpeg", "ico", "webp", "bmp"].contains(&ext.as_str()) {
        return image::load(key, 96).ok();
    }
    let px = SIZE.load(Relaxed).max(64);
    // Prefer crisp direct executable/UWP/shortcut icon extraction; fall back to window HICON only
    // when the binary/package itself has no embedded icon.
    if let Some(p) = apps::icon_for_app(key, px) {
        return Some(p);
    }
    if ext == "exe" && key.contains(":\\") {
        if let Some(p) = window.and_then(wins::icon) {
            return Some(p);
        }
    }
    apps::sender_icon(key)
}

/// Pure-Rust 4× supersampled `128×128` premultiplied BGRA mail provider brand icon renderer.
/// Produces razor-sharp anti-aliased logos for Gmail, Outlook, Proton Mail, Yahoo, iCloud,
/// Fastmail, and generic IMAP notifications without any external files or runtime network fetches.
pub fn render_mail_brand(slug: &str) -> Pixels {
    const OUT: usize = 128;
    const SS: usize = 2; // 256×256 supersampled down to 128×128 (4× box filter!)
    const HI: usize = OUT * SS;
    let s = slug.trim().to_ascii_lowercase();

    #[inline]
    fn rgb(hex: u32) -> [f32; 3] {
        [((hex >> 16) & 0xFF) as f32 / 255.0, ((hex >> 8) & 0xFF) as f32 / 255.0, (hex & 0xFF) as f32 / 255.0]
    }
    #[inline]
    fn over(dst: &mut [f32; 4], src: [f32; 3], alpha: f32) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.001 {
            return;
        }
        let inv = 1.0 - a;
        dst[0] = src[0] * a + dst[0] * inv;
        dst[1] = src[1] * a + dst[1] * inv;
        dst[2] = src[2] * a + dst[2] * inv;
        dst[3] = a + dst[3] * inv;
    }
    #[inline]
    fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
        let dx = (px - cx).abs() - (hw - r);
        let dy = (py - cy).abs() - (hh - r);
        (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - r
    }
    #[inline]
    fn sd_seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
        let (pax, pay) = (px - ax, py - ay);
        let (bax, bay) = (bx - ax, by - ay);
        let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(1e-6)).clamp(0.0, 1.0);
        (pax - bax * h).hypot(pay - bay * h)
    }
    #[inline]
    fn sd_circle(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
        (px - cx).hypot(py - cy) - r
    }
    #[inline]
    fn cov(d: f32, aa: f32) -> f32 {
        (0.5 - d / aa).clamp(0.0, 1.0)
    }

    let mut bgra = vec![0u8; OUT * OUT * 4];
    for oy in 0..OUT {
        for ox in 0..OUT {
            let mut acc = [0.0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let u = ((ox * SS + sx) as f32 + 0.5) / HI as f32;
                    let v = ((oy * SS + sy) as f32 + 0.5) / HI as f32;
                    let mut p = [0.0f32; 4];
                    let card = sd_round_box(u, v, 0.5, 0.5, 0.46, 0.46, 0.21);
                    let card_a = cov(card, 0.008);
                    if card_a <= 0.0 {
                        continue;
                    }
                    match s.as_str() {
                        "gmail" => {
                            // Clean white rounded squircle + authentic 4-color Google M!
                            over(&mut p, rgb(0xFFFFFF), 1.0);
                            // Blue left pillar
                            let bl = sd_round_box(u, v, 0.235, 0.54, 0.068, 0.215, 0.032);
                            over(&mut p, rgb(0x4285F4), cov(bl, 0.008));
                            // Green right pillar
                            let gr = sd_round_box(u, v, 0.765, 0.54, 0.068, 0.215, 0.032);
                            over(&mut p, rgb(0x34A853), cov(gr, 0.008));
                            // Red V center strokes
                            let r1 = sd_seg(u, v, 0.235, 0.34, 0.50, 0.55) - 0.068;
                            let r2 = sd_seg(u, v, 0.50, 0.55, 0.765, 0.34) - 0.068;
                            over(&mut p, rgb(0xEA4335), cov(r1.min(r2), 0.008));
                            // Crimson left shoulder cap
                            let cl = sd_circle(u, v, 0.235, 0.34, 0.068);
                            over(&mut p, rgb(0xC5221F), cov(cl, 0.008));
                            // Yellow right shoulder cap
                            let yl = sd_circle(u, v, 0.765, 0.34, 0.068);
                            over(&mut p, rgb(0xFBBC04), cov(yl, 0.008));
                            // Crisp subtle outer bevel so white squircle reads cleanly on light themes too
                            let ring = (card.abs() - 0.006).max(0.0);
                            if card > -0.022 {
                                over(&mut p, rgb(0xD8DCE3), cov(ring, 0.008) * 0.55);
                            }
                        }
                        "outlook" => {
                            let base = [0.0, 0.47 - v * 0.14, 0.83 - v * 0.18];
                            over(&mut p, base, 1.0);
                            // Right light-blue envelope body
                            let env = sd_round_box(u, v, 0.57, 0.50, 0.26, 0.20, 0.035);
                            over(&mut p, rgb(0x28A8EA), cov(env, 0.008));
                            // Flap fold
                            let fl = sd_seg(u, v, 0.34, 0.36, 0.57, 0.54) - 0.014;
                            let fr = sd_seg(u, v, 0.57, 0.54, 0.80, 0.36) - 0.014;
                            over(&mut p, rgb(0x0B5CAD), cov(fl.min(fr), 0.008) * 0.65);
                            // Left dark-blue O tile
                            let tile = sd_round_box(u, v, 0.34, 0.50, 0.18, 0.22, 0.04);
                            over(&mut p, rgb(0x0364B8), cov(tile, 0.008));
                            let o_outer = sd_circle(u, v, 0.34, 0.50, 0.105);
                            let o_inner = sd_circle(u, v, 0.34, 0.50, 0.058);
                            over(&mut p, rgb(0xFFFFFF), cov(o_outer, 0.008) * (1.0 - cov(o_inner, 0.008)));
                        }
                        "proton" => {
                            // Proton Mail violet gradient + clean folded envelope
                            let c0 = rgb(0x6D4AFF);
                            let c1 = rgb(0x9E7BFF);
                            let t = ((u + v) * 0.5).clamp(0.0, 1.0);
                            over(&mut p, [c0[0] + (c1[0] - c0[0]) * t, c0[1] + (c1[1] - c0[1]) * t, c0[2] + (c1[2] - c0[2]) * t], 1.0);
                            let env = sd_round_box(u, v, 0.50, 0.52, 0.29, 0.21, 0.045);
                            over(&mut p, rgb(0xFFFFFF), cov(env, 0.008));
                            let v1 = sd_seg(u, v, 0.24, 0.36, 0.50, 0.56) - 0.022;
                            let v2 = sd_seg(u, v, 0.50, 0.56, 0.76, 0.36) - 0.022;
                            over(&mut p, rgb(0x6D4AFF), cov(v1.min(v2), 0.008));
                            let fold = sd_seg(u, v, 0.50, 0.56, 0.76, 0.70) - 0.015;
                            over(&mut p, rgb(0xC4B5FD), cov(fold, 0.008) * 0.7);
                        }
                        "yahoo" => {
                            over(&mut p, rgb(0x6001D2), 1.0);
                            // Crisp "y!"
                            let y1 = sd_seg(u, v, 0.24, 0.34, 0.42, 0.58) - 0.048;
                            let y2 = sd_seg(u, v, 0.58, 0.34, 0.33, 0.76) - 0.048;
                            let ex = sd_seg(u, v, 0.73, 0.26, 0.69, 0.56) - 0.046;
                            let dot = sd_circle(u, v, 0.68, 0.68, 0.048);
                            over(&mut p, rgb(0xFFFFFF), cov(y1.min(y2).min(ex).min(dot), 0.008));
                        }
                        "icloud" => {
                            let c0 = rgb(0x38BDF8);
                            let c1 = rgb(0x0284C7);
                            over(&mut p, [c0[0] + (c1[0] - c0[0]) * v, c0[1] + (c1[1] - c0[1]) * v, c0[2] + (c1[2] - c0[2]) * v], 1.0);
                            let cl = sd_circle(u, v, 0.33, 0.57, 0.13)
                                .min(sd_circle(u, v, 0.48, 0.46, 0.16))
                                .min(sd_circle(u, v, 0.65, 0.55, 0.145))
                                .min(sd_round_box(u, v, 0.49, 0.61, 0.22, 0.09, 0.045));
                            over(&mut p, rgb(0xFFFFFF), cov(cl, 0.008));
                        }
                        "fastmail" => {
                            over(&mut p, rgb(0x1E3A8A), 1.0);
                            let f_v = sd_round_box(u, v, 0.36, 0.50, 0.06, 0.26, 0.025);
                            let f_t = sd_round_box(u, v, 0.52, 0.30, 0.20, 0.06, 0.025);
                            let f_m = sd_round_box(u, v, 0.49, 0.49, 0.16, 0.055, 0.025);
                            over(&mut p, rgb(0xFACC15), cov(f_t, 0.008));
                            over(&mut p, rgb(0xFFFFFF), cov(f_v.min(f_m), 0.008));
                        }
                        _ => {
                            over(&mut p, rgb(0x1E293B), 1.0);
                            let env = sd_round_box(u, v, 0.50, 0.51, 0.29, 0.21, 0.04);
                            over(&mut p, rgb(0x38BDF8), cov(env, 0.008));
                            let v1 = sd_seg(u, v, 0.24, 0.36, 0.50, 0.55) - 0.022;
                            let v2 = sd_seg(u, v, 0.50, 0.55, 0.76, 0.36) - 0.022;
                            over(&mut p, rgb(0x0F172A), cov(v1.min(v2), 0.008));
                        }
                    }
                    // Apply squircle mask cleanly
                    for k in 0..4 {
                        acc[k] += p[k] * card_a;
                    }
                }
            }
            let inv = 1.0 / (SS * SS) as f32;
            let (r, g, b, a) = (
                (acc[0] * inv * 255.0).round().clamp(0.0, 255.0) as u8,
                (acc[1] * inv * 255.0).round().clamp(0.0, 255.0) as u8,
                (acc[2] * inv * 255.0).round().clamp(0.0, 255.0) as u8,
                (acc[3] * inv * 255.0).round().clamp(0.0, 255.0) as u8,
            );
            let idx = (oy * OUT + ox) * 4;
            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = a;
        }
    }
    Pixels { w: OUT as u32, h: OUT as u32, bgra }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_distinct_high_res_mail_brand_icons() {
        let mut signatures = Vec::new();
        for slug in ["gmail", "outlook", "proton", "yahoo", "icloud", "fastmail", "imap"] {
            let px = render_mail_brand(slug);
            assert_eq!((px.w, px.h), (128, 128));
            assert_eq!(px.bgra.len(), 128 * 128 * 4);
            // Center pixel must be fully opaque!
            let c = (64 * 128 + 64) * 4;
            assert!(px.bgra[c + 3] > 240, "{slug} center alpha should be opaque");
            // Top-left corner outside squircle must be transparent!
            assert_eq!(px.bgra[3], 0, "{slug} corner should be transparent");
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for &b in &px.bgra {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
            signatures.push(h);
        }
        signatures.sort();
        signatures.dedup();
        assert_eq!(signatures.len(), 7, "all 7 mail brand icons must be visually distinct");
    }
}
