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

/// Slow; runs on a worker thread. `window` is one of the app's, if it has any.
pub fn load(key: &str, window: Option<isize>) -> Option<Pixels> {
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
