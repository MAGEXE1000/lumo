//! Colours: the accent taken from the wallpaper and the palettes built from it.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

pub const fn rgb(hex: u32) -> Color {
    Color { r: ((hex >> 16) & 255) as f32 / 255.0, g: ((hex >> 8) & 255) as f32 / 255.0, b: (hex & 255) as f32 / 255.0, a: 1.0 }
}

impl Color {
    pub const WHITE: Color = rgb(0xffffff);
    pub const BLACK: Color = rgb(0);
    pub const fn alpha(self, a: f32) -> Color {
        Color { a, ..self }
    }
    pub fn mix(self, o: Color, t: f32) -> Color {
        let m = |a: f32, b: f32| a + (b - a) * t;
        Color { r: m(self.r, o.r), g: m(self.g, o.g), b: m(self.b, o.b), a: m(self.a, o.a) }
    }
    pub fn luminance(self) -> f32 {
        let f = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(self.r) + 0.7152 * f(self.g) + 0.0722 * f(self.b)
    }
    pub fn contrast(self, o: Color) -> f32 {
        let (a, b) = (self.luminance(), o.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    pub fn hsl(self) -> (f32, f32, f32) {
        let (mx, mn) = (self.r.max(self.g).max(self.b), self.r.min(self.g).min(self.b));
        let (l, d) = ((mx + mn) / 2.0, mx - mn);
        if d < 1e-5 {
            return (0.0, 0.0, l);
        }
        let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
        let h = if mx == self.r {
            ((self.g - self.b) / d).rem_euclid(6.0)
        } else if mx == self.g {
            (self.b - self.r) / d + 2.0
        } else {
            (self.r - self.g) / d + 4.0
        };
        (h * 60.0, s.min(1.0), l)
    }
    pub fn from_hsl(h: f32, s: f32, l: f32) -> Color {
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let hp = h.rem_euclid(360.0) / 60.0;
        let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
        let (r, g, b) = match hp as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = l - c / 2.0;
        Color { r: r + m, g: g + m, b: b + m, a: 1.0 }
    }
    pub fn hex(self) -> String {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02x}{:02x}{:02x}", q(self.r), q(self.g), q(self.b))
    }
    pub fn parse(s: &str) -> Option<Color> {
        let h = s.trim().trim_start_matches('#');
        (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten().map(rgb)
    }
}

/// The hue covering the most of an image, weighted towards colours that read as colours.
/// `None` for a grey image.
pub fn accent(rgba: &[u8]) -> Option<Color> {
    let mut w = [0f32; 36];
    let mut sum = [(0f32, 0f32, 0f32); 36];
    let mut n = 0f32;
    for p in rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 128) {
        let c = Color { r: p[0] as f32 / 255.0, g: p[1] as f32 / 255.0, b: p[2] as f32 / 255.0, a: 1.0 };
        let (h, s, l) = c.hsl();
        n += 1.0;
        let k = s * (1.0 - (2.0 * l - 1.0).abs()).powf(0.7);
        if k < 0.06 {
            continue;
        }
        let i = (h / 10.0) as usize % 36;
        w[i] += k;
        sum[i].0 += c.r * k;
        sum[i].1 += c.g * k;
        sum[i].2 += c.b * k;
    }
    let smooth = |i: usize| w[i] + 0.6 * (w[(i + 1) % 36] + w[(i + 35) % 36]);
    let i = (0..36).max_by(|&a, &b| smooth(a).total_cmp(&smooth(b)))?;
    if w[i] < n * 0.004 || w[i] == 0.0 {
        return None;
    }
    let c = Color { r: sum[i].0 / w[i], g: sum[i].1 / w[i], b: sum[i].2 / w[i], a: 1.0 };
    Some(vivid(c))
}

/// Fast sampled dominant chromatic hue from premultiplied (or straight) BGRA icon pixels.
/// Ignores transparent, near-white, near-black, and neutral-gray pixels so notification ambient
/// left-to-right card tints feel lush, accurate, and never muddy. Returns `None` for achromatic icons.
pub fn dominant_color_bgra(w: u32, h: u32, bgra: &[u8]) -> Option<Color> {
    let total = (w as usize).checked_mul(h as usize)?;
    if total == 0 || bgra.len() < total * 4 {
        return None;
    }
    let sx = (w / 32).max(1) as usize;
    let sy = (h / 32).max(1) as usize;
    let mut weights = [0f32; 36];
    let mut sum = [(0f32, 0f32, 0f32); 36];
    let mut opaque = 0f32;
    let mut chromatic = 0f32;
    let stride = w as usize;
    for y in (0..h as usize).step_by(sy) {
        let row = y * stride;
        for x in (0..stride).step_by(sx) {
            let off = (row + x) * 4;
            let a = bgra[off + 3];
            if a < 96 {
                continue;
            }
            opaque += 1.0;
            let af = a as f32 / 255.0;
            // Unpremultiply cleanly (clamping handles straight BGRA identically when a == 255).
            let r = (bgra[off + 2] as f32 / 255.0 / af).clamp(0.0, 1.0);
            let g = (bgra[off + 1] as f32 / 255.0 / af).clamp(0.0, 1.0);
            let b = (bgra[off] as f32 / 255.0 / af).clamp(0.0, 1.0);
            let c = Color { r, g, b, a: 1.0 };
            let (hue, sat, lum) = c.hsl();
            if sat < 0.18 || !(0.10..=0.90).contains(&lum) {
                continue;
            }
            let k = sat * sat.sqrt() * (1.0 - (2.0 * lum - 1.0).abs()).powf(0.65);
            if k < 0.04 {
                continue;
            }
            chromatic += k;
            let bin = (hue / 10.0) as usize % 36;
            weights[bin] += k;
            sum[bin].0 += r * k;
            sum[bin].1 += g * k;
            sum[bin].2 += b * k;
        }
    }
    if opaque <= 0.0 || chromatic < opaque * 0.015 {
        return None;
    }
    let smooth = |i: usize| weights[i] + 0.55 * (weights[(i + 1) % 36] + weights[(i + 35) % 36]);
    let best = (0..36).max_by(|&a, &b| smooth(a).total_cmp(&smooth(b)))?;
    if weights[best] <= 0.0 {
        return None;
    }
    let avg = Color {
        r: sum[best].0 / weights[best],
        g: sum[best].1 / weights[best],
        b: sum[best].2 / weights[best],
        a: 1.0,
    };
    let (hue, sat, lum) = avg.hsl();
    Some(Color::from_hsl(hue, sat.clamp(0.45, 0.86), lum.clamp(0.42, 0.58)))
}

/// High-contrast foreground ink (`#0A0A0D` obsidian or `#FFFFFF` white) guaranteed legible on `bg`.
pub fn ink_on(bg: Color) -> Color {
    let dark_ink = rgb(0x0a0a0d);
    if bg.contrast(dark_ink) >= bg.contrast(Color::WHITE) {
        dark_ink
    } else {
        Color::WHITE
    }
}

/// Same hue, in the range where it works as an accent on dark and light glass.
pub fn vivid(c: Color) -> Color {
    let (h, s, l) = c.hsl();
    readable(Color::from_hsl(h, s.clamp(0.55, 0.85), l.clamp(0.58, 0.68)))
}
/// Same colour, only lighter where it would be lost on dark glass. A grey one stays grey.
pub fn readable(mut out: Color) -> Color {
    // Blues and violets look darker than their lightness says.
    for _ in 0..8 {
        if out.contrast(rgb(0x131318)) >= 5.0 {
            break;
        }
        out = out.mix(Color::WHITE, 0.08);
    }
    out
}

/// Curated full-surface flagship visual themes (`Monochrome`, `Pure black`, `Ocean`, `Sunset`,
/// `Silk`, `Aurora`, `Forest`, `Pebbles`, `Ember`). Every control across the entire app derives
/// from the active theme's unified surface palette + accent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorTheme {
    Monochrome,
    #[default]
    PureBlack,
    #[serde(alias = "glacier")]
    Ocean,
    #[serde(alias = "crimson")]
    Sunset,
    #[serde(alias = "amethyst")]
    Silk,
    #[serde(alias = "emerald")]
    Aurora,
    #[serde(alias = "lime")]
    Forest,
    Pebbles,
    #[serde(alias = "amber")]
    Ember,
}

impl ColorTheme {
    /// Legacy v2/v3 variant aliases preserved so downstream crates compile cleanly during migration.
    #[allow(non_upper_case_globals)]
    pub const Glacier: ColorTheme = ColorTheme::Ocean;
    #[allow(non_upper_case_globals)]
    pub const Emerald: ColorTheme = ColorTheme::Aurora;
    #[allow(non_upper_case_globals)]
    pub const Amethyst: ColorTheme = ColorTheme::Silk;
    #[allow(non_upper_case_globals)]
    pub const Amber: ColorTheme = ColorTheme::Ember;
    #[allow(non_upper_case_globals)]
    pub const Crimson: ColorTheme = ColorTheme::Sunset;
    #[allow(non_upper_case_globals)]
    pub const Lime: ColorTheme = ColorTheme::Forest;

    pub const ALL: &'static [ColorTheme] = &[
        ColorTheme::Monochrome,
        ColorTheme::PureBlack,
        ColorTheme::Ocean,
        ColorTheme::Sunset,
        ColorTheme::Silk,
        ColorTheme::Aurora,
        ColorTheme::Forest,
        ColorTheme::Pebbles,
        ColorTheme::Ember,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            ColorTheme::Monochrome => "Monochrome",
            ColorTheme::PureBlack => "Pure black",
            ColorTheme::Ocean => "Ocean",
            ColorTheme::Sunset => "Sunset",
            ColorTheme::Silk => "Silk",
            ColorTheme::Aurora => "Aurora",
            ColorTheme::Forest => "Forest",
            ColorTheme::Pebbles => "Pebbles",
            ColorTheme::Ember => "Ember",
        }
    }

    /// Plain-English description shown below each theme card so users immediately understand
    /// both the surface tone and accent palette.
    pub const fn subtitle(self) -> &'static str {
        match self {
            ColorTheme::Monochrome => "Pure white & black",
            ColorTheme::PureBlack => "Black with sky blue",
            ColorTheme::Ocean => "Deep navy & cyan",
            ColorTheme::Sunset => "Warm brown & coral",
            ColorTheme::Silk => "Deep violet & lilac",
            ColorTheme::Aurora => "Pine & emerald",
            ColorTheme::Forest => "Moss & lime",
            ColorTheme::Pebbles => "Cool slate & ice",
            ColorTheme::Ember => "Charcoal & amber",
        }
    }

    /// Signature unified accent colour for every toggle, active tile, ring, slider, and focus
    /// highlight in this theme (dark and light variants both guaranteed >= 4.5:1 contrast).
    pub const fn accent(self, dark: bool) -> Color {
        match (self, dark) {
            (ColorTheme::Monochrome, true) => rgb(0xffffff),
            (ColorTheme::Monochrome, false) => rgb(0x141418),
            (ColorTheme::PureBlack, true) => rgb(0x38bdf8),
            (ColorTheme::PureBlack, false) => rgb(0x0369a1),
            (ColorTheme::Ocean, true) => rgb(0x38bdf8),
            (ColorTheme::Ocean, false) => rgb(0x026aa2),
            (ColorTheme::Sunset, true) => rgb(0xfb7a5a),
            (ColorTheme::Sunset, false) => rgb(0xc2410c),
            (ColorTheme::Silk, true) => rgb(0xa78bfa),
            (ColorTheme::Silk, false) => rgb(0x6d28d9),
            (ColorTheme::Aurora, true) => rgb(0x34d399),
            (ColorTheme::Aurora, false) => rgb(0x047857),
            (ColorTheme::Forest, true) => rgb(0xa3e635),
            (ColorTheme::Forest, false) => rgb(0x3f6212),
            (ColorTheme::Pebbles, true) => rgb(0xe2e8f0),
            (ColorTheme::Pebbles, false) => rgb(0x334155),
            (ColorTheme::Ember, true) => rgb(0xfbbf24),
            (ColorTheme::Ember, false) => rgb(0xb45309),
        }
    }

    /// Curated dark surface palette `(solid, card, track, well, raised)` for each theme.
    const fn dark_surfaces(self) -> (Color, Color, Color, Color, Color) {
        match self {
            ColorTheme::Monochrome => (rgb(0x0c0c0f), rgb(0x16161b), rgb(0x2a2a30), rgb(0x121216), rgb(0x32323a)),
            ColorTheme::PureBlack => (rgb(0x0d0d10), rgb(0x17171c), rgb(0x25252c), rgb(0x131317), rgb(0x2f2f38)),
            ColorTheme::Ocean => (rgb(0x0d1826), rgb(0x162438), rgb(0x223650), rgb(0x111e2f), rgb(0x2b4363)),
            ColorTheme::Sunset => (rgb(0x1c1310), rgb(0x291c17), rgb(0x3c2922), rgb(0x221713), rgb(0x4a332a)),
            ColorTheme::Silk => (rgb(0x151226), rgb(0x201b38), rgb(0x302952), rgb(0x1a162f), rgb(0x3c3466)),
            ColorTheme::Aurora => (rgb(0x0d1e1c), rgb(0x142b28), rgb(0x1f403c), rgb(0x102421), rgb(0x28514c)),
            ColorTheme::Forest => (rgb(0x121c14), rgb(0x1b291e), rgb(0x293d2d), rgb(0x162218), rgb(0x344d39)),
            ColorTheme::Pebbles => (rgb(0x182026), rgb(0x222d35), rgb(0x32414c), rgb(0x1c262d), rgb(0x3d4f5c)),
            ColorTheme::Ember => (rgb(0x1a140f), rgb(0x261e16), rgb(0x382c21), rgb(0x201812), rgb(0x473829)),
        }
    }

    /// Curated light surface palette `(solid, card)` for each theme.
    const fn light_surfaces(self) -> (Color, Color) {
        match self {
            ColorTheme::Monochrome => (rgb(0xf6f7f9), rgb(0xffffff)),
            ColorTheme::PureBlack => (rgb(0xf4f5f7), rgb(0xffffff)),
            ColorTheme::Ocean => (rgb(0xf0f5fa), rgb(0xffffff)),
            ColorTheme::Sunset => (rgb(0xfaf3ef), rgb(0xffffff)),
            ColorTheme::Silk => (rgb(0xf4f2fa), rgb(0xffffff)),
            ColorTheme::Aurora => (rgb(0xedf7f5), rgb(0xffffff)),
            ColorTheme::Forest => (rgb(0xf2f7ef), rgb(0xffffff)),
            ColorTheme::Pebbles => (rgb(0xf1f5f8), rgb(0xffffff)),
            ColorTheme::Ember => (rgb(0xf9f4ec), rgb(0xffffff)),
        }
    }

    /// Rich top-to-bottom theme swatch gradient `(top, bottom)` for Settings -> Look preview cards.
    pub const fn card_gradient(self, dark: bool) -> (Color, Color) {
        match (self, dark) {
            (ColorTheme::Monochrome, true) => (rgb(0x242426), rgb(0x0b0b0d)),
            (ColorTheme::PureBlack, true) => (rgb(0x121318), rgb(0x08080b)),
            (ColorTheme::Ocean, true) => (rgb(0x2d486e), rgb(0x142134)),
            (ColorTheme::Sunset, true) => (rgb(0x7c4430), rgb(0x2c1812)),
            (ColorTheme::Silk, true) => (rgb(0x52408a), rgb(0x1e183a)),
            (ColorTheme::Aurora, true) => (rgb(0x1f6e5e), rgb(0x0e2a24)),
            (ColorTheme::Forest, true) => (rgb(0x3b6342), rgb(0x152718)),
            (ColorTheme::Pebbles, true) => (rgb(0x3e525f), rgb(0x1a252d)),
            (ColorTheme::Ember, true) => (rgb(0x754e2b), rgb(0x2a1c10)),
            (ColorTheme::Monochrome, false) => (rgb(0xfafafa), rgb(0xe4e4e7)),
            (ColorTheme::PureBlack, false) => (rgb(0xf8f9fb), rgb(0xe7e9ef)),
            (ColorTheme::Ocean, false) => (rgb(0xe8f2fc), rgb(0xd4e5f7)),
            (ColorTheme::Sunset, false) => (rgb(0xfdeee6), rgb(0xf7d8c9)),
            (ColorTheme::Silk, false) => (rgb(0xf1ecfd), rgb(0xe1d6fa)),
            (ColorTheme::Aurora, false) => (rgb(0xe4f7f2), rgb(0xc9eee4)),
            (ColorTheme::Forest, false) => (rgb(0xedf7e6), rgb(0xd7edc9)),
            (ColorTheme::Pebbles, false) => (rgb(0xedf2f6), rgb(0xd9e3eb)),
            (ColorTheme::Ember, false) => (rgb(0xfcf2e1), rgb(0xf5dfc0)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pack {
    #[default]
    #[serde(alias = "lumo")]
    Smooth,
    Pebbles,
    Graphite,
    Ink,
    Glow,
    Poster,
}

impl Pack {
    pub const ALL: &'static [Pack] = &[Pack::Smooth, Pack::Pebbles, Pack::Graphite, Pack::Ink, Pack::Glow, Pack::Poster];

    /// Signature accent colour for each design pack (`Smooth` matches `PureBlack`).
    pub const fn default_accent(self, dark: bool) -> Color {
        match (self, dark) {
            (Pack::Smooth, true) => rgb(0x38bdf8),
            (Pack::Smooth, false) => rgb(0x0369a1),
            (Pack::Pebbles, true) => rgb(0xe2e8f0),
            (Pack::Pebbles, false) => rgb(0x334155),
            (Pack::Graphite, true) => rgb(0xa3e635),
            (Pack::Graphite, false) => rgb(0x3f6212),
            (Pack::Ink, true) => rgb(0xe4e4e7),
            (Pack::Ink, false) => rgb(0x18181b),
            (Pack::Glow, true) => rgb(0xa78bfa),
            (Pack::Glow, false) => rgb(0x6d28d9),
            (Pack::Poster, true) => rgb(0xfbbf24),
            (Pack::Poster, false) => rgb(0xb45309),
        }
    }

    /// Corner radii `(panel, card, control)` defining the pack's geometry everywhere.
    pub const fn radii(self) -> (f32, f32, f32) {
        match self {
            Pack::Smooth => (26.0, 15.0, 12.0),
            Pack::Pebbles => (32.0, 20.0, 16.0),
            Pack::Graphite => (20.0, 11.0, 8.0),
            Pack::Ink => (18.0, 10.0, 8.0),
            Pack::Glow => (28.0, 18.0, 14.0),
            Pack::Poster => (22.0, 14.0, 11.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub pack: Pack,
    pub color_theme: ColorTheme,
    pub outline: bool,
    pub panel_radius: f32,
    pub card_radius: f32,
    pub control_radius: f32,
    pub text: Color,
    pub dim: Color,
    pub faint: Color,
    pub card: Color,
    /// Buttons and the empty part of sliders, rings and switches.
    pub track: Color,
    /// What fields and pickers sit in, and what lies on top there: the chosen item.
    pub well: Color,
    pub raised: Color,
    /// Under the pointer.
    pub glow: Color,
    pub line: Color,
    pub accent: Color,
    pub on_accent: Color,
    /// Dedicated ON toggle track + thumb pair with guaranteed >= 4.0:1 contrast across ALL themes
    /// (including Monochrome dark/light, accent themes, hovered, and pressed states).
    pub toggle_on_track: Color,
    pub toggle_on_thumb: Color,
    /// Glass tint, top and bottom.
    pub tint: (Color, Color),
    /// The opaque matte surface fill (primary Smooth aesthetic).
    pub solid: Color,
    pub rim: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
}

/// Strictly derive the ON toggle `(track, thumb)` pair from the active `accent` + `ink_on(accent)`.
/// Guarantees 100% app-wide visual consistency across toggles, active pills, rings, sliders, and
/// focus highlights — zero white-vs-blue mismatch in any theme or custom accent.
pub fn toggle_on_colors(_dark: bool, accent: Color, _on_accent: Color) -> (Color, Color) {
    (accent, ink_on(accent))
}

impl Palette {
    pub fn new(dark: bool, accent: Color, strength: f32) -> Self {
        Self::for_pack(dark, accent, strength, Pack::Smooth, false)
    }

    /// Return `(track, thumb)` colours for a toggle switch in state `on`, strictly unified with
    /// `self.accent` + `ink_on(self.accent)` across every theme, pack, and custom accent.
    pub fn toggle_colors(&self, on: bool) -> (Color, Color) {
        if on {
            (self.accent, ink_on(self.accent))
        } else if self.dark {
            (self.track, Color::WHITE.alpha(0.76))
        } else {
            (self.track, Color::WHITE)
        }
    }

    /// Return a copy of this palette with `accent` applied uniformly to `accent`, `on_accent`,
    /// `toggle_on_track`, and `toggle_on_thumb` (guaranteeing contrast in light & dark mode).
    pub fn with_accent(mut self, mut accent: Color) -> Self {
        if !self.dark {
            for _ in 0..16 {
                if accent.contrast(self.solid) >= 4.5 {
                    break;
                }
                accent = accent.mix(Color::BLACK, 0.08);
            }
        }
        let on_accent = ink_on(accent);
        self.accent = accent;
        self.on_accent = on_accent;
        self.toggle_on_track = accent;
        self.toggle_on_thumb = on_accent;
        self
    }

    /// Build a complete curated palette for one of the 8 flagship `ColorTheme`s.
    pub fn for_theme(dark: bool, color_theme: ColorTheme, strength: f32, pack: Pack, outline: bool) -> Self {
        Self::for_theme_with_accent(dark, color_theme, None, strength, pack, outline)
    }

    /// Build a complete curated palette for a named `ColorTheme` with an optional custom/wallpaper
    /// accent override applied uniformly across all controls, toggles, rings, and highlights.
    pub fn for_theme_with_accent(
        dark: bool,
        color_theme: ColorTheme,
        custom_accent: Option<Color>,
        strength: f32,
        pack: Pack,
        outline: bool,
    ) -> Self {
        let mut accent = custom_accent.unwrap_or_else(|| color_theme.accent(dark));
        let strength = strength.clamp(0.3, 0.95);
        let (panel_radius, card_radius, control_radius) = pack.radii();
        if dark {
            let (solid, card, track, well, raised) = color_theme.dark_surfaces();
            let on_accent = ink_on(accent);
            let (toggle_on_track, toggle_on_thumb) = toggle_on_colors(dark, accent, on_accent);
            let deep = solid.mix(Color::BLACK, 0.14);
            let line = if pack == Pack::Ink { Color::WHITE.alpha(0.095) } else { Color::WHITE.alpha(0.07) };
            Self {
                dark,
                pack,
                color_theme,
                outline,
                panel_radius,
                card_radius,
                control_radius,
                text: rgb(0xf8f8fa),
                dim: Color::WHITE.alpha(0.72),
                faint: Color::WHITE.alpha(0.50),
                card,
                track,
                well,
                raised,
                glow: Color::WHITE.alpha(0.075),
                line,
                accent,
                on_accent,
                toggle_on_track,
                toggle_on_thumb,
                tint: (solid.alpha(strength), deep.alpha((strength + 0.06).min(0.97))),
                solid,
                rim: Color::WHITE.alpha(0.065),
                good: rgb(0x22c55e),
                warn: rgb(0xf59e0b),
                bad: rgb(0xe5534b),
            }
        } else {
            let strength = 1.0 - (1.0 - strength) * 0.62;
            let (solid, card) = color_theme.light_surfaces();
            for _ in 0..16 {
                if accent.contrast(solid) >= 4.5 {
                    break;
                }
                accent = accent.mix(Color::BLACK, 0.08);
            }
            let on_accent = ink_on(accent);
            let (toggle_on_track, toggle_on_thumb) = toggle_on_colors(dark, accent, on_accent);
            Self {
                dark,
                pack,
                color_theme,
                outline,
                panel_radius,
                card_radius,
                control_radius,
                text: rgb(0x121217),
                dim: Color::BLACK.alpha(0.64),
                faint: Color::BLACK.alpha(0.46),
                card: if pack == Pack::Ink { rgb(0xf0f0f3) } else { card },
                track: Color::BLACK.alpha(0.09),
                well: Color::BLACK.alpha(0.055),
                raised: rgb(0xffffff),
                glow: Color::BLACK.alpha(0.055),
                line: Color::BLACK.alpha(0.09),
                accent,
                on_accent,
                toggle_on_track,
                toggle_on_thumb,
                tint: (solid.alpha(strength), solid.mix(Color::BLACK, 0.03).alpha((strength + 0.06).min(0.97))),
                solid,
                rim: Color::BLACK.alpha(0.08),
                good: rgb(0x16a34a),
                warn: rgb(0xd97706),
                bad: rgb(0xdc2626),
            }
        }
    }

    pub fn for_pack(dark: bool, accent: Color, strength: f32, pack: Pack, outline: bool) -> Self {
        let (h, _, _) = accent.hsl();
        let strength = strength.clamp(0.3, 0.95);
        let (panel_radius, card_radius, control_radius) = pack.radii();
        if dark {
            let on_accent = ink_on(accent);
            let (toggle_on_track, toggle_on_thumb) = toggle_on_colors(dark, accent, on_accent);
            // Hand-tuned deep matte obsidian surfaces per pack — zero muddy tint or cheap glass washout.
            let (solid, card, track, well, raised, glow, line) = match pack {
                Pack::Smooth => (
                    rgb(0x0d0d10),
                    rgb(0x17171c),
                    rgb(0x25252c),
                    rgb(0x131317),
                    rgb(0x2f2f38),
                    Color::WHITE.alpha(0.075),
                    Color::WHITE.alpha(0.065),
                ),
                Pack::Pebbles => (
                    rgb(0x182026),
                    rgb(0x222d35),
                    rgb(0x32414c),
                    rgb(0x1c262d),
                    rgb(0x3d4f5c),
                    Color::WHITE.alpha(0.08),
                    Color::WHITE.alpha(0.07),
                ),
                Pack::Graphite => (
                    rgb(0x111215),
                    rgb(0x1a1c21),
                    rgb(0x262930),
                    rgb(0x15171b),
                    rgb(0x31353e),
                    Color::WHITE.alpha(0.075),
                    Color::WHITE.alpha(0.08),
                ),
                Pack::Ink => (
                    rgb(0x09090b),
                    rgb(0x131317),
                    rgb(0x202026),
                    rgb(0x0f0f13),
                    rgb(0x282830),
                    Color::WHITE.alpha(0.07),
                    Color::WHITE.alpha(0.095),
                ),
                Pack::Glow => (
                    rgb(0x0e0d15),
                    rgb(0x191726),
                    rgb(0x262336),
                    rgb(0x141220),
                    rgb(0x302c45),
                    Color::WHITE.alpha(0.08),
                    Color::WHITE.alpha(0.075),
                ),
                Pack::Poster => (
                    rgb(0x0a0a0c),
                    rgb(0x16161b),
                    rgb(0x24242b),
                    rgb(0x121216),
                    rgb(0x2d2d36),
                    Color::WHITE.alpha(0.08),
                    Color::WHITE.alpha(0.08),
                ),
            };
            let base = solid.mix(Color::from_hsl(h, 0.06, 0.08), 0.10);
            let deep = solid.mix(Color::BLACK, 0.10);
            Self {
                dark,
                pack,
                color_theme: ColorTheme::PureBlack,
                outline,
                panel_radius,
                card_radius,
                control_radius,
                text: rgb(0xf8f8fa),
                dim: Color::WHITE.alpha(0.70),
                faint: Color::WHITE.alpha(0.48),
                card,
                track,
                well,
                raised,
                glow,
                line,
                accent,
                on_accent,
                toggle_on_track,
                toggle_on_thumb,
                tint: (base.alpha(strength), deep.alpha((strength + 0.06).min(0.97))),
                solid,
                rim: Color::WHITE.alpha(0.065),
                good: rgb(0x22c55e),
                warn: rgb(0xf59e0b),
                bad: rgb(0xe5534b),
            }
        } else {
            let strength = 1.0 - (1.0 - strength) * 0.62;
            let mut accent = accent;
            let solid = match pack {
                Pack::Smooth => rgb(0xf4f5f7),
                Pack::Pebbles => rgb(0xf1f5f8),
                Pack::Graphite => rgb(0xf2f3f5),
                Pack::Ink => rgb(0xfafafa),
                Pack::Glow => rgb(0xf5f3fc),
                Pack::Poster => rgb(0xf7f6f0),
            };
            let card = match pack {
                Pack::Ink => rgb(0xf0f0f3),
                _ => rgb(0xffffff),
            };
            for _ in 0..16 {
                if accent.contrast(solid) >= 4.5 {
                    break;
                }
                accent = accent.mix(Color::BLACK, 0.08);
            }
            let on_accent = ink_on(accent);
            let (toggle_on_track, toggle_on_thumb) = toggle_on_colors(dark, accent, on_accent);
            let base = solid.mix(Color::from_hsl(h, 0.20, 0.97), 0.25);
            Self {
                dark,
                pack,
                color_theme: ColorTheme::PureBlack,
                outline,
                panel_radius,
                card_radius,
                control_radius,
                text: rgb(0x121217),
                dim: Color::BLACK.alpha(0.62),
                faint: Color::BLACK.alpha(0.44),
                card,
                track: Color::BLACK.alpha(0.085),
                well: Color::BLACK.alpha(0.055),
                raised: rgb(0xffffff),
                glow: Color::BLACK.alpha(0.05),
                line: Color::BLACK.alpha(0.085),
                accent,
                on_accent,
                toggle_on_track,
                toggle_on_thumb,
                tint: (base.alpha(strength), base.mix(Color::from_hsl(h, 0.22, 0.92), 0.5).alpha((strength + 0.06).min(0.97))),
                solid,
                rim: Color::BLACK.alpha(0.08),
                good: rgb(0x16a34a),
                warn: rgb(0xd97706),
                bad: rgb(0xdc2626),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hsl_round_trip() {
        for c in [0x336699, 0xffcc00, 0x10ff80, 0x7f7f7f, 0xd76689] {
            let (h, s, l) = rgb(c).hsl();
            assert_eq!(Color::from_hsl(h, s, l).hex(), rgb(c).hex());
        }
    }
    #[test]
    fn a_dull_colour_becomes_readable_and_keeps_its_hue() {
        let c = readable(rgb(0x7b797d));
        assert!(c.contrast(rgb(0x131318)) >= 5.0);
        assert!(c.hsl().1 < 0.1, "grey stays grey");
        assert_eq!(readable(Color::WHITE), Color::WHITE);
    }
    #[test]
    fn accent_follows_the_image() {
        let img = |hex: u32, n: usize| [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255].repeat(n);
        let mut px = img(0x808080, 600);
        px.extend(img(0xd05070, 300));
        px.extend(img(0x3060c0, 100));
        let (h, ..) = accent(&px).unwrap().hsl();
        assert!(!(20.0..=330.0).contains(&h), "{h}");
        assert_eq!(accent(&img(0x404040, 100)), None);
        assert_eq!(accent(&[]), None);
    }
    #[test]
    fn text_is_readable_on_every_accent() {
        for h in (0..360).step_by(15) {
            for dark in [true, false] {
                let p = Palette::new(dark, vivid(Color::from_hsl(h as f32, 0.9, 0.4)), 0.7);
                assert!(p.text.contrast(p.solid) > 7.0);
                assert!(p.on_accent.contrast(p.accent) > 3.0, "hue {h} dark {dark}: {}", p.on_accent.contrast(p.accent));
            }
        }
    }
    #[test]
    fn every_pack_has_high_contrast_and_distinct_geometry() {
        for pack in Pack::ALL {
            for dark in [true, false] {
                let p = Palette::for_pack(dark, pack.default_accent(dark), 0.62, *pack, false);
                assert_eq!(p.pack, *pack);
                assert!(!p.outline);
                assert!(p.text.contrast(p.solid) > 7.0, "{pack:?} dark={dark}");
                assert!(p.on_accent.contrast(p.accent) > 3.0, "{pack:?} dark={dark}");
                assert!(p.panel_radius >= p.card_radius && p.card_radius >= p.control_radius);
            }
        }
        assert!(Pack::Pebbles.radii().0 > Pack::Graphite.radii().0);
    }

    #[test]
    fn every_color_theme_has_high_contrast_and_unified_toggles() {
        assert_eq!(ColorTheme::default(), ColorTheme::PureBlack);
        assert_eq!(ColorTheme::ALL.len(), 9);
        assert_eq!(ColorTheme::ALL[0], ColorTheme::Monochrome);
        for theme in ColorTheme::ALL {
            assert!(!theme.name().is_empty() && !theme.subtitle().is_empty(), "missing labels for {theme:?}");
            for dark in [true, false] {
                let p = Palette::for_theme(dark, *theme, 0.62, Pack::Smooth, false);
                assert_eq!(p.color_theme, *theme);
                assert!(p.text.contrast(p.solid) > 7.0, "{theme:?} dark={dark}");
                assert!(p.accent.contrast(p.solid) >= 4.5, "accent/solid contrast < 4.5 for {theme:?} dark={dark}: {}", p.accent.contrast(p.solid));
                assert!(p.on_accent.contrast(p.accent) >= 4.5, "on_accent contrast < 4.5 for {theme:?} dark={dark}: {}", p.on_accent.contrast(p.accent));
                let (tr, th) = p.toggle_colors(true);
                // Strict unification: ON toggle track MUST match active theme accent!
                assert_eq!(tr, p.accent, "toggle track must equal palette accent for {theme:?} dark={dark}");
                assert_eq!(th, p.on_accent, "toggle thumb must equal on_accent ink for {theme:?} dark={dark}");
                assert!(tr.contrast(th) >= 4.5, "ON toggle low contrast for {theme:?} dark={dark}: {}", tr.contrast(th));
                let (g0, g1) = theme.card_gradient(dark);
                assert_ne!(g0, g1);
            }
        }
        // Monochrome dark is pure crisp white on obsidian (zero blue tint); light is obsidian on alabaster.
        let mono_dark = Palette::for_theme(true, ColorTheme::Monochrome, 0.62, Pack::Smooth, false);
        assert_eq!(mono_dark.accent, rgb(0xffffff));
        assert_eq!(mono_dark.on_accent, rgb(0x0a0a0d));
        assert_eq!(mono_dark.toggle_colors(true), (rgb(0xffffff), rgb(0x0a0a0d)));
        let (mg0, mg1) = ColorTheme::Monochrome.card_gradient(true);
        assert!(mg0.hsl().1 < 0.12 && mg1.hsl().1 < 0.12, "Monochrome dark card gradient must be achromatic");
        let mono_light = Palette::for_theme(false, ColorTheme::Monochrome, 0.62, Pack::Smooth, false);
        assert_eq!(mono_light.accent, rgb(0x141418));
        assert_eq!(mono_light.on_accent, Color::WHITE);
        assert_eq!(mono_light.toggle_colors(true), (rgb(0x141418), Color::WHITE));

        // PureBlack dark uses vibrant sky-blue accent consistently; Pebbles dark uses ice-white + dark ink.
        let pb = Palette::for_theme(true, ColorTheme::PureBlack, 0.62, Pack::Smooth, false);
        assert_eq!(pb.accent, rgb(0x38bdf8));
        assert_eq!(pb.toggle_colors(true).0, rgb(0x38bdf8));
        let peb = Palette::for_theme(true, ColorTheme::Pebbles, 0.62, Pack::Smooth, false);
        assert_eq!(peb.accent, rgb(0xe2e8f0));
        assert_eq!(peb.toggle_colors(true), (rgb(0xe2e8f0), rgb(0x0a0a0d)));

        // Custom accent override propagates uniformly to accent, on_accent, and toggles.
        let custom = pb.with_accent(rgb(0xf43f5e));
        assert_eq!(custom.toggle_colors(true).0, custom.accent);
        assert!(custom.toggle_colors(true).0.contrast(custom.toggle_colors(true).1) >= 4.0);

        for pack in Pack::ALL {
            for dark in [true, false] {
                let p = Palette::for_pack(dark, pack.default_accent(dark), 0.62, *pack, false);
                let (tr, th) = p.toggle_colors(true);
                assert_eq!(tr, p.accent);
                assert!(tr.contrast(th) >= 4.5, "ON toggle low contrast for {pack:?} dark={dark}: {}", tr.contrast(th));
            }
        }
        let pure_white = Palette::new(true, Color::WHITE, 0.62);
        let (tr, th) = pure_white.toggle_colors(true);
        assert_eq!(tr, Color::WHITE);
        assert!(tr.contrast(th) >= 15.0, "pure white accent ON toggle uses obsidian ink: {}", tr.contrast(th));
    }

    #[test]
    fn dominant_color_bgra_extracts_app_hue_and_ignores_neutrals() {
        // Premultiplied BGRA helper: [b, g, r, a]
        let make = |r: u8, g: u8, b: u8, a: u8, n: usize| [b, g, r, a].repeat(n);
        // WhatsApp-like green icon with white border & transparent padding
        let mut px = make(0, 0, 0, 0, 40);
        px.extend(make(250, 250, 250, 255, 20));
        px.extend(make(37, 211, 102, 255, 40));
        let dom = dominant_color_bgra(10, 10, &px).expect("green icon should yield dominant hue");
        let (h, s, _) = dom.hsl();
        assert!((110.0..=170.0).contains(&h) && s >= 0.44, "expected emerald hue, got h={h}, s={s}");

        // Snipping-tool terracotta/orange
        let mut orange = make(15, 15, 15, 255, 30);
        orange.extend(make(235, 95, 45, 255, 70));
        let dom_o = dominant_color_bgra(10, 10, &orange).expect("orange icon should yield dominant hue");
        let (ho, _, _) = dom_o.hsl();
        assert!(ho <= 40.0 || ho >= 340.0, "expected warm orange hue, got {ho}");

        // Pure gray / white / transparent icon -> None
        let mut gray = make(0, 0, 0, 0, 50);
        gray.extend(make(180, 180, 180, 255, 50));
        assert_eq!(dominant_color_bgra(10, 10, &gray), None);
        assert_eq!(dominant_color_bgra(0, 0, &[]), None);
    }
}
