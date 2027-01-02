//! Settings. One TOML file; anything missing or wrong falls back to its default.
pub use crate::color::ColorTheme;
use crate::color::Color;
use crate::feeds::Town;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

macro_rules! choice {
    ($(#[$m:meta])* $n:ident { $($v:ident),+ }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum $n { #[default] $($v),+ }
        impl $n { pub const ALL: &'static [$n] = &[$($n::$v),+]; }
    };
}

choice!(Edge { Bottom, Top });
choice!(
    /// Which open apps the bar of a screen shows, when there is one on every screen. `MainAndOwn`: all of them on the
    /// main one, elsewhere those with a window there. `Own`: on each those with a window there; pins stay on the main one.
    AppsOn { Everywhere, MainAndOwn, Own }
);
choice!(
    /// When the bar leaves by itself.
    Hide { Never, Covered, Always }
);
choice!(
    /// Which limit of an account stands for all of them.
    Number { Fullest, Session, Week }
);
choice!(
    /// What the numbers and rings of the AI limits stand for.
    Count { Left, Used }
);
choice!(
    /// How much of the AI limits the bar shows: only rings, one inside the other, or also words.
    Detail { Rings, Numbers, Names }
);
choice!(
    /// Which news of the agents in T3 Code the pill tells: none, only when one cannot go on alone, or also when one is done.
    Agents { Off, Needed, All }
);
choice!(
    /// Where an AI account is shown.
    Seat { Bar, Panel, Hidden }
);
choice!(
    /// What the disk island tells: the space that is left, or how busy the drive is.
    DiskShows { Free, Activity }
);
choice!(Glass { Solid, Live, Wallpaper });

choice!(
    /// Image encoding format & quality for native screenshots.
    ShotQuality { Lossless, High, Balanced, Compact }
);

impl ShotQuality {
    pub const fn label(self) -> &'static str {
        match self {
            ShotQuality::Lossless => "Lossless",
            ShotQuality::High => "High",
            ShotQuality::Balanced => "Balanced",
            ShotQuality::Compact => "Compact",
        }
    }
    pub const fn jpeg_quality(self) -> Option<f32> {
        match self {
            ShotQuality::Lossless => None,
            ShotQuality::High => Some(0.96),
            ShotQuality::Balanced => Some(0.88),
            ShotQuality::Compact => Some(0.76),
        }
    }
    pub const fn ext(self) -> &'static str {
        match self {
            ShotQuality::Lossless => "png",
            _ => "jpg",
        }
    }
}

choice!(
    /// Target frame rate for native hardware screen recording.
    RecFps { Fps30, Fps60, Fps120 }
);

impl RecFps {
    pub const fn fps(self) -> u32 {
        match self {
            RecFps::Fps30 => 30,
            RecFps::Fps60 => 60,
            RecFps::Fps120 => 120,
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            RecFps::Fps30 => "30 fps",
            RecFps::Fps60 => "60 fps",
            RecFps::Fps120 => "120 fps",
        }
    }
}

choice!(
    /// Bitrate tier for native H.264 screen recording.
    RecQuality { Compact, Balanced, High, Ultra }
);

impl RecQuality {
    pub const fn label(self) -> &'static str {
        match self {
            RecQuality::Compact => "Compact",
            RecQuality::Balanced => "Balanced",
            RecQuality::High => "High",
            RecQuality::Ultra => "Ultra",
        }
    }
    /// Recommended H.264 average bitrate in bits/sec scaled cleanly by resolution & framerate.
    pub fn bitrate_bps(self, w: u32, h: u32, fps: u32) -> u32 {
        let base_1080_60: f64 = match self {
            RecQuality::Compact => 6_000_000.0,
            RecQuality::Balanced => 12_000_000.0,
            RecQuality::High => 20_000_000.0,
            RecQuality::Ultra => 36_000_000.0,
        };
        let px_ratio = ((w.max(2) as f64 * h.max(2) as f64) / (1920.0 * 1080.0)).clamp(0.25, 4.0);
        // Sub-linear fps factor so 30->60->120 fps increases bitrate proportionally without bloating.
        let fps_ratio = (fps.clamp(15, 144) as f64 / 60.0).powf(0.75);
        let bps = (base_1080_60 * px_ratio * fps_ratio).round();
        (bps as u64).clamp(2_000_000, 120_000_000) as u32
    }
}

choice!(
    /// Output resolution cap for native screen recording.
    RecResolution { Native, P1080, P720 }
);

impl RecResolution {
    pub const fn label(self) -> &'static str {
        match self {
            RecResolution::Native => "Native",
            RecResolution::P1080 => "1080p",
            RecResolution::P720 => "720p",
        }
    }
    /// Fit `(w, h)` within the resolution cap preserving aspect ratio and returning even H.264 dimensions (`>= 2`).
    pub fn fit(self, w: u32, h: u32) -> (u32, u32) {
        let (w, h) = (w.max(2), h.max(2));
        let max_h = match self {
            RecResolution::Native => u32::MAX,
            RecResolution::P1080 => 1080,
            RecResolution::P720 => 720,
        };
        let (sw, sh) = if h > max_h {
            let scale = max_h as f64 / h as f64;
            (((w as f64 * scale).round() as u32).max(2), max_h)
        } else {
            (w, h)
        };
        let even = |v: u32| (v & !1).max(2);
        (even(sw), even(sh))
    }
}

choice!(
    /// Initial selection mode for Lumo's native screenshot & screen-recording overlay.
    CaptureMode { Region, Window, Full, Record }
);

/// Native screenshot, annotation editor, and hardware screen recorder settings (`Settings -> Capture`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureConfig {
    pub shot_quality: ShotQuality,
    pub shot_open_editor: bool,
    pub shot_copy_clipboard: bool,
    pub shot_include_cursor: bool,
    pub rec_fps: RecFps,
    pub rec_quality: RecQuality,
    pub rec_resolution: RecResolution,
    pub rec_hardware_encode: bool,
    pub rec_audio_system: bool,
    pub rec_audio_mic: bool,
    pub rec_include_cursor: bool,
    pub replace_win_shift_s: bool,
    pub shortcut_record: bool,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            shot_quality: ShotQuality::Lossless,
            shot_open_editor: true,
            shot_copy_clipboard: true,
            shot_include_cursor: false,
            rec_fps: RecFps::Fps60,
            rec_quality: RecQuality::High,
            rec_resolution: RecResolution::Native,
            rec_hardware_encode: true,
            rec_audio_system: true,
            rec_audio_mic: false,
            rec_include_cursor: true,
            replace_win_shift_s: true,
            shortcut_record: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelLook {
    #[default]
    #[serde(alias = "refract", alias = "lumo")]
    Smooth,
    Pebbles,
    Graphite,
    Ink,
    Glow,
    Poster,
}

impl PanelLook {
    pub const ALL: &'static [PanelLook] = &[
        PanelLook::Smooth,
        PanelLook::Pebbles,
        PanelLook::Graphite,
        PanelLook::Ink,
        PanelLook::Glow,
        PanelLook::Poster,
    ];
    pub const fn pack(self) -> lumo_shapes::color::Pack {
        match self {
            PanelLook::Smooth => lumo_shapes::color::Pack::Smooth,
            PanelLook::Pebbles => lumo_shapes::color::Pack::Pebbles,
            PanelLook::Graphite => lumo_shapes::color::Pack::Graphite,
            PanelLook::Ink => lumo_shapes::color::Pack::Ink,
            PanelLook::Glow => lumo_shapes::color::Pack::Glow,
            PanelLook::Poster => lumo_shapes::color::Pack::Poster,
        }
    }
}

/// Visual layout style for the expanded Music player (`Settings -> Music`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MusicStyle {
    #[default]
    Original,
    Pebbles,
    Poster,
    Ink,
    TintedCards,
    Vinyl,
    Mini,
}

impl MusicStyle {
    pub const ALL: &'static [MusicStyle] = &[
        MusicStyle::Original,
        MusicStyle::Pebbles,
        MusicStyle::Poster,
        MusicStyle::Ink,
        MusicStyle::TintedCards,
        MusicStyle::Vinyl,
        MusicStyle::Mini,
    ];
    pub const fn label(self) -> &'static str {
        match self {
            MusicStyle::Original => "Original",
            MusicStyle::Pebbles => "Pebbles",
            MusicStyle::Poster => "Poster",
            MusicStyle::Ink => "Ink",
            MusicStyle::TintedCards => "Tinted cards",
            MusicStyle::Vinyl => "Vinyl",
            MusicStyle::Mini => "Mini",
        }
    }
}

/// Per-panel visual shape style (`Settings -> Panels`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PanelStyle {
    #[default]
    #[serde(alias = "smooth", alias = "lumo")]
    Original,
    Pebbles,
    Graphite,
    Ink,
    Glow,
    Poster,
    Workshop,
    Columns,
}

impl PanelStyle {
    pub const ALL: &'static [PanelStyle] = &[
        PanelStyle::Original,
        PanelStyle::Pebbles,
        PanelStyle::Graphite,
        PanelStyle::Ink,
        PanelStyle::Glow,
        PanelStyle::Poster,
        PanelStyle::Workshop,
        PanelStyle::Columns,
    ];
    pub const fn label(self) -> &'static str {
        match self {
            PanelStyle::Original => "Original",
            PanelStyle::Pebbles => "Pebbles",
            PanelStyle::Graphite => "Graphite",
            PanelStyle::Ink => "Ink",
            PanelStyle::Glow => "Glow",
            PanelStyle::Poster => "Poster",
            PanelStyle::Workshop => "Workshop",
            PanelStyle::Columns => "Columns",
        }
    }
    pub const fn pack(self) -> lumo_shapes::color::Pack {
        match self {
            PanelStyle::Original | PanelStyle::Workshop | PanelStyle::Columns => lumo_shapes::color::Pack::Smooth,
            PanelStyle::Pebbles => lumo_shapes::color::Pack::Pebbles,
            PanelStyle::Graphite => lumo_shapes::color::Pack::Graphite,
            PanelStyle::Ink => lumo_shapes::color::Pack::Ink,
            PanelStyle::Glow => lumo_shapes::color::Pack::Glow,
            PanelStyle::Poster => lumo_shapes::color::Pack::Poster,
        }
    }
    pub const fn from_panel_look(look: PanelLook) -> PanelStyle {
        match look {
            PanelLook::Smooth => PanelStyle::Original,
            PanelLook::Pebbles => PanelStyle::Pebbles,
            PanelLook::Graphite => PanelStyle::Graphite,
            PanelLook::Ink => PanelStyle::Ink,
            PanelLook::Glow => PanelStyle::Glow,
            PanelLook::Poster => PanelStyle::Poster,
        }
    }
}

/// Curated studio desktop & GPU live wallpaper scenes (`Settings -> Wallpaper`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WallpaperPreset {
    #[default]
    System,
    ObsidianSilk,
    NorthernAurora,
    AlpineTwilight,
    AmberHorizon,
    DeepCaustics,
    CelestialMesh,
}

impl WallpaperPreset {
    /// All presets including `System` (restore Windows' own wallpaper).
    pub const ALL: &'static [WallpaperPreset] = &[
        WallpaperPreset::System,
        WallpaperPreset::ObsidianSilk,
        WallpaperPreset::NorthernAurora,
        WallpaperPreset::AlpineTwilight,
        WallpaperPreset::AmberHorizon,
        WallpaperPreset::DeepCaustics,
        WallpaperPreset::CelestialMesh,
    ];
    /// The 6 curated flagship studio scenes (excludes `System`).
    pub const SCENES: &'static [WallpaperPreset] = &[
        WallpaperPreset::ObsidianSilk,
        WallpaperPreset::NorthernAurora,
        WallpaperPreset::AlpineTwilight,
        WallpaperPreset::AmberHorizon,
        WallpaperPreset::DeepCaustics,
        WallpaperPreset::CelestialMesh,
    ];
    pub const fn id(self) -> &'static str {
        match self {
            WallpaperPreset::System => "system",
            WallpaperPreset::ObsidianSilk => "obsidian-silk",
            WallpaperPreset::NorthernAurora => "northern-aurora",
            WallpaperPreset::AlpineTwilight => "alpine-twilight",
            WallpaperPreset::AmberHorizon => "amber-horizon",
            WallpaperPreset::DeepCaustics => "deep-caustics",
            WallpaperPreset::CelestialMesh => "celestial-mesh",
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            WallpaperPreset::System => "System",
            WallpaperPreset::ObsidianSilk => "Obsidian Silk",
            WallpaperPreset::NorthernAurora => "Northern Aurora",
            WallpaperPreset::AlpineTwilight => "Alpine Twilight",
            WallpaperPreset::AmberHorizon => "Amber Horizon",
            WallpaperPreset::DeepCaustics => "Deep Caustics",
            WallpaperPreset::CelestialMesh => "Celestial Mesh",
        }
    }
    pub const fn is_scene(self) -> bool {
        !matches!(self, WallpaperPreset::System)
    }
    /// Parse either a flagship preset ID or a legacy v0.8 preset name (`"horizon"`, `"dunes"`,
    /// `"silk"`, `"pebbles"`, `"contours"`, `"aurora"`) cleanly without failing.
    pub fn from_id(raw: &str) -> Self {
        let norm: String = raw
            .trim()
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match norm.as_str() {
            "obsidiansilk" | "silk" => WallpaperPreset::ObsidianSilk,
            "northernaurora" | "aurora" => WallpaperPreset::NorthernAurora,
            "alpinetwilight" | "contours" => WallpaperPreset::AlpineTwilight,
            "amberhorizon" | "horizon" | "dunes" => WallpaperPreset::AmberHorizon,
            "deepcaustics" | "pebbles" => WallpaperPreset::DeepCaustics,
            "celestialmesh" => WallpaperPreset::CelestialMesh,
            _ => WallpaperPreset::System,
        }
    }
}

impl<'de> Deserialize<'de> for WallpaperPreset {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let opt = Option::<String>::deserialize(deserializer)?;
        Ok(opt.as_deref().map(Self::from_id).unwrap_or(WallpaperPreset::System))
    }
}

/// Curated studio & 60Hz GPU live wallpaper settings (`Settings -> Wallpaper`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WallpaperCfg {
    /// Active flagship wallpaper scene (`System` = keep Windows' own wallpaper).
    pub preset: WallpaperPreset,
    /// Optional custom hex color override (`None` = Auto / follows active Theme accent).
    pub color: Option<String>,
    /// Run Lumo's butter-smooth 60Hz DirectComposition GPU live wallpaper (`false` = static).
    pub live: bool,
    /// GPU live wallpaper motion speed multiplier (`0.4..=2.0`, default `1.0`).
    pub live_speed: f32,
    /// Pause GPU live wallpaper at 0% CPU/GPU whenever a maximized window or fullscreen game is active.
    pub pause_when_covered: bool,
}

impl WallpaperCfg {
    pub const LIVE_SPEED_MIN: f32 = 0.4;
    pub const LIVE_SPEED_MAX: f32 = 2.0;
}

impl Default for WallpaperCfg {
    fn default() -> Self {
        Self {
            preset: WallpaperPreset::System,
            color: None,
            live: false,
            live_speed: 1.0,
            pause_when_covered: true,
        }
    }
}

choice!(
    /// Icon preset for a Space workspace.
    SpaceIcon { Work, Code, Study, Web, Gaming, Create, Music, Evening }
);
choice!(
    /// How windows in a Space are arranged on screen.
    SpaceLayout { Free, Halves, Focus, Thirds, Grid }
);

/// One app or URL belonging to a Space.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpaceApp {
    /// Installed app ID, executable path, or `https://...` URL.
    pub target: String,
    /// Display label shown in the Spaces list & monitor preview.
    pub name: String,
    /// Optional saved `[x, y, w, h]` desktop bounds for `SpaceLayout::Free`.
    pub bounds: Option<[f32; 4]>,
}

fn yes() -> bool {
    true
}

/// A named workspace that launches and tiles a group of apps/URLs in one go (`Win+Alt+1..9`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub icon: SpaceIcon,
    pub apps: Vec<SpaceApp>,
    pub layout: SpaceLayout,
    pub dnd: bool,
    pub all_at_once: bool,
    /// When `false`, minimizes other unrelated windows on the target monitor when launching this Space.
    #[serde(default = "yes")]
    pub keep_open: bool,
}

impl Default for Space {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            icon: SpaceIcon::Work,
            apps: vec![],
            layout: SpaceLayout::Free,
            dnd: false,
            all_at_once: true,
            keep_open: true,
        }
    }
}

impl Space {
    /// Default spaces provided on first launch (`Study`, `Work`, `Gaming`).
    pub fn defaults() -> Vec<Space> {
        vec![
            Space {
                id: "study".into(),
                name: "Study".into(),
                icon: SpaceIcon::Study,
                apps: vec![
                    SpaceApp { target: "MSEdge".into(), name: "Microsoft Edge".into(), bounds: None },
                    SpaceApp { target: "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into(), name: "Notepad".into(), bounds: None },
                ],
                layout: SpaceLayout::Halves,
                dnd: true,
                all_at_once: true,
                keep_open: true,
            },
            Space {
                id: "work".into(),
                name: "Work".into(),
                icon: SpaceIcon::Work,
                apps: vec![
                    SpaceApp { target: "MSEdge".into(), name: "Microsoft Edge".into(), bounds: None },
                    SpaceApp { target: "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into(), name: "Terminal".into(), bounds: None },
                ],
                layout: SpaceLayout::Focus,
                dnd: false,
                all_at_once: true,
                keep_open: true,
            },
            Space {
                id: "gaming".into(),
                name: "Gaming".into(),
                icon: SpaceIcon::Gaming,
                apps: vec![],
                layout: SpaceLayout::Free,
                dnd: true,
                all_at_once: true,
                keep_open: false,
            },
        ]
    }
    /// One-click starter templates shown under "Ready to use".
    pub fn templates() -> Vec<Space> {
        vec![
            Space {
                id: "tpl-code".into(),
                name: "Code".into(),
                icon: SpaceIcon::Code,
                apps: vec![
                    SpaceApp { target: "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".into(), name: "Terminal".into(), bounds: None },
                    SpaceApp { target: "MSEdge".into(), name: "Browser".into(), bounds: None },
                ],
                layout: SpaceLayout::Focus,
                dnd: true,
                all_at_once: true,
                keep_open: true,
            },
            Space {
                id: "tpl-create".into(),
                name: "Create".into(),
                icon: SpaceIcon::Create,
                apps: vec![SpaceApp { target: "Microsoft.Paint_8wekyb3d8bbwe!App".into(), name: "Paint".into(), bounds: None }],
                layout: SpaceLayout::Halves,
                dnd: false,
                all_at_once: true,
                keep_open: true,
            },
            Space {
                id: "tpl-music".into(),
                name: "Music".into(),
                icon: SpaceIcon::Music,
                apps: vec![],
                layout: SpaceLayout::Free,
                dnd: false,
                all_at_once: true,
                keep_open: true,
            },
            Space {
                id: "tpl-evening".into(),
                name: "Evening".into(),
                icon: SpaceIcon::Evening,
                apps: vec![],
                layout: SpaceLayout::Free,
                dnd: true,
                all_at_once: true,
                keep_open: true,
            },
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpacesCfg {
    pub items: Vec<Space>,
}

impl Default for SpacesCfg {
    fn default() -> Self {
        Self { items: Space::defaults() }
    }
}

/// A named folder/group of apps inside the Start menu pinned grid.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppGroup {
    pub id: String,
    pub name: String,
    pub apps: Vec<String>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartIcon {
    #[default]
    WindowsBlue,
    WindowsAccent,
    #[serde(alias = "lumo")]
    Smooth,
}
choice!(Indicator { Blue, Accent, White });
choice!(PillIdle { Date, Weather, DateWeather, Greeting, Nothing });
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePart {
    #[default]
    Everywhere,
    Bar,
    Start,
    Quick,
    Home,
    Notifications,
    Settings,
}
impl ThemePart {
    pub const ALL: &'static [ThemePart] = &[
        ThemePart::Everywhere,
        ThemePart::Bar,
        ThemePart::Start,
        ThemePart::Quick,
        ThemePart::Home,
        ThemePart::Notifications,
        ThemePart::Settings,
    ];
    pub const PARTS: &'static [ThemePart] = &[
        ThemePart::Bar,
        ThemePart::Start,
        ThemePart::Quick,
        ThemePart::Home,
        ThemePart::Notifications,
        ThemePart::Settings,
    ];
}
choice!(Theme { Dark, Light, Auto });
choice!(MotionStyle { Fluid, Springy, Calm });
choice!(MotionSpeed { Normal, Relaxed, Snappy });
choice!(Clock { Auto, H24, H12 });
choice!(Units { Celsius, Fahrenheit });
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Size {
    #[default]
    Normal,
    Auto,
    #[serde(alias = "compact")]
    Small,
    #[serde(alias = "large")]
    Big,
    #[serde(alias = "larger")]
    Huge,
}
impl Size {
    pub const ALL: &'static [Size] = &[Size::Auto, Size::Small, Size::Normal, Size::Big, Size::Huge];
    pub fn factor(self) -> f32 {
        match self {
            Size::Auto => 1.0,
            Size::Small => 0.86,
            Size::Normal => 1.0,
            Size::Big => 1.14,
            Size::Huge => 1.28,
        }
    }
    /// Adaptive scale factor based on the monitor's logical height (`physical_h / dpi_scale`).
    pub fn factor_for(self, logical_h: f32) -> f32 {
        match self {
            Size::Auto => {
                if logical_h <= 780.0 {
                    0.88
                } else if logical_h <= 960.0 {
                    0.94
                } else if logical_h >= 1350.0 {
                    1.10
                } else {
                    1.0
                }
            }
            other => other.factor(),
        }
    }
}
choice!(Engine { Google, DuckDuckGo, Bing, Brave });
choice!(
    /// Where notification toasts and screenshot cards appear on screen.
    NotifyAnchor { BottomRight, TopLeft, TopCenter, TopRight, BottomLeft, BottomCenter, InPill }
);

impl Engine {
    pub fn url(self, q: &str) -> String {
        let base = match self {
            Engine::Google => "https://www.google.com/search?q=",
            Engine::DuckDuckGo => "https://duckduckgo.com/?q=",
            Engine::Bing => "https://www.bing.com/search?q=",
            Engine::Brave => "https://search.brave.com/search?q=",
        };
        format!("{base}{}", crate::search::encode(q))
    }
    pub fn name(self) -> &'static str {
        match self {
            Engine::Google => "Google",
            Engine::DuckDuckGo => "DuckDuckGo",
            Engine::Bing => "Bing",
            Engine::Brave => "Brave",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Island {
    Status,
    Clock,
    Pill,
    Activity,
    Apps,
    Memory,
    Cpu,
    Disk,
    Network,
    Ai,
    Github,
    ScreenTime,
    Wallpaper,
    Tray,
    ShowDesktop,
}

impl Island {
    pub const ALL: &'static [Island] = &[
        Island::Status,
        Island::Clock,
        Island::Pill,
        Island::Activity,
        Island::Apps,
        Island::Memory,
        Island::Cpu,
        Island::Disk,
        Island::Network,
        Island::Ai,
        Island::Github,
        Island::ScreenTime,
        Island::Wallpaper,
        Island::Tray,
        Island::ShowDesktop,
    ];
    /// Every bar island (including Pill, Activity, Clock, Apps, Status) can be reordered or
    /// toggled off as long as at least one visible island remains on the bar.
    pub fn fixed(self) -> bool {
        false
    }
}

/// Screen edge where the floating Live Activity pill or a split bar island snaps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FloatEdge {
    #[default]
    Bottom,
    Top,
}

impl FloatEdge {
    pub fn to_edge(self) -> Edge {
        match self {
            FloatEdge::Bottom => Edge::Bottom,
            FloatEdge::Top => Edge::Top,
        }
    }
    pub fn from_edge(edge: Edge) -> Self {
        match edge {
            Edge::Top => FloatEdge::Top,
            Edge::Bottom => FloatEdge::Bottom,
        }
    }
}

choice!(
    /// How clicking a Taskbar App Group reveals its apps (`Popup` floating glass card or `Inline` bar expansion).
    GroupOpen { Popup, Inline }
);

/// One taskbar app group created by dragging an app icon onto another or via right-click -> Group apps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarGroup {
    pub id: String,
    pub name: String,
    pub apps: Vec<String>,
}

choice!(
    /// Custom animated cursor theme (`System` restores standard Windows cursors).
    CursorStyle { System, LumoDark, LumoLight, MinimalDot, AccentGlow }
);

impl CursorStyle {
    pub fn display_name(self) -> &'static str {
        match self {
            CursorStyle::System => "System",
            CursorStyle::LumoDark => "Lumo Dark",
            CursorStyle::LumoLight => "Lumo Light",
            CursorStyle::MinimalDot => "Minimal Dot",
            CursorStyle::AccentGlow => "Accent Glow",
        }
    }
}

/// Custom animated cursor & cursor-visibility recovery configuration (`[cursors]` section in `config.toml`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CursorConfig {
    pub style: CursorStyle,
    /// When enabled, enforces cursor visibility, clears stuck clip-rects, and enables a subtle high-contrast visibility halo.
    pub cursor_problem: bool,
}

/// Persistent magnetic grid position for the floating Live Activity pill (`slot` in `-4..=4`, `0` = dead center).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveFloatPos {
    pub edge: FloatEdge,
    /// Horizontal magnetic grid slot in `-4..=4` (`0` = dead center, default!).
    pub slot: i8,
}

impl Default for LiveFloatPos {
    fn default() -> Self {
        Self { edge: FloatEdge::Bottom, slot: 0 }
    }
}

impl LiveFloatPos {
    pub const SLOT_MIN: i8 = -4;
    pub const SLOT_MAX: i8 = 4;
}

choice!(
    /// Fun voice effect mode in the Coda Voice Mixer (`Studio` = clean natural voice).
    VoiceFx { Studio, Radio, Deep, Chipmunk, Robot, Megaphone, Cave }
);

impl VoiceFx {
    pub fn display_name(self) -> &'static str {
        match self {
            VoiceFx::Studio => "Studio",
            VoiceFx::Radio => "Radio",
            VoiceFx::Deep => "Deep",
            VoiceFx::Chipmunk => "Chipmunk",
            VoiceFx::Robot => "Robot",
            VoiceFx::Megaphone => "Megaphone",
            VoiceFx::Cave => "Cave",
        }
    }
}

/// Full real-time DSP parameter snapshot for the Coda Voice Mixer (persisted in presets & live overrides).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceDspSettings {
    /// High-pass rumble filter (`85 Hz`) enabled.
    pub high_pass: bool,
    /// High-pass cutoff frequency in Hz (`40.0..=240.0`, default `85.0`).
    pub high_pass_hz: f32,
    /// Noise gate enabled.
    pub gate_on: bool,
    /// Noise gate open threshold in dBFS (`-80.0..=-10.0`, default `-48.0`).
    pub gate_threshold_db: f32,
    /// Noise gate hold time in ms before release (`5.0..=400.0`, default `65.0`).
    pub gate_hold_ms: f32,
    /// Noise gate smooth release time in ms (`20.0..=600.0`, default `140.0`).
    pub gate_release_ms: f32,
    /// AI / spectral noise reduction enabled.
    pub denoise_on: bool,
    /// Noise reduction strength (`0.0..=1.0`, default `0.78`).
    pub denoise_strength: f32,
    /// STFT AI spectral noise reduction strength (`0.0..=1.0`, default `0.78`).
    pub ai_noise_strength: f32,
    /// Sibilance de-esser enabled.
    pub deesser_on: bool,
    /// De-esser reduction amount (`0.0..=1.0`, default `0.42`).
    pub deesser_amount: f32,
    /// Vocal compressor enabled.
    pub compressor_on: bool,
    /// Compressor threshold in dBFS (`-40.0..=0.0`, default `-18.0`).
    pub compressor_threshold_db: f32,
    /// Compressor ratio (`1.0..=12.0`, default `3.2`).
    pub compressor_ratio: f32,
    /// Compressor makeup gain in dB (`0.0..=18.0`, default `3.5`).
    pub compressor_makeup_db: f32,
    /// Automatic compressor makeup gain compensation (default `true`).
    pub comp_auto_makeup: bool,
    /// 3-band voice EQ enabled.
    pub eq_on: bool,
    /// Low-shelf bass / warmth gain in dB (`-12.0..=12.0`, default `1.5`).
    pub eq_low_db: f32,
    /// Mid presence / mud control in dB (`-12.0..=12.0`, default `-1.5`).
    pub eq_mid_db: f32,
    /// High-shelf air / clarity gain in dB (`-12.0..=12.0`, default `2.0`).
    pub eq_high_db: f32,
    /// Inverted-T (`⊥`) Tone / Color XY Pad X-axis: `-1.0..=1.0` (`< 0` Warmth, `> 0` Bright, default `0.0`).
    pub tone_x: f32,
    /// Inverted-T (`⊥`) Tone / Color XY Pad Y-axis: `0.0..=1.0` (Color / Tube Presence, default `0.0`).
    pub tone_y: f32,
    /// Active legacy fun voice effect (`Studio` = clean, or `Radio`/`Deep`/`Chipmunk`/`Robot`/`Megaphone`/`Cave`).
    pub fx: VoiceFx,
    /// Wet mix of the active legacy fun voice effect (`0.0..=1.0`, default `0.85`).
    pub fx_mix: f32,
    /// Independent Fun Effects (all toggleable independently & persisted in presets!).
    pub fun_fx: VoiceFxCfg,
    /// Pitch shift in semitones (`-40.0..=40.0`, default `0.0`).
    pub pitch_semitones: f32,
    /// Master output limiter ceiling in dBFS (`-6.0..=-0.1`, default `-0.8`).
    pub limiter_ceiling_db: f32,
    /// Coda Voice Tone (warmth/brightness tilt + vocal presence bell).
    pub voice_tone_on: bool,
    /// Voice Tone warmth/brightness tilt (`-1.0..=1.0`, negative = brighter, positive = warmer, default `0.0`).
    pub voice_tone_warmth: f32,
    /// Voice Tone 3 kHz vocal clarity presence (`0.0..=1.0`, default `0.35`).
    pub voice_tone_presence: f32,
    /// Coda Air Exciter (high-frequency harmonic shimmer).
    pub air_exciter_on: bool,
    /// Air Exciter harmonic drive (`0.0..=1.0`, default `0.45`).
    pub air_exciter_harmonics: f32,
    /// Air Exciter high-pass cutoff in kHz (`2.0..=12.0`, default `3.5`).
    pub air_exciter_range_khz: f32,
    /// Air Exciter wet mix (`0.0..=1.0`, default `0.50`).
    pub air_exciter_mix: f32,
    /// Coda Sub-Bass (sub-harmonic octave-down bass enhancer).
    pub sub_bass_on: bool,
    /// Sub-Bass depth (`0.0..=1.0`, default `0.40`).
    pub sub_bass_depth: f32,
    /// Sub-Bass target frequency in Hz (`40.0..=160.0`, default `95.0`).
    pub sub_bass_freq_hz: f32,
    /// Sub-Bass wet mix (`0.0..=1.0`, default `0.45`).
    pub sub_bass_mix: f32,
    /// Coda Ping-Pong Delay (stereo alternating L/R echo).
    pub ping_pong_on: bool,
    /// Ping-Pong Delay time in ms (`60.0..=800.0`, default `280.0`).
    pub ping_pong_time_ms: f32,
    /// Ping-Pong Delay feedback (`0.0..=0.85`, default `0.45`).
    pub ping_pong_feedback: f32,
    /// Ping-Pong Delay wet mix (`0.0..=1.0`, default `0.35`).
    pub ping_pong_mix: f32,
}

/// Independent toggleable Fun FX chain (persisted on `VoiceDspSettings` AND inside every `VoicePreset`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceFxCfg {
    pub ear_destroyer: bool,
    pub ear_destroyer_amt: f32,
    pub autotune: bool,
    pub autotune_speed: f32,
    /// Musical root key (`0..=11`: C, C#, D, ..., B; default `0` = C).
    pub autotune_key: u8,
    /// Musical scale (`0` = Chromatic, `1` = Major, `2` = Minor; default `1` = Major).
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
}

impl Default for VoiceFxCfg {
    fn default() -> Self {
        Self {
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
        }
    }
}

impl VoiceFxCfg {
    pub fn repair(&mut self) {
        let clamp = |v: f32, lo: f32, hi: f32, fallback: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fallback }
        };
        self.ear_destroyer_amt = clamp(self.ear_destroyer_amt, 0.0, 1.0, 0.85);
        self.autotune_speed = clamp(self.autotune_speed, 0.0, 1.0, 0.85);
        self.autotune_key = self.autotune_key.min(11);
        self.autotune_scale = self.autotune_scale.min(2);
        self.pitch_semitones = clamp(self.pitch_semitones, -40.0, 40.0, 0.0);
        self.robot_freq = clamp(self.robot_freq, 60.0, 400.0, 135.0);
        self.robot_mix = clamp(self.robot_mix, 0.0, 1.0, 0.75);
        self.megaphone_drive = clamp(self.megaphone_drive, 0.0, 1.0, 0.65);
        self.reverb_size = clamp(self.reverb_size, 0.0, 1.0, 0.55);
        self.reverb_mix = clamp(self.reverb_mix, 0.0, 1.0, 0.35);
        self.bitcrush_amt = clamp(self.bitcrush_amt, 0.0, 1.0, 0.75);
        self.chopper_rate = clamp(self.chopper_rate, 2.0, 32.0, 12.0);
        self.chopper_depth = clamp(self.chopper_depth, 0.0, 1.0, 0.85);
        self.chorus_depth = clamp(self.chorus_depth, 0.0, 1.0, 0.75);
        self.chorus_mix = clamp(self.chorus_mix, 0.0, 1.0, 0.65);
        self.flanger_rate = clamp(self.flanger_rate, 0.1, 8.0, 1.2);
        self.flanger_depth = clamp(self.flanger_depth, 0.0, 1.0, 0.80);
        self.alien_rate = clamp(self.alien_rate, 0.3, 12.0, 3.2);
        self.alien_depth = clamp(self.alien_depth, 0.0, 1.0, 0.80);
    }
    pub const fn any_active(&self) -> bool {
        self.ear_destroyer
            || self.autotune
            || self.pitch_shift
            || self.robot
            || self.megaphone
            || self.reverb
            || self.bitcrush
            || self.chopper
            || self.chorus
            || self.flanger
            || self.alien_wah
    }
}

impl Default for VoiceDspSettings {
    fn default() -> Self {
        Self::clean_studio()
    }
}

impl VoiceDspSettings {
    pub fn clean_studio() -> Self {
        Self {
            high_pass: true,
            high_pass_hz: 85.0,
            gate_on: true,
            gate_threshold_db: -48.0,
            gate_hold_ms: 65.0,
            gate_release_ms: 140.0,
            denoise_on: false,
            denoise_strength: 0.45,
            ai_noise_strength: 0.45,
            deesser_on: true,
            deesser_amount: 0.42,
            compressor_on: true,
            compressor_threshold_db: -18.0,
            compressor_ratio: 3.2,
            compressor_makeup_db: 3.5,
            comp_auto_makeup: true,
            eq_on: true,
            eq_low_db: 1.5,
            eq_mid_db: -1.5,
            eq_high_db: 2.0,
            tone_x: 0.0,
            tone_y: 0.0,
            fx: VoiceFx::Studio,
            fx_mix: 0.0,
            fun_fx: VoiceFxCfg::default(),
            pitch_semitones: 0.0,
            limiter_ceiling_db: -0.8,
            voice_tone_on: false,
            voice_tone_warmth: 0.0,
            voice_tone_presence: 0.35,
            air_exciter_on: false,
            air_exciter_harmonics: 0.45,
            air_exciter_range_khz: 3.5,
            air_exciter_mix: 0.50,
            sub_bass_on: false,
            sub_bass_depth: 0.40,
            sub_bass_freq_hz: 95.0,
            sub_bass_mix: 0.45,
            ping_pong_on: false,
            ping_pong_time_ms: 280.0,
            ping_pong_feedback: 0.45,
            ping_pong_mix: 0.35,
        }
    }

    pub fn broadcast_warm() -> Self {
        Self {
            high_pass: true,
            high_pass_hz: 75.0,
            gate_on: true,
            gate_threshold_db: -46.0,
            gate_hold_ms: 75.0,
            gate_release_ms: 160.0,
            denoise_on: false,
            denoise_strength: 0.45,
            ai_noise_strength: 0.45,
            deesser_on: true,
            deesser_amount: 0.50,
            compressor_on: true,
            compressor_threshold_db: -21.0,
            compressor_ratio: 4.2,
            compressor_makeup_db: 5.0,
            comp_auto_makeup: true,
            eq_on: true,
            eq_low_db: 4.0,
            eq_mid_db: -2.0,
            eq_high_db: 2.5,
            tone_x: -0.35,
            tone_y: 0.35,
            fx: VoiceFx::Studio,
            fx_mix: 0.0,
            fun_fx: VoiceFxCfg::default(),
            pitch_semitones: 0.0,
            limiter_ceiling_db: -0.6,
            voice_tone_on: true,
            voice_tone_warmth: 0.35,
            voice_tone_presence: 0.45,
            air_exciter_on: true,
            air_exciter_harmonics: 0.35,
            air_exciter_range_khz: 4.2,
            air_exciter_mix: 0.35,
            sub_bass_on: true,
            sub_bass_depth: 0.30,
            sub_bass_freq_hz: 85.0,
            sub_bass_mix: 0.25,
            ping_pong_on: false,
            ping_pong_time_ms: 280.0,
            ping_pong_feedback: 0.45,
            ping_pong_mix: 0.35,
        }
    }

    pub fn gaming_clear() -> Self {
        Self {
            high_pass: true,
            high_pass_hz: 105.0,
            gate_on: true,
            gate_threshold_db: -40.0,
            gate_hold_ms: 55.0,
            gate_release_ms: 120.0,
            denoise_on: true,
            denoise_strength: 0.50,
            ai_noise_strength: 0.50,
            deesser_on: true,
            deesser_amount: 0.45,
            compressor_on: true,
            compressor_threshold_db: -19.0,
            compressor_ratio: 3.8,
            compressor_makeup_db: 4.0,
            comp_auto_makeup: true,
            eq_on: true,
            eq_low_db: -1.0,
            eq_mid_db: 1.5,
            eq_high_db: 3.0,
            tone_x: 0.25,
            tone_y: 0.20,
            fx: VoiceFx::Studio,
            fx_mix: 0.0,
            fun_fx: VoiceFxCfg::default(),
            pitch_semitones: 0.0,
            limiter_ceiling_db: -0.8,
            voice_tone_on: true,
            voice_tone_warmth: -0.20,
            voice_tone_presence: 0.60,
            air_exciter_on: false,
            air_exciter_harmonics: 0.45,
            air_exciter_range_khz: 3.5,
            air_exciter_mix: 0.50,
            sub_bass_on: false,
            sub_bass_depth: 0.40,
            sub_bass_freq_hz: 95.0,
            sub_bass_mix: 0.45,
            ping_pong_on: false,
            ping_pong_time_ms: 280.0,
            ping_pong_feedback: 0.45,
            ping_pong_mix: 0.35,
        }
    }

    pub fn fun_radio() -> Self {
        Self {
            high_pass: true,
            high_pass_hz: 160.0,
            gate_on: true,
            gate_threshold_db: -42.0,
            gate_hold_ms: 65.0,
            gate_release_ms: 140.0,
            denoise_on: true,
            denoise_strength: 0.60,
            ai_noise_strength: 0.60,
            deesser_on: false,
            deesser_amount: 0.30,
            compressor_on: true,
            compressor_threshold_db: -22.0,
            compressor_ratio: 5.0,
            compressor_makeup_db: 4.5,
            comp_auto_makeup: true,
            eq_on: true,
            eq_low_db: -4.0,
            eq_mid_db: 4.5,
            eq_high_db: -2.0,
            tone_x: 0.0,
            tone_y: 0.30,
            fx: VoiceFx::Studio,
            fx_mix: 0.0,
            fun_fx: VoiceFxCfg { megaphone: true, megaphone_drive: 0.55, ..VoiceFxCfg::default() },
            pitch_semitones: 0.0,
            limiter_ceiling_db: -0.8,
            voice_tone_on: false,
            voice_tone_warmth: 0.0,
            voice_tone_presence: 0.35,
            air_exciter_on: false,
            air_exciter_harmonics: 0.45,
            air_exciter_range_khz: 3.5,
            air_exciter_mix: 0.50,
            sub_bass_on: false,
            sub_bass_depth: 0.40,
            sub_bass_freq_hz: 95.0,
            sub_bass_mix: 0.45,
            ping_pong_on: false,
            ping_pong_time_ms: 280.0,
            ping_pong_feedback: 0.45,
            ping_pong_mix: 0.35,
        }
    }

    pub fn repair(&mut self) {
        let clamp = |v: f32, lo: f32, hi: f32, fallback: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fallback }
        };
        self.high_pass_hz = clamp(self.high_pass_hz, 40.0, 240.0, 85.0);
        self.gate_threshold_db = clamp(self.gate_threshold_db, -80.0, -10.0, -48.0);
        self.gate_hold_ms = clamp(self.gate_hold_ms, 5.0, 400.0, 65.0);
        self.gate_release_ms = clamp(self.gate_release_ms, 20.0, 600.0, 140.0);
        self.denoise_strength = clamp(self.denoise_strength, 0.0, 1.0, 0.45);
        self.ai_noise_strength = clamp(self.ai_noise_strength, 0.0, 1.0, self.denoise_strength);
        self.deesser_amount = clamp(self.deesser_amount, 0.0, 1.0, 0.42);
        self.compressor_threshold_db = clamp(self.compressor_threshold_db, -40.0, 0.0, -18.0);
        self.compressor_ratio = clamp(self.compressor_ratio, 1.0, 12.0, 3.2);
        self.compressor_makeup_db = clamp(self.compressor_makeup_db, 0.0, 18.0, 3.5);
        self.eq_low_db = clamp(self.eq_low_db, -12.0, 12.0, 1.5);
        self.eq_mid_db = clamp(self.eq_mid_db, -12.0, 12.0, -1.5);
        self.eq_high_db = clamp(self.eq_high_db, -12.0, 12.0, 2.0);
        self.tone_x = clamp(self.tone_x, -1.0, 1.0, 0.0);
        self.tone_y = clamp(self.tone_y, 0.0, 1.0, 0.0);
        self.fx = VoiceFx::Studio;
        self.fx_mix = 0.0;
        self.fun_fx.repair();
        if !self.fun_fx.pitch_shift {
            self.pitch_semitones = 0.0;
        }
        self.pitch_semitones = clamp(self.pitch_semitones, -40.0, 40.0, 0.0);
        self.limiter_ceiling_db = clamp(self.limiter_ceiling_db, -6.0, -0.1, -0.8);
        self.voice_tone_warmth = clamp(self.voice_tone_warmth, -1.0, 1.0, 0.0);
        self.voice_tone_presence = clamp(self.voice_tone_presence, 0.0, 1.0, 0.35);
        self.air_exciter_harmonics = clamp(self.air_exciter_harmonics, 0.0, 1.0, 0.45);
        self.air_exciter_range_khz = clamp(self.air_exciter_range_khz, 2.0, 12.0, 3.5);
        self.air_exciter_mix = clamp(self.air_exciter_mix, 0.0, 1.0, 0.50);
        self.sub_bass_depth = clamp(self.sub_bass_depth, 0.0, 1.0, 0.40);
        self.sub_bass_freq_hz = clamp(self.sub_bass_freq_hz, 40.0, 160.0, 95.0);
        self.sub_bass_mix = clamp(self.sub_bass_mix, 0.0, 1.0, 0.45);
        self.ping_pong_time_ms = clamp(self.ping_pong_time_ms, 60.0, 800.0, 280.0);
        self.ping_pong_feedback = clamp(self.ping_pong_feedback, 0.0, 0.92, 0.45);
        self.ping_pong_mix = clamp(self.ping_pong_mix, 0.0, 1.0, 0.35);
    }
}

/// One named Voice Mixer preset (built-in curated starter or user-created custom preset).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoicePreset {
    pub id: String,
    pub name: String,
    /// True for user-created custom presets that can be renamed or deleted.
    pub custom: bool,
    pub dsp: VoiceDspSettings,
}

impl Default for VoicePreset {
    fn default() -> Self {
        Self {
            id: "clean-studio".into(),
            name: "Clean Studio".into(),
            custom: false,
            dsp: VoiceDspSettings::clean_studio(),
        }
    }
}

impl VoicePreset {
    /// Four curated starter presets shipped out of the box.
    pub fn defaults() -> Vec<VoicePreset> {
        vec![
            VoicePreset { id: "clean-studio".into(), name: "Clean Studio".into(), custom: false, dsp: VoiceDspSettings::clean_studio() },
            VoicePreset { id: "broadcast-warm".into(), name: "Broadcast Warm".into(), custom: false, dsp: VoiceDspSettings::broadcast_warm() },
            VoicePreset { id: "gaming-clear".into(), name: "Gaming Clear".into(), custom: false, dsp: VoiceDspSettings::gaming_clear() },
            VoicePreset { id: "fun-radio".into(), name: "Fun Radio".into(), custom: false, dsp: VoiceDspSettings::fun_radio() },
        ]
    }
}

/// Native Coda / VoxMix Voice Mixer configuration (`[voice]` section in `config.toml`).
/// `enabled` defaults to `false` so zero audio threads or DSP buffers are allocated while idle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceMixerConfig {
    pub enabled: bool,
    /// Master bypass toggle for all Voice FX & DSP (`false` = raw clean dry mic pass-through).
    #[serde(default = "yes")]
    pub fx_enabled: bool,
    /// Active preset ID remembered across restarts.
    pub active_preset: String,
    /// Curated starter presets plus user-created custom presets (all presets can be deleted cleanly).
    pub presets: Vec<VoicePreset>,
    /// Set to `true` once starter presets have been initialized so deleting every preset stays empty across restarts.
    #[serde(default)]
    pub presets_initialized: bool,
    /// Selected WASAPI capture (microphone) endpoint ID (empty = system default capture).
    pub input_device: String,
    /// Hardware Output Bus A1 (Speakers / Headphones monitor; migrates legacy `monitor_device`).
    #[serde(alias = "monitor_device")]
    pub out_a1_device: String,
    /// Optional Hardware Output Bus A2.
    pub out_a2_device: String,
    /// Virtual Output Bus B1 (`Coda Virtual Mic` / `CABLE Input`; migrates legacy `virtual_output`).
    #[serde(alias = "virtual_output")]
    pub out_b1_device: String,
    /// Optional Virtual Output Bus B2.
    pub out_b2_device: String,
    /// Route processed mic to Hardware Bus A1 (sidetone monitor; migrates legacy `monitor_on`).
    #[serde(alias = "monitor_on")]
    pub send_a1: bool,
    /// Route processed mic to Hardware Bus A2.
    pub send_a2: bool,
    /// Route processed mic to Virtual Bus B1 (default `true` so apps hear your virtual mic immediately!).
    pub send_b1: bool,
    /// Route processed mic to Virtual Bus B2.
    pub send_b2: bool,
    /// Mute processed mic channel.
    pub mic_mute: bool,
    /// Sum capture mic to mono before stereo DSP (default `true`).
    pub mic_mono: bool,
    /// Mic stereo pan (`-1.0..=1.0`, default `0.0`).
    pub mic_pan: f32,
    /// Microphone input gain in dB (`-24.0..=18.0`, default `0.0`).
    pub input_gain_db: f32,
    /// Legacy linear `input_gain` from `v0.7.0` (auto-migrated into `input_gain_db` on load, never re-serialized).
    #[serde(default, skip_serializing)]
    pub input_gain: Option<f32>,
    /// Monitor (A1/A2) output gain (`0.0..=2.0`, default `0.75`).
    pub monitor_gain: f32,
    /// Single-app audio routing: optional running audio app key/exe name mixed into buses.
    pub routed_app: Option<String>,
    /// Routed app mix gain (`0.0..=1.5`, default `0.80`).
    pub routed_app_gain: f32,
    /// Route the selected app to Hardware Bus A1 (default `false`).
    pub app_send_a1: bool,
    /// Route the selected app to Virtual Bus B1 (default `true`).
    pub app_send_b1: bool,
    /// Push-to-Talk (PTT) enabled (`false` = open mic, `true` = transmit only while `ptt_vk` is held).
    pub ptt_enabled: bool,
    /// Win32 virtual key code held for Push-to-Talk (default `0x56` = `'V'`).
    pub ptt_vk: u32,
    /// Clickless release tail after releasing Push-to-Talk key in ms (`20..=1500`, default `160`).
    pub ptt_release_ms: u32,
    /// Live edited DSP parameters persisted automatically across restarts.
    pub dsp: VoiceDspSettings,
    /// True when `dsp` has live overrides differing from the active preset baseline.
    pub custom_overrides: bool,
}

impl Default for VoiceMixerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            fx_enabled: true,
            active_preset: "clean-studio".into(),
            presets: VoicePreset::defaults(),
            presets_initialized: true,
            input_device: String::new(),
            out_a1_device: String::new(),
            out_a2_device: String::new(),
            out_b1_device: String::new(),
            out_b2_device: String::new(),
            send_a1: false,
            send_a2: false,
            send_b1: true,
            send_b2: false,
            mic_mute: false,
            mic_mono: true,
            mic_pan: 0.0,
            input_gain_db: 0.0,
            input_gain: None,
            monitor_gain: 0.75,
            routed_app: None,
            routed_app_gain: 0.80,
            app_send_a1: false,
            app_send_b1: true,
            ptt_enabled: false,
            ptt_vk: 0x56,
            ptt_release_ms: 160,
            dsp: VoiceDspSettings::clean_studio(),
            custom_overrides: false,
        }
    }
}

impl VoiceMixerConfig {
    /// Linear multiplier equivalent of `input_gain_db` (`0 dB -> 1.0`).
    pub fn input_gain_linear(&self) -> f32 {
        10.0_f32.powf(self.input_gain_db / 20.0)
    }

    /// Switch to preset `id`, loading its DSP settings and clearing `custom_overrides`.
    pub fn select_preset(&mut self, id: &str) -> bool {
        let Some(p) = self.presets.iter().find(|p| p.id == id) else {
            return false;
        };
        self.active_preset = p.id.clone();
        self.dsp = p.dsp;
        self.custom_overrides = false;
        true
    }

    /// Save the current live `dsp` settings as a named custom preset (updating in place if name matches).
    pub fn save_custom_preset(&mut self, name: &str) -> String {
        let clean = name.trim();
        let label = if clean.is_empty() { "Custom Preset" } else { clean };
        if let Some(existing) = self.presets.iter_mut().find(|p| p.name.eq_ignore_ascii_case(label)) {
            existing.dsp = self.dsp;
            self.active_preset = existing.id.clone();
            self.custom_overrides = false;
            return existing.id.clone();
        }
        let slug: String = label
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect();
        let base = slug.trim_matches('-');
        let base = if base.is_empty() { "preset" } else { base };
        let mut id = format!("custom:{base}");
        let mut n = 2usize;
        while self.presets.iter().any(|p| p.id == id) {
            id = format!("custom:{base}-{n}");
            n += 1;
        }
        self.presets.push(VoicePreset {
            id: id.clone(),
            name: label.to_string(),
            custom: true,
            dsp: self.dsp,
        });
        self.presets_initialized = true;
        self.active_preset = id.clone();
        self.custom_overrides = false;
        id
    }

    /// Delete ANY preset (starter or custom), including the final remaining preset.
    /// Returns the removed `VoicePreset` so the shell can offer 4.5s `Pill::Undo` (`Ctrl+Z`).
    pub fn delete_preset(&mut self, id: &str) -> Option<VoicePreset> {
        let pos = self.presets.iter().position(|p| p.id == id)?;
        let removed = self.presets.remove(pos);
        self.presets_initialized = true;
        if self.active_preset == id {
            if let Some(first) = self.presets.first() {
                self.active_preset = first.id.clone();
                self.dsp = first.dsp;
                self.custom_overrides = false;
            } else {
                self.active_preset.clear();
            }
        }
        Some(removed)
    }

    /// Backwards-compatible alias for `delete_preset`.
    pub fn delete_custom_preset(&mut self, id: &str) -> bool {
        self.delete_preset(id).is_some()
    }

    /// Restore any missing curated starter presets without deleting custom presets.
    pub fn restore_default_presets(&mut self) {
        self.presets_initialized = true;
        for def in VoicePreset::defaults() {
            if !self.presets.iter().any(|p| p.id == def.id) {
                self.presets.push(def);
            }
        }
    }

    /// Reset live `dsp` back to the active preset baseline.
    pub fn reset_active_preset(&mut self) {
        if let Some(p) = self.presets.iter().find(|p| p.id == self.active_preset) {
            self.dsp = p.dsp;
            self.custom_overrides = false;
        }
    }

    pub fn repair(&mut self) {
        if self.presets.is_empty() {
            if !self.presets_initialized {
                self.presets = VoicePreset::defaults();
                self.presets_initialized = true;
            }
        } else {
            self.presets_initialized = true;
        }
        let mut seen = std::collections::HashSet::new();
        for (idx, p) in self.presets.iter_mut().enumerate() {
            if p.id.trim().is_empty() {
                p.id = format!("preset-{}", idx + 1);
            }
            if p.name.trim().is_empty() {
                p.name = p.id.clone();
            }
            p.dsp.repair();
        }
        self.presets.retain(|p| seen.insert(p.id.clone()));
        if self.presets.is_empty() {
            self.active_preset.clear();
        } else if !self.presets.iter().any(|p| p.id == self.active_preset) {
            self.active_preset = self.presets.first().map(|p| p.id.clone()).unwrap_or_default();
        }
        // Seamless v0.7.0 linear `input_gain` -> v0.7.1 `input_gain_db` migration.
        if let Some(lin) = self.input_gain.take() {
            if self.input_gain_db == 0.0 && lin.is_finite() && (lin - 1.0).abs() > 1e-4 {
                self.input_gain_db = if lin <= 1e-4 { -24.0 } else { (20.0 * lin.log10()).clamp(-24.0, 18.0) };
            }
        }
        self.input_gain_db = if self.input_gain_db.is_finite() { self.input_gain_db.clamp(-24.0, 18.0) } else { 0.0 };
        self.mic_pan = if self.mic_pan.is_finite() { self.mic_pan.clamp(-1.0, 1.0) } else { 0.0 };
        self.monitor_gain = if self.monitor_gain.is_finite() { self.monitor_gain.clamp(0.0, 2.0) } else { 0.75 };
        self.routed_app_gain = if self.routed_app_gain.is_finite() { self.routed_app_gain.clamp(0.0, 1.5) } else { 0.80 };
        if self.routed_app.as_deref().is_some_and(|s| s.trim().is_empty()) {
            self.routed_app = None;
        }
        if self.ptt_vk == 0 || self.ptt_vk > 0xFE {
            self.ptt_vk = 0x56;
        }
        self.ptt_release_ms = self.ptt_release_ms.clamp(20, 1500);
        self.dsp.repair();
    }
}

/// Modifier bitmask constants matching `lumo_platform::keys::{MOD_CTRL, MOD_ALT, MOD_SHIFT, MOD_WIN}`.
pub const MOD_CTRL: u8 = 1;
pub const MOD_ALT: u8 = 2;
pub const MOD_SHIFT: u8 = 4;
pub const MOD_WIN: u8 = 8;

/// One customizable global keyboard shortcut (`mods` bitmask + Win32 virtual key; `vk == 0` = disabled/unbound).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyBinding {
    pub mods: u8,
    pub vk: u16,
}

impl KeyBinding {
    pub const fn new(mods: u8, vk: u16) -> Self {
        Self { mods, vk }
    }
    pub const fn disabled() -> Self {
        Self { mods: 0, vk: 0 }
    }
    pub const fn is_enabled(self) -> bool {
        self.vk != 0
    }
    pub fn repair(&mut self) {
        self.mods &= MOD_CTRL | MOD_ALT | MOD_SHIFT | MOD_WIN;
        if self.vk == 0 {
            self.mods = 0;
        }
    }
}

/// Customizable 2-key/3-key global Lumo shortcut commands (action IDs match `lumo_platform::keys::custom_action::*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutCmd {
    MuteMic,
    Deafen,
    MuteSystem,
    VoiceToggle,
    VoiceNextPreset,
    OpenVoice,
    OpenVault,
    OpenShelf,
}

impl ShortcutCmd {
    pub const ALL: &'static [ShortcutCmd] = &[
        ShortcutCmd::MuteMic,
        ShortcutCmd::Deafen,
        ShortcutCmd::MuteSystem,
        ShortcutCmd::VoiceToggle,
        ShortcutCmd::VoiceNextPreset,
        ShortcutCmd::OpenVoice,
        ShortcutCmd::OpenVault,
        ShortcutCmd::OpenShelf,
    ];
    pub const fn action_id(self) -> u8 {
        match self {
            ShortcutCmd::MuteMic => 1,
            ShortcutCmd::Deafen => 2,
            ShortcutCmd::MuteSystem => 3,
            ShortcutCmd::VoiceToggle => 4,
            ShortcutCmd::VoiceNextPreset => 5,
            ShortcutCmd::OpenVoice => 6,
            ShortcutCmd::OpenVault => 7,
            ShortcutCmd::OpenShelf => 8,
        }
    }
    pub const fn from_action_id(id: u8) -> Option<Self> {
        match id {
            1 => Some(ShortcutCmd::MuteMic),
            2 => Some(ShortcutCmd::Deafen),
            3 => Some(ShortcutCmd::MuteSystem),
            4 => Some(ShortcutCmd::VoiceToggle),
            5 => Some(ShortcutCmd::VoiceNextPreset),
            6 => Some(ShortcutCmd::OpenVoice),
            7 => Some(ShortcutCmd::OpenVault),
            8 => Some(ShortcutCmd::OpenShelf),
            _ => None,
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            ShortcutCmd::MuteMic => "Mute microphone",
            ShortcutCmd::Deafen => "Deafen call / audio",
            ShortcutCmd::MuteSystem => "Mute system sound",
            ShortcutCmd::VoiceToggle => "Toggle Voice Mixer",
            ShortcutCmd::VoiceNextPreset => "Next Voice Mixer preset",
            ShortcutCmd::OpenVoice => "Open Voice Mixer",
            ShortcutCmd::OpenVault => "Open Passwords vault",
            ShortcutCmd::OpenShelf => "Open File Shelf",
        }
    }
    pub const fn default_binding(self) -> KeyBinding {
        match self {
            ShortcutCmd::MuteMic => KeyBinding::new(MOD_CTRL, 0x78),         // Ctrl+F9
            ShortcutCmd::Deafen => KeyBinding::new(MOD_CTRL, 0x79),          // Ctrl+F10
            ShortcutCmd::MuteSystem => KeyBinding::new(MOD_CTRL, 0x77),      // Ctrl+F8
            ShortcutCmd::VoiceToggle => KeyBinding::new(MOD_CTRL, 0x7A),     // Ctrl+F11
            ShortcutCmd::VoiceNextPreset => KeyBinding::new(MOD_CTRL, 0x7B), // Ctrl+F12
            ShortcutCmd::OpenVoice => KeyBinding::new(MOD_CTRL, 0x76),       // Ctrl+F7
            ShortcutCmd::OpenVault => KeyBinding::new(MOD_CTRL, 0x75),       // Ctrl+F6
            ShortcutCmd::OpenShelf => KeyBinding::new(MOD_CTRL, 0x74),       // Ctrl+F5
        }
    }
}

/// Persisted customizable 2-key/3-key global shortcut bindings (`[keys.commands]` in `config.toml`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomShortcuts {
    pub mute_mic: KeyBinding,
    pub deafen: KeyBinding,
    pub mute_system: KeyBinding,
    pub voice_toggle: KeyBinding,
    pub voice_next_preset: KeyBinding,
    pub open_voice: KeyBinding,
    pub open_vault: KeyBinding,
    pub open_shelf: KeyBinding,
}

impl Default for CustomShortcuts {
    fn default() -> Self {
        Self {
            mute_mic: ShortcutCmd::MuteMic.default_binding(),
            deafen: ShortcutCmd::Deafen.default_binding(),
            mute_system: ShortcutCmd::MuteSystem.default_binding(),
            voice_toggle: ShortcutCmd::VoiceToggle.default_binding(),
            voice_next_preset: ShortcutCmd::VoiceNextPreset.default_binding(),
            open_voice: ShortcutCmd::OpenVoice.default_binding(),
            open_vault: ShortcutCmd::OpenVault.default_binding(),
            open_shelf: ShortcutCmd::OpenShelf.default_binding(),
        }
    }
}

impl CustomShortcuts {
    pub fn get(&self, cmd: ShortcutCmd) -> KeyBinding {
        match cmd {
            ShortcutCmd::MuteMic => self.mute_mic,
            ShortcutCmd::Deafen => self.deafen,
            ShortcutCmd::MuteSystem => self.mute_system,
            ShortcutCmd::VoiceToggle => self.voice_toggle,
            ShortcutCmd::VoiceNextPreset => self.voice_next_preset,
            ShortcutCmd::OpenVoice => self.open_voice,
            ShortcutCmd::OpenVault => self.open_vault,
            ShortcutCmd::OpenShelf => self.open_shelf,
        }
    }
    pub fn set(&mut self, cmd: ShortcutCmd, mut binding: KeyBinding) {
        binding.repair();
        match cmd {
            ShortcutCmd::MuteMic => self.mute_mic = binding,
            ShortcutCmd::Deafen => self.deafen = binding,
            ShortcutCmd::MuteSystem => self.mute_system = binding,
            ShortcutCmd::VoiceToggle => self.voice_toggle = binding,
            ShortcutCmd::VoiceNextPreset => self.voice_next_preset = binding,
            ShortcutCmd::OpenVoice => self.open_voice = binding,
            ShortcutCmd::OpenVault => self.open_vault = binding,
            ShortcutCmd::OpenShelf => self.open_shelf = binding,
        }
    }
    pub fn reset_all(&mut self) {
        *self = Self::default();
    }
    pub fn repair(&mut self) {
        for cmd in ShortcutCmd::ALL {
            let mut b = self.get(*cmd);
            b.repair();
            self.set(*cmd, b);
        }
    }
    /// Export enabled bindings as `(action_id, mod_mask, vk)` tuples for `lumo_platform::keys::set_custom_bindings`.
    pub fn to_platform_bindings(&self) -> Vec<(u8, u8, u16)> {
        ShortcutCmd::ALL
            .iter()
            .filter_map(|cmd| {
                let b = self.get(*cmd);
                b.is_enabled().then_some((cmd.action_id(), b.mods, b.vk))
            })
            .collect()
    }
}

/// Global keyboard shortcuts section (`[keys]` in `config.toml`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeysConfig {
    pub commands: CustomShortcuts,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PairedPhone {
    pub id: String,
    pub name: String,
    pub token: String,
    pub added_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DropCfg {
    /// Stable 16-hex identifier for this PC used in UDP discovery and pairing.
    pub pc_id: String,
    /// Keep the 0%-CPU blocking receiver alive in the background when paired phones exist.
    pub always_ready: bool,
    /// Phones authorized to transfer files/text with `X-Lumo-Token`.
    pub paired: Vec<PairedPhone>,
}

impl DropCfg {
    pub fn should_auto_start(&self) -> bool {
        self.always_ready && !self.paired.is_empty()
    }

    pub fn ensure_pc_id(&mut self) -> &str {
        if !is_hex_len(&self.pc_id, 16) {
            self.pc_id = generate_pc_id();
        }
        &self.pc_id
    }

    pub fn paired_tokens(&self) -> Vec<String> {
        self.paired.iter().map(|p| p.token.clone()).filter(|t| !t.is_empty()).collect()
    }

    pub fn upsert_paired(&mut self, mut phone: PairedPhone) {
        phone.id = phone.id.trim().to_string();
        phone.name = phone.name.trim().to_string();
        phone.token = phone.token.trim().to_string();
        if phone.token.is_empty() {
            return;
        }
        if phone.name.is_empty() {
            phone.name = "Android Phone".into();
        }
        if let Some(existing) = self
            .paired
            .iter_mut()
            .find(|p| (!phone.id.is_empty() && p.id == phone.id) || p.token.eq_ignore_ascii_case(&phone.token))
        {
            *existing = phone;
        } else {
            self.paired.push(phone);
        }
    }

    pub fn remove_paired(&mut self, id: &str) -> bool {
        let before = self.paired.len();
        self.paired.retain(|p| p.id != id);
        self.paired.len() != before
    }

    pub fn repair(&mut self) {
        self.pc_id = self.pc_id.trim().to_ascii_lowercase();
        let mut seen = std::collections::HashSet::new();
        self.paired.retain_mut(|p| {
            p.id = p.id.trim().to_string();
            p.name = p.name.trim().to_string();
            p.token = p.token.trim().to_ascii_lowercase();
            if p.token.is_empty() {
                return false;
            }
            if p.name.is_empty() {
                p.name = "Android Phone".into();
            }
            if p.id.is_empty() {
                p.id = p.token.chars().take(16).collect();
            }
            seen.insert(p.token.clone())
        });
    }
}

fn is_hex_len(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn generate_pc_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let pid = std::process::id() as u64;
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    let mut h: u64 = 0xCBF2_9CE4_8422_2325 ^ (nanos as u64) ^ ((nanos >> 64) as u64).rotate_left(17) ^ pid.rotate_left(31);
    for b in host.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01B3);
    }
    let stack_hint = (&h as *const u64) as usize as u64;
    h ^= stack_hint;
    h = h.wrapping_add(0x9E37_79B9_7F4A_7C15);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 31;
    format!("{h:016x}")
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub look: Look,
    pub bar: Bar,
    pub home: Home,
    pub weather: WeatherCfg,
    pub search: SearchCfg,
    pub alerts: Alerts,
    pub games: Games,
    pub feeds: Feeds,
    pub ai: Ai,
    pub vault: VaultConfig,
    pub mail: MailConfig,
    pub spaces: SpacesCfg,
    pub voice: VoiceMixerConfig,
    pub keys: KeysConfig,
    pub cursors: CursorConfig,
    pub drop: DropCfg,
    pub capture: CaptureConfig,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// `auto`, or the code of one of the languages in `i18n`.
    pub language: String,
    pub name: String,
    pub size: Size,
    pub replace_taskbar: bool,
    pub win_key: bool,
    pub alt_tab: bool,
    pub media_keys: bool,
    /// Win+V opens our list of copied things.
    pub clips_key: bool,
    pub clock: Clock,
    pub week_starts_monday: bool,
    pub welcomed: bool,
    /// Ask GitHub for new versions.
    pub updates: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub theme: Theme,
    /// Global visual theme applied everywhere (defaults to `ColorTheme::PureBlack`).
    pub color_theme: ColorTheme,
    /// Optional per-part theme overrides (e.g. Bar, Start, Quick Settings, Home, Notifications, Settings).
    pub part_themes: BTreeMap<ThemePart, ColorTheme>,
    pub glass: Glass,
    pub panel_look: PanelLook,
    /// Per-panel shape/layout overrides keyed by panel ID (`"settings"`, `"wifi"`, `"sound"`, `"day"`, `"music"`, `"start"`, etc.).
    pub panel_styles: BTreeMap<String, PanelStyle>,
    /// Expanded Music player layout preset (`Original`, `Pebbles`, `Poster`, `Ink`, `TintedCards`, `Vinyl`, `Mini`).
    pub music_style: MusicStyle,
    /// Procedural desktop wallpaper preset & accent color override.
    pub wallpaper: WallpaperCfg,
    /// Subtle flat panel hairline border; off by default for pure matte surfaces.
    pub outline: bool,
    /// Enable GPU spring animations across the app regardless of Windows VisualFX flags.
    pub animations: bool,
    /// Smoothly animate apps collapsing into and opening out of their taskbar icon.
    pub window_anim: bool,
    /// 0.3 (clear) – 0.95 (nearly solid).
    pub tint: f32,
    /// Optional custom hex accent (`""` = active theme's unified accent).
    pub accent: String,
    pub font: String,
    pub style: MotionStyle,
    pub speed: MotionSpeed,
    pub marquee: bool,
    pub album_colour: bool,
}

impl Look {
    /// Resolve the active `ColorTheme` for `part` (falls back to global `color_theme`).
    pub fn theme_for(&self, part: ThemePart) -> ColorTheme {
        if part == ThemePart::Everywhere {
            return self.color_theme;
        }
        self.part_themes.get(&part).copied().unwrap_or(self.color_theme)
    }
    /// Apply `theme` either everywhere (clearing per-part overrides & conflicting accent) or to one specific UI part.
    pub fn set_theme(&mut self, part: ThemePart, theme: ColorTheme) {
        if part == ThemePart::Everywhere {
            self.color_theme = theme;
            self.part_themes.clear();
            self.accent.clear();
        } else if theme == self.color_theme {
            self.part_themes.remove(&part);
        } else {
            self.part_themes.insert(part, theme);
        }
    }
    /// Resolve the active `PanelStyle` for one panel key (`"quick"`, `"wifi"`, `"day"`, etc.).
    pub fn panel_style_for(&self, panel: &str) -> PanelStyle {
        self.panel_styles
            .get(panel)
            .copied()
            .unwrap_or_else(|| PanelStyle::from_panel_look(self.panel_look))
    }
    /// Set a per-panel style override (removing the entry when it matches the global default).
    pub fn set_panel_style(&mut self, panel: &str, style: PanelStyle) {
        if style == PanelStyle::from_panel_look(self.panel_look) {
            self.panel_styles.remove(panel);
        } else {
            self.panel_styles.insert(panel.to_string(), style);
        }
    }
    /// Clear a per-part override so it inherits the global theme again.
    pub fn reset_part(&mut self, part: ThemePart) {
        if part != ThemePart::Everywhere {
            self.part_themes.remove(&part);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bar {
    pub edge: Edge,
    pub order: Vec<Island>,
    pub all_screens: bool,
    /// Only with a bar on every screen.
    pub apps_on: AppsOn,
    /// Open panels beside the bar without moving its islands.
    pub floating_panels: bool,
    pub hide: Hide,
    /// Only while the bar never hides.
    pub reserve_space: bool,
    /// Bar height in device-independent pixels (compact default: 36).
    pub height: f32,
    /// Gap between islands in device-independent pixels.
    pub gap: f32,
    /// App icon size in device-independent pixels.
    pub icon_size: f32,
    /// Which Start mark to display in the Apps island.
    pub start_icon: StartIcon,
    /// Color of the active running-app indicator bar.
    pub indicator: Indicator,
    /// Show the Search button in the Apps island.
    pub show_search: bool,
    /// Show the Task View / Window Switcher button in the Apps island.
    pub show_switcher: bool,
    /// Show the Clipboard button in the Apps island.
    pub show_clips: bool,
    /// What the center pill displays at rest.
    pub idle: PillIdle,
    pub magnify: bool,
    pub magnify_scale: f32,
    pub wave: bool,
    pub venom: bool,
    pub middle_click_closes: bool,
    pub labels: bool,
    pub disk: DiskShows,
    /// App ids. `None` until the first change: then the taskbar's own pins are used.
    pub pins: Option<Vec<String>>,
    pub hidden_apps: Vec<String>,
    pub icons: BTreeMap<String, String>,
    pub start_pins: Option<Vec<String>>,
    /// Named folders/groups of apps inside Start.
    pub start_groups: Vec<AppGroup>,
    /// Taskbar app groups shown as stacked-mini-icon tiles inside the Apps island.
    pub bar_groups: Vec<BarGroup>,
    /// Whether clicking a taskbar app group opens a floating popup (`Popup`) or expands inline on the bar (`Inline`).
    pub group_open: GroupOpen,
    /// Per-island Top / Bottom edge overrides (empty = all islands follow `cfg.bar.edge`).
    pub island_edges: BTreeMap<Island, FloatEdge>,
    /// Open Start menu and Search detached/floating centered above the bar (`false` = morph directly out of middle `Island::Pill`).
    /// Serialized as `float_center_start` so stale `center_start = true` auto-saved by v0.8.0/v0.8.1 resets cleanly to morphing from `Island::Pill`.
    #[serde(rename = "float_center_start")]
    pub center_start: bool,
    /// Persistent notification icon identities, in the order they were pinned.
    pub tray_pins: Vec<String>,
    /// Background tray app keys tucked away into the "Hidden apps" section.
    pub hidden_tray: Vec<String>,
    /// Persistent magnetic grid position (`Bottom`/`Top`, slot `-4..=4`, default `Bottom`/`0`) for floating Live Activity.
    pub live_pos: LiveFloatPos,
}

impl Bar {
    /// Resolve the screen edge (`Top` or `Bottom`) for one island, falling back to `self.edge`.
    pub fn edge_for(&self, i: Island) -> Edge {
        self.island_edges.get(&i).map_or(self.edge, |e| e.to_edge())
    }
    /// Pin one island to the Top or Bottom screen edge (removes redundant override when matching `self.edge`).
    pub fn set_island_edge(&mut self, i: Island, edge: FloatEdge) {
        if edge.to_edge() == self.edge {
            self.island_edges.remove(&i);
        } else {
            self.island_edges.insert(i, edge);
        }
    }
    /// True when at least one visible island in `self.order` sits on the opposite edge from `self.edge`.
    pub fn has_split_edges(&self) -> bool {
        self.order.iter().any(|&i| self.edge_for(i) != self.edge)
    }
    /// Find the taskbar app group containing `app_id`, if any.
    pub fn group_for_app(&self, app_id: &str) -> Option<&BarGroup> {
        self.bar_groups.iter().find(|g| g.apps.iter().any(|a| a.eq_ignore_ascii_case(app_id)))
    }
    /// Remove `app_id` from every taskbar app group, dropping any group left empty.
    pub fn remove_app_from_groups(&mut self, app_id: &str) {
        for g in &mut self.bar_groups {
            g.apps.retain(|a| !a.eq_ignore_ascii_case(app_id));
        }
        self.bar_groups.retain(|g| !g.apps.is_empty());
    }
    /// Toggle a background tray app key in `hidden_tray`. Returns `true` if now hidden.
    pub fn toggle_hidden_tray(&mut self, key: &str) -> bool {
        let key = key.trim();
        if key.is_empty() {
            return false;
        }
        if self.hidden_tray.iter().any(|k| k.eq_ignore_ascii_case(key)) {
            self.hidden_tray.retain(|k| !k.eq_ignore_ascii_case(key));
            false
        } else {
            self.hidden_tray.push(key.to_owned());
            self.tray_pins.retain(|k| !k.eq_ignore_ascii_case(key));
            true
        }
    }
    pub fn is_tray_hidden(&self, key: &str) -> bool {
        self.hidden_tray.iter().any(|k| k.eq_ignore_ascii_case(key))
    }
    pub fn toggle_tray_pin(&mut self, key: &str) {
        if self.tray_pins.iter().any(|k| k == key) {
            self.tray_pins.retain(|k| k != key);
        } else {
            self.hidden_tray.retain(|k| !k.eq_ignore_ascii_case(key));
            self.tray_pins.push(key.to_owned());
            if !self.order.contains(&Island::Tray) {
                let at = self.order.iter().position(|i| *i == Island::Status).unwrap_or(0);
                self.order.insert(at, Island::Tray);
            }
        }
    }
}

impl Bar {
    pub const HEIGHT_MIN: f32 = 34.0;
    pub const HEIGHT_MAX: f32 = 54.0;
    pub const GAP_MIN: f32 = 2.0;
    pub const GAP_MAX: f32 = 16.0;
    pub const ICON_SIZE_MIN: f32 = 16.0;
    pub const ICON_SIZE_MAX: f32 = 32.0;
    pub const MAGNIFY_MIN: f32 = 1.02;
    pub const MAGNIFY_MAX: f32 = 1.35;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Home {
    pub media: bool,
    pub timer: bool,
    pub stash: bool,
    pub todo: bool,
    pub notifications: bool,
    pub calendar: bool,
    pub weather: bool,
    pub focus_minutes: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherCfg {
    pub town: Option<Town>,
    pub units: Units,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchCfg {
    pub engine: Engine,
    pub files: bool,
    pub recent: bool,
    /// Every app below the pins in Start; without it the search still finds them.
    pub all_apps: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alerts {
    pub do_not_disturb: bool,
    pub in_pill: bool,
    /// Where notification toasts and screenshot banners appear on screen.
    pub anchor: NotifyAnchor,
    /// Keep the live activity / call pill floating when the bar auto-hides (`false` = hides with bar).
    pub keep_live_visible: bool,
    /// Show live call, party & screen recording status in the live activity pill.
    pub live_calls: bool,
    /// Pop a bouncy live banner when a call or party starts or ends.
    pub call_banners: bool,
    /// Render a soft accent-tinted breathing pulse halo on incoming notifications and active call cards.
    pub pulse: bool,
    pub codes: bool,
    pub seconds: u32,
    pub agents: Agents,
    /// Screenshots appear briefly to be copied or dragged somewhere.
    pub shots: bool,
    /// Pop a clean banner when a Bluetooth device connects or drops to low battery (<= 15%).
    pub bt_battery_alerts: bool,
    /// Show live browser downloads and Explorer file copies in the Live Activity pill.
    pub live_transfers: bool,
    pub muted: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Games {
    pub step_aside: bool,
    pub exes: Vec<String>,
}

/// Non-secret IMAP account metadata stored in `config.toml`; passwords stay strictly in Windows Credential Manager.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MailAccountCfg {
    pub email: String,
    pub host: String,
    pub port: u16,
    pub provider: String,
}

/// Multi-account Mail entry in `cfg.mail.accounts` (passwords stay strictly in Windows Credential Manager).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MailAccount {
    pub id: String,
    pub provider: String,
    pub label: String,
    pub email: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub enabled: bool,
}

impl Default for MailAccount {
    fn default() -> Self {
        Self {
            id: String::new(),
            provider: String::new(),
            label: String::new(),
            email: String::new(),
            imap_host: String::new(),
            imap_port: 993,
            smtp_host: String::new(),
            smtp_port: 587,
            enabled: true,
        }
    }
}

impl MailAccount {
    pub fn from_legacy(old: &MailAccountCfg) -> Self {
        let email = old.email.trim().to_string();
        let id = if email.is_empty() {
            "mail:default".into()
        } else {
            format!("mail:{}", email.to_ascii_lowercase())
        };
        let label = email.split('@').next().unwrap_or(&email).to_string();
        Self {
            id,
            provider: old.provider.clone(),
            label,
            email,
            imap_host: old.host.clone(),
            imap_port: if old.port != 0 { old.port } else { 993 },
            smtp_host: String::new(),
            smtp_port: 587,
            enabled: true,
        }
    }
    pub fn to_legacy(&self) -> MailAccountCfg {
        MailAccountCfg {
            email: self.email.clone(),
            host: self.imap_host.clone(),
            port: self.imap_port,
            provider: self.provider.clone(),
        }
    }
}

/// Multi-account Mail configuration (`[mail]` section in `config.toml`).
/// Automatically migrates any legacy `[feeds].mail` entries or single `[mail]` fields on load.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MailConfig {
    pub accounts: Vec<MailAccount>,
    /// Legacy single-account fields kept for seamless migration if a user placed them under `[mail]`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub email: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
}

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Feeds {
    pub github: String,
    pub calendars: Vec<String>,
    pub clipboard: bool,
    pub mail: Vec<MailAccountCfg>,
}

choice!(
    /// Supported AI providers for the unified multi-account AI Hub and AI Island.
    AiProvider { Antigravity, Claude, Codex, Copilot, Gemini, Cursor, T3Code, Custom }
);

impl AiProvider {
    pub fn display_name(self) -> &'static str {
        match self {
            AiProvider::Antigravity => "Antigravity",
            AiProvider::Claude => "Claude",
            AiProvider::Codex => "Codex",
            AiProvider::Copilot => "GitHub Copilot",
            AiProvider::Gemini => "Gemini",
            AiProvider::Cursor => "Cursor",
            AiProvider::T3Code => "T3 Code",
            AiProvider::Custom => "Custom",
        }
    }
    pub fn default_auth(self) -> AiAuthKind {
        match self {
            AiProvider::Copilot => AiAuthKind::GitHubDevice,
            AiProvider::Custom => AiAuthKind::CustomUrl,
            AiProvider::Gemini => AiAuthKind::ApiKey,
            AiProvider::Antigravity | AiProvider::Claude | AiProvider::Codex | AiProvider::Cursor | AiProvider::T3Code => AiAuthKind::LocalAuto,
        }
    }
}

choice!(
    /// Authentication / connection method for an `AiAccount` (secrets live strictly in Windows Credential Manager).
    AiAuthKind { LocalAuto, ApiKey, OAuthToken, GitHubDevice, CustomUrl }
);

/// One connected AI account inside `cfg.ai.connections` (supports multiple accounts per provider).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiAccount {
    pub id: String,
    pub provider: AiProvider,
    pub label: String,
    pub handle: String,
    pub auth: AiAuthKind,
    pub endpoint: String,
    pub enabled: bool,
}

impl Default for AiAccount {
    fn default() -> Self {
        Self {
            id: String::new(),
            provider: AiProvider::Antigravity,
            label: String::new(),
            handle: String::new(),
            auth: AiAuthKind::LocalAuto,
            endpoint: String::new(),
            enabled: true,
        }
    }
}

choice!(
    /// Supported native password manager providers (`Bitwarden` / Vaultwarden and `ProtonPass`).
    VaultProvider { Bitwarden, ProtonPass }
);

impl VaultProvider {
    pub fn display_name(self) -> &'static str {
        match self {
            VaultProvider::Bitwarden => "Bitwarden",
            VaultProvider::ProtonPass => "Proton Pass",
        }
    }
}

choice!(
    /// Authentication method for a `VaultAccount` (master passwords, tokens & API keys stay in Windows Credential Manager).
    VaultAuthKind { BitwardenPassword, BitwardenApiKey, ProtonPassCli, ProtonEncryptedImport }
);

/// One connected Password Manager account inside `cfg.vault.accounts` (multi-account across Bitwarden & Proton Pass).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultAccount {
    pub id: String,
    pub provider: VaultProvider,
    pub label: String,
    pub email: String,
    pub server_url: String,
    pub auth: VaultAuthKind,
    pub enabled: bool,
}

impl Default for VaultAccount {
    fn default() -> Self {
        Self {
            id: String::new(),
            provider: VaultProvider::Bitwarden,
            label: String::new(),
            email: String::new(),
            server_url: "https://vault.bitwarden.com".into(),
            auth: VaultAuthKind::BitwardenPassword,
            enabled: true,
        }
    }
}

/// Multi-account Password Vault configuration (`[vault]` section in `config.toml`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VaultConfig {
    pub accounts: Vec<VaultAccount>,
    /// Auto-lock decrypted in-memory vaults after this many idle minutes (`1..=120`, default `5`).
    pub lock_minutes: u16,
    /// Automatically wipe copied vault passwords from clipboard after this many seconds (`5..=120`, default `20`).
    pub clear_clipboard_secs: u16,
}

impl Default for VaultConfig {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            lock_minutes: 5,
            clear_clipboard_secs: 20,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ai {
    /// Show the dedicated animated AI Island on the bar when any AI account or local agent is active.
    #[serde(default = "yes")]
    pub show_island: bool,
    /// Multi-account AI connections across Antigravity, Claude, Codex, Copilot, Gemini, Cursor, T3 Code, and Custom.
    #[serde(default)]
    pub connections: Vec<AiAccount>,
    /// Read Antigravity local status and usage limits (legacy toggle kept for seamless config migration).
    #[serde(default = "yes")]
    pub antigravity: bool,
    /// Read what T3 Code knows (legacy toggle kept for seamless config migration).
    pub t3: bool,
    /// Read what the Claude app and Claude Code tell (legacy toggle kept for seamless config migration).
    pub claude: bool,
    pub codex: bool,
    /// Files and https addresses with numbers of one's own (migrated into `connections` with `CustomUrl`).
    pub sources: Vec<String>,
    pub number: Number,
    pub count: Count,
    pub detail: Detail,
    pub warn: bool,
    /// Per-account bar/panel/hidden placement seat map (`account_id -> Seat`).
    #[serde(default)]
    pub accounts: BTreeMap<String, Seat>,
}

impl Default for General {
    fn default() -> Self {
        Self {
            language: crate::i18n::AUTO.into(),
            name: String::new(),
            size: Size::Normal,
            replace_taskbar: true,
            win_key: true,
            alt_tab: true,
            media_keys: true,
            clips_key: true,
            clock: Clock::Auto,
            week_starts_monday: true,
            welcomed: false,
            updates: true,
        }
    }
}
impl Default for Look {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            color_theme: ColorTheme::PureBlack,
            part_themes: BTreeMap::new(),
            glass: Glass::Solid,
            panel_look: PanelLook::Smooth,
            panel_styles: BTreeMap::new(),
            music_style: MusicStyle::Original,
            wallpaper: WallpaperCfg::default(),
            outline: false,
            animations: true,
            window_anim: true,
            tint: 0.62,
            accent: String::new(),
            font: String::new(),
            style: MotionStyle::Fluid,
            speed: MotionSpeed::Normal,
            marquee: true,
            album_colour: true,
        }
    }
}
impl Default for Bar {
    fn default() -> Self {
        use Island::*;
        Self {
            edge: Edge::Bottom,
            order: vec![Apps, Pill, Activity, Clock, Status],
            all_screens: true,
            apps_on: AppsOn::Everywhere,
            floating_panels: false,
            hide: Hide::Never,
            reserve_space: true,
            height: 44.0,
            gap: 8.0,
            icon_size: 26.0,
            start_icon: StartIcon::WindowsAccent,
            indicator: Indicator::Accent,
            show_search: true,
            show_switcher: true,
            show_clips: true,
            idle: PillIdle::Date,
            magnify: true,
            magnify_scale: 1.07,
            wave: true,
            venom: true,
            middle_click_closes: false,
            labels: true,
            disk: DiskShows::Free,
            pins: None,
            hidden_apps: vec![],
            icons: BTreeMap::new(),
            start_pins: None,
            start_groups: vec![],
            bar_groups: vec![],
            group_open: GroupOpen::Popup,
            island_edges: BTreeMap::new(),
            center_start: false,
            tray_pins: vec![],
            hidden_tray: vec![],
            live_pos: LiveFloatPos::default(),
        }
    }
}
impl Default for Home {
    fn default() -> Self {
        Self { media: true, timer: true, stash: true, todo: true, notifications: true, calendar: true, weather: true, focus_minutes: 25 }
    }
}
impl Default for WeatherCfg {
    fn default() -> Self {
        Self { town: None, units: Units::Celsius }
    }
}
impl Default for SearchCfg {
    fn default() -> Self {
        Self { engine: Engine::Google, files: true, recent: true, all_apps: true }
    }
}
impl Default for Alerts {
    fn default() -> Self {
        Self {
            do_not_disturb: false,
            in_pill: true,
            anchor: NotifyAnchor::BottomRight,
            keep_live_visible: false,
            live_calls: true,
            call_banners: true,
            pulse: true,
            codes: true,
            seconds: 6,
            agents: Agents::Off,
            shots: true,
            bt_battery_alerts: true,
            live_transfers: true,
            muted: vec![],
        }
    }
}
impl Default for Games {
    fn default() -> Self {
        Self { step_aside: true, exes: vec![] }
    }
}
impl Default for Feeds {
    fn default() -> Self {
        Self { github: String::new(), calendars: vec![], clipboard: true, mail: vec![] }
    }
}

impl Default for Ai {
    fn default() -> Self {
        Self {
            show_island: true,
            connections: Vec::new(),
            antigravity: true,
            t3: true,
            claude: true,
            codex: true,
            sources: vec![],
            number: Number::Fullest,
            count: Count::Left,
            detail: Detail::Rings,
            warn: true,
            accounts: BTreeMap::new(),
        }
    }
}
impl Ai {
    /// What to show for a limit of which this share, 0–1, is used.
    pub fn shown(&self, used: f32) -> f32 {
        match self.count {
            Count::Left => 1.0 - used,
            Count::Used => used,
        }
    }
    /// All enabled AI accounts, synthesizing default local auto-detected connections from legacy
    /// toggles (`antigravity`, `claude`, `codex`, `t3`, `sources`) whenever `connections` is empty
    /// or lacks an explicit entry for a legacy source.
    pub fn effective_connections(&self) -> Vec<AiAccount> {
        if !self.connections.is_empty() {
            return self.connections.clone();
        }
        let mut out = Vec::new();
        for (enabled, id, provider, label) in [
            (self.antigravity, "local:antigravity", AiProvider::Antigravity, "Antigravity"),
            (self.claude, "local:claude", AiProvider::Claude, "Claude"),
            (self.codex, "local:codex", AiProvider::Codex, "Codex"),
            (self.t3, "local:t3code", AiProvider::T3Code, "T3 Code"),
        ] {
            if enabled {
                out.push(AiAccount {
                    id: id.into(),
                    provider,
                    label: label.into(),
                    handle: "Local".into(),
                    auth: AiAuthKind::LocalAuto,
                    endpoint: String::new(),
                    enabled: true,
                });
            }
        }
        for (idx, src) in self.sources.iter().enumerate() {
            let trimmed = src.trim();
            if trimmed.is_empty() {
                continue;
            }
            out.push(AiAccount {
                id: format!("custom:{}", idx + 1),
                provider: AiProvider::Custom,
                label: format!("Custom {}", idx + 1),
                handle: String::new(),
                auth: AiAuthKind::CustomUrl,
                endpoint: trimmed.to_string(),
                enabled: true,
            });
        }
        out
    }
    /// Sync legacy boolean toggles when migrating an older config that had custom `sources`
    /// or explicit `connections`.
    pub fn migrate_legacy(&mut self) {
        if self.connections.is_empty() && !self.sources.is_empty() {
            self.connections = self.effective_connections();
        }
        for acct in &mut self.connections {
            if acct.id.trim().is_empty() {
                let p = format!("{:?}", acct.provider).to_ascii_lowercase();
                let h = acct.handle.trim().to_ascii_lowercase();
                acct.id = if h.is_empty() { format!("ai:{p}") } else { format!("ai:{p}:{h}") };
            }
            if acct.label.trim().is_empty() {
                acct.label = acct.provider.display_name().into();
            }
        }
    }
}
impl Config {
    /// One bad value must not throw away the whole file, so each section is read on its own.
    pub fn parse(text: &str) -> Config {
        let Ok(t) = text.parse::<toml::Table>() else { return Config::default() };
        fn section<T: for<'a> Deserialize<'a> + Default + Serialize>(t: &toml::Table, k: &str) -> T {
            let Some(v) = t.get(k) else { return T::default() };
            if let Ok(x) = v.clone().try_into() {
                return x;
            }
            // Drop the keys that do not parse, keep the rest.
            let mut good = toml::Table::new();
            for (key, val) in v.as_table().into_iter().flatten() {
                let mut one = toml::Table::new();
                one.insert(key.clone(), val.clone());
                if toml::Value::Table(one).try_into::<T>().is_ok() {
                    good.insert(key.clone(), val.clone());
                }
            }
            toml::Value::Table(good).try_into().unwrap_or_default()
        }
        let mut c = Config {
            general: section(&t, "general"),
            look: section(&t, "look"),
            bar: section(&t, "bar"),
            home: section(&t, "home"),
            weather: section(&t, "weather"),
            search: section(&t, "search"),
            alerts: section(&t, "alerts"),
            games: section(&t, "games"),
            feeds: section(&t, "feeds"),
            ai: section(&t, "ai"),
            vault: section(&t, "vault"),
            mail: section(&t, "mail"),
            spaces: section(&t, "spaces"),
            voice: section(&t, "voice"),
            keys: section(&t, "keys"),
            cursors: section(&t, "cursors"),
            drop: section(&t, "drop"),
            capture: section(&t, "capture"),
        };
        c.repair();
        c
    }
    /// Does anything need the notifications of other programs? If not, nobody reads them.
    pub fn reads_notifications(&self) -> bool {
        self.home.notifications || self.alerts.in_pill || self.alerts.codes
    }
    pub fn repair(&mut self) {
        // A language this version does not have, from a newer one or a typo, follows the system.
        if crate::i18n::find(&self.general.language).is_none() {
            self.general.language = crate::i18n::AUTO.into();
        }
        let mut seen = std::collections::HashSet::new();
        // Keep every valid island (including Activity so dragging Live Activity persists its slot).
        self.bar.order.retain(|i| seen.insert(*i));
        // Users can toggle off any island (including Pill, Clock, Apps, Status); enforce only
        // that at least one non-transient island remains so right-clicking always opens Settings.
        if !self.bar.order.iter().any(|i| *i != Island::Activity) {
            self.bar.order.push(Island::Pill);
        }
        self.look.tint = if self.look.tint.is_finite() { self.look.tint.clamp(0.3, 0.95) } else { 0.62 };
        self.bar.height = if self.bar.height.is_finite() { self.bar.height.clamp(Bar::HEIGHT_MIN, Bar::HEIGHT_MAX).round() } else { 44.0 };
        self.bar.gap = if self.bar.gap.is_finite() { self.bar.gap.clamp(Bar::GAP_MIN, Bar::GAP_MAX).round() } else { 8.0 };
        self.bar.icon_size = if self.bar.icon_size.is_finite() { self.bar.icon_size.clamp(Bar::ICON_SIZE_MIN, Bar::ICON_SIZE_MAX).round() } else { 26.0 };
        self.bar.magnify_scale = if self.bar.magnify_scale.is_finite() { self.bar.magnify_scale.clamp(Bar::MAGNIFY_MIN, Bar::MAGNIFY_MAX) } else { 1.07 };
        self.bar.live_pos.slot = self.bar.live_pos.slot.clamp(LiveFloatPos::SLOT_MIN, LiveFloatPos::SLOT_MAX);
        // Sanitize taskbar app groups (ensure non-empty id/name and deduplicated non-empty app IDs).
        for (idx, g) in self.bar.bar_groups.iter_mut().enumerate() {
            g.name = g.name.trim().to_string();
            if g.name.is_empty() {
                g.name = format!("Group {}", idx + 1);
            }
            if g.id.trim().is_empty() {
                g.id = format!("group-{}", idx + 1);
            } else {
                g.id = g.id.trim().to_string();
            }
            let mut seen_apps = std::collections::HashSet::new();
            g.apps.retain_mut(|a| {
                *a = a.trim().to_string();
                !a.is_empty() && seen_apps.insert(a.to_ascii_lowercase())
            });
        }
        // Sanitize hidden background tray app keys (trim, drop empty, case-insensitive dedup).
        let mut seen_hidden = std::collections::HashSet::new();
        self.bar.hidden_tray.retain_mut(|k| {
            *k = k.trim().to_string();
            !k.is_empty() && seen_hidden.insert(k.to_ascii_lowercase())
        });
        self.voice.repair();
        self.keys.commands.repair();
        self.drop.repair();
        if !matches!(self.look.accent.as_str(), "" | "windows" | "wallpaper") && Color::parse(&self.look.accent).is_none() {
            self.look.accent.clear();
        }
        if self.look.wallpaper.color.as_deref().is_some_and(|s| !s.is_empty() && Color::parse(s).is_none()) {
            self.look.wallpaper.color = None;
        }
        self.look.wallpaper.live_speed = if self.look.wallpaper.live_speed.is_finite() {
            self.look.wallpaper.live_speed.clamp(WallpaperCfg::LIVE_SPEED_MIN, WallpaperCfg::LIVE_SPEED_MAX)
        } else {
            1.0
        };
        self.alerts.seconds = self.alerts.seconds.clamp(2, 60);
        self.home.focus_minutes = self.home.focus_minutes.clamp(1, 240);
        self.vault.lock_minutes = self.vault.lock_minutes.clamp(1, 120);
        self.vault.clear_clipboard_secs = self.vault.clear_clipboard_secs.clamp(5, 120);
        for v in &mut self.vault.accounts {
            if v.id.trim().is_empty() {
                let p = format!("{:?}", v.provider).to_ascii_lowercase();
                let e = v.email.trim().to_ascii_lowercase();
                v.id = if e.is_empty() { format!("vault:{p}") } else { format!("vault:{p}:{e}") };
            }
            if v.label.trim().is_empty() {
                v.label = if !v.email.trim().is_empty() {
                    v.email.trim().to_string()
                } else {
                    v.provider.display_name().into()
                };
            }
            if v.provider == VaultProvider::Bitwarden && v.server_url.trim().is_empty() {
                v.server_url = "https://vault.bitwarden.com".into();
            }
        }
        self.ai.migrate_legacy();
        // Seamlessly migrate legacy single `[mail]` or `[feeds].mail` entries into `cfg.mail.accounts`
        // while keeping `cfg.feeds.mail` mirrored so existing shell call sites stay 100% compatible.
        if !self.mail.email.trim().is_empty() {
            let legacy = MailAccountCfg {
                email: std::mem::take(&mut self.mail.email),
                host: std::mem::take(&mut self.mail.host),
                port: std::mem::take(&mut self.mail.port),
                provider: std::mem::take(&mut self.mail.provider),
            };
            if !self.mail.accounts.iter().any(|a| a.email.eq_ignore_ascii_case(&legacy.email)) {
                self.mail.accounts.push(MailAccount::from_legacy(&legacy));
            }
        }
        for legacy in &self.feeds.mail {
            if !legacy.email.trim().is_empty() && !self.mail.accounts.iter().any(|a| a.email.eq_ignore_ascii_case(&legacy.email)) {
                self.mail.accounts.push(MailAccount::from_legacy(legacy));
            }
        }
        for m in &mut self.mail.accounts {
            if m.id.trim().is_empty() && !m.email.trim().is_empty() {
                m.id = format!("mail:{}", m.email.trim().to_ascii_lowercase());
            }
            if m.label.trim().is_empty() {
                m.label = m.email.split('@').next().unwrap_or(&m.email).to_string();
            }
            if m.imap_port == 0 {
                m.imap_port = 993;
            }
            if m.smtp_port == 0 {
                m.smtp_port = 587;
            }
        }
        // Mirror enabled `cfg.mail.accounts` back into `cfg.feeds.mail` when `feeds.mail` is empty
        // so callers reading either field always see every connected Mail account.
        if self.feeds.mail.is_empty() && !self.mail.accounts.is_empty() {
            self.feeds.mail = self.mail.accounts.iter().filter(|a| a.enabled).map(MailAccount::to_legacy).collect();
        }
    }
    pub fn load(path: &Path) -> Config {
        let Some(t) = crate::store::read(path) else { return Config::default() };
        if t.parse::<toml::Table>().is_err() {
            // A slip made by hand would otherwise be lost for good with the next change.
            let _ = std::fs::copy(path, path.with_extension("broken.toml"));
        }
        Config::parse(&t)
    }
    pub fn to_toml_bytes(&self) -> std::io::Result<Vec<u8>> {
        toml::to_string_pretty(self).map(|s| s.into_bytes()).map_err(std::io::Error::other)
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let bytes = self.to_toml_bytes()?;
        crate::store::write_atomic(path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn middle_click_keeps_the_old_default_and_remembers_the_choice() {
        let mut c = Config::parse("[bar]\nmagnify = false");
        assert!(!c.bar.middle_click_closes);
        c.bar.middle_click_closes = true;
        let saved = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert!(saved.bar.middle_click_closes);
        assert!(!saved.bar.magnify);
    }

    #[test]
    fn round_trip() {
        let mut c = Config::default();
        c.bar.icons.insert("app".into(), "C:\\x.png".into());
        c.weather.town = Some(Town { name: "Łódź".into(), region: "PL".into(), lat: 51.7, lon: 19.4 });
        c.bar.pins = Some(vec!["a".into()]);
        assert!(!Config::parse("[bar]\nall_screens = false").bar.floating_panels);
        c.bar.floating_panels = true;
        assert!(!c.bar.order.contains(&Island::ShowDesktop));
        c.bar.order.push(Island::ShowDesktop);
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
    }

    #[test]
    fn tray_pins_keep_their_order_and_their_place_on_the_bar() {
        let mut c = Config::parse("[bar]\norder = [\"status\", \"pill\", \"apps\"]");
        assert!(c.bar.tray_pins.is_empty() && !c.bar.order.contains(&Island::Tray));
        c.bar.toggle_tray_pin("app:chat:1");
        c.bar.toggle_tray_pin("guid:2222");
        assert_eq!(c.bar.tray_pins, ["app:chat:1", "guid:2222"]);
        assert!(c.bar.order.windows(2).any(|pair| pair == [Island::Tray, Island::Status]));
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
        c.bar.toggle_tray_pin("app:chat:1");
        assert_eq!(c.bar.tray_pins, ["guid:2222"]);
        c.bar.order.rotate_left(1);
        c.bar.toggle_tray_pin("guid:2222");
        c.bar.toggle_tray_pin("app:chat:1");
        assert_eq!(c.bar.order.last(), Some(&Island::Tray));
        assert_eq!(c.bar.order.iter().filter(|i| **i == Island::Tray).count(), 1);
    }
    #[test]
    fn languages_round_trip() {
        for lang in ["auto", "en", "pl", "ru"] {
            let c = Config::parse(&format!("[general]\nlanguage = \"{lang}\"\n"));
            assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
            assert_eq!(c.general.language, lang);
        }
        assert_eq!(Config::parse("[general]\nlanguage = \"unknown\"\n").general.language, "auto");
    }
    #[test]
    fn one_bad_value_costs_one_value() {
        let c = Config::parse("[look]\ntint = \"lots\"\nglass = \"solid\"\n[general]\nname = \"Ola\"\nsize = \"gigantic\"\n[bar]\norder = [\"cpu\", \"cpu\"]\n");
        assert_eq!((c.look.glass, c.look.tint, c.general.name.as_str(), c.general.size), (Glass::Solid, 0.62, "Ola", Size::Normal));
        assert_eq!(c.bar.order, vec![Island::Cpu]);
        // An empty bar repairs to at least one island so the user can always reach Settings.
        let empty = Config::parse("[bar]\norder = []\n");
        assert_eq!(empty.bar.order, vec![Island::Pill]);
        assert_eq!(Config::parse("not toml ["), Config::default());
    }
    #[test]
    fn limits_count_down_unless_told_otherwise() {
        let ai = |s: &str| Config::parse(s).ai;
        assert_eq!((ai("").shown(0.25), ai("[ai]\ncount = \"used\"\n").shown(0.25)), (0.75, 0.25));
    }
    #[test]
    fn a_broken_file_is_kept() {
        let p = std::env::temp_dir().join(format!("smooth-{}.toml", std::process::id()));
        std::fs::write(&p, "[look\ntint = 0.5").unwrap();
        assert_eq!(Config::load(&p), Config::default());
        let copy = p.with_extension("broken.toml");
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "[look\ntint = 0.5");
        let _ = (std::fs::remove_file(p), std::fs::remove_file(copy));
    }
    #[test]
    fn values_are_clamped() {
        let c = Config::parse("[look]\ntint = 9.0\naccent = \"red\"\n[alerts]\nseconds = 0\n[bar]\nmagnify_scale = 9.0\n");
        assert_eq!((c.look.tint, c.look.accent.as_str(), c.alerts.seconds, c.bar.magnify_scale), (0.95, "", 2, Bar::MAGNIFY_MAX));
        assert_eq!(Config::parse("[look]\naccent = \"windows\"\n").look.accent, "windows");
        assert_eq!(Config::parse("[bar]\nmagnify_scale = 0.2\n").bar.magnify_scale, Bar::MAGNIFY_MIN);
        assert_eq!(Config::parse("").look.style, MotionStyle::Fluid);
        assert!(Config::parse("").general.updates);
        assert!(!Config::parse("[general]\nupdates = false\n").general.updates);
    }

    #[test]
    fn fluid_bar_settings_round_trip() {
        let mut c = Config::default();
        c.look.style = MotionStyle::Fluid;
        c.look.panel_look = PanelLook::Glow;
        c.bar.wave = false;
        c.bar.venom = false;
        c.bar.magnify_scale = 1.24;
        let saved = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(saved.look.style, MotionStyle::Fluid);
        assert_eq!(saved.look.panel_look, PanelLook::Glow);
        assert_eq!(Config::default().look.glass, Glass::Solid);
        assert!(!saved.bar.wave);
        assert!(!saved.bar.venom);
        assert!((saved.bar.magnify_scale - 1.24).abs() < 1e-4);

        // Smooth defaults + legacy alias + clamping + notification placement & mail round-trip.
        let def = Config::default();
        assert_eq!(def.look.panel_look, PanelLook::Smooth);
        assert_eq!(Config::parse("[look]\npanel_look = \"refract\"\n").look.panel_look, PanelLook::Smooth);
        assert_eq!(Config::parse("[look]\npanel_look = \"lumo\"\n").look.panel_look, PanelLook::Smooth);
        assert_eq!(def.bar.height, 44.0);
        assert_eq!(def.bar.gap, 8.0);
        assert_eq!(def.bar.icon_size, 26.0);
        assert_eq!(def.bar.order, vec![Island::Apps, Island::Pill, Island::Activity, Island::Clock, Island::Status]);
        assert!(def.bar.show_clips);
        assert!(def.ai.antigravity);
        assert!(Config::parse("[ai]\nclaude = true\n").ai.antigravity);
        assert!(!Config::parse("[ai]\nantigravity = false\n").ai.antigravity);
        assert_eq!(def.bar.start_icon, StartIcon::WindowsAccent);
        assert_eq!(def.bar.indicator, Indicator::Accent);
        assert_eq!(def.look.color_theme, ColorTheme::PureBlack);
        assert!(def.look.part_themes.is_empty());
        assert_eq!(def.bar.idle, PillIdle::Date);
        assert_eq!(def.alerts.anchor, NotifyAnchor::BottomRight);
        assert!(!def.alerts.keep_live_visible);
        assert!(def.look.animations);
        assert!(!def.look.outline);
        assert!(def.alerts.live_calls);
        assert!(def.alerts.call_banners);
        assert_eq!(Config::parse("[look]\naccent = \"wallpaper\"\n").look.accent, "wallpaper");
        assert_eq!(Config::parse("[alerts]\nanchor = \"top-right\"\nkeep_live_visible = true\n").alerts.anchor, NotifyAnchor::TopRight);
        assert!(Config::parse("[alerts]\nkeep_live_visible = true\n").alerts.keep_live_visible);
        let clamped = Config::parse("[bar]\nheight = 10.0\ngap = 99.0\nstart_icon = \"smooth\"\n");
        assert_eq!(clamped.bar.height, Bar::HEIGHT_MIN);
        assert_eq!(clamped.bar.gap, Bar::GAP_MAX);
        assert_eq!(clamped.bar.start_icon, StartIcon::Smooth);
        assert_eq!(Config::parse("[bar]\nstart_icon = \"lumo\"\n").bar.start_icon, StartIcon::Smooth);
    }

    #[test]
    fn color_theme_monochrome_and_per_part_scoping_round_trip() {
        let mut c = Config::default();
        assert_eq!(c.look.theme_for(ThemePart::Bar), ColorTheme::PureBlack);
        assert_eq!(c.look.theme_for(ThemePart::Start), ColorTheme::PureBlack);
        // Existing `color_theme = "monochrome"` deserializes to true first-class ColorTheme::Monochrome.
        let mono = Config::parse("[look]\ncolor_theme = \"monochrome\"\n");
        assert_eq!(mono.look.color_theme, ColorTheme::Monochrome);
        assert_ne!(ColorTheme::Monochrome, ColorTheme::PureBlack);
        assert_eq!(ColorTheme::ALL.len(), 9);
        for &t in ColorTheme::ALL {
            let mut tmp = Config::default();
            tmp.look.color_theme = t;
            let rt = Config::parse(&toml::to_string_pretty(&tmp).unwrap());
            assert_eq!(rt.look.color_theme, t);
            assert!(!t.subtitle().is_empty());
        }
        // Apply Aurora only to Start, Ocean only to Notifications.
        c.look.set_theme(ThemePart::Start, ColorTheme::Aurora);
        c.look.set_theme(ThemePart::Notifications, ColorTheme::Ocean);
        assert_eq!(c.look.theme_for(ThemePart::Start), ColorTheme::Aurora);
        assert_eq!(c.look.theme_for(ThemePart::Notifications), ColorTheme::Ocean);
        assert_eq!(c.look.theme_for(ThemePart::Bar), ColorTheme::PureBlack);
        // TOML round-trip preserves scoped themes.
        let saved = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(saved.look.color_theme, ColorTheme::PureBlack);
        assert_eq!(saved.look.theme_for(ThemePart::Start), ColorTheme::Aurora);
        assert_eq!(saved.look.theme_for(ThemePart::Notifications), ColorTheme::Ocean);
        assert_eq!(saved.look.theme_for(ThemePart::Quick), ColorTheme::PureBlack);
        // Applying Monochrome Everywhere updates the global default and clears per-part overrides.
        c.look.set_theme(ThemePart::Everywhere, ColorTheme::Monochrome);
        assert_eq!(c.look.color_theme, ColorTheme::Monochrome);
        assert!(c.look.part_themes.is_empty());
        assert_eq!(c.look.theme_for(ThemePart::Start), ColorTheme::Monochrome);
    }

    #[test]
    fn size_presets_legacy_aliases_and_window_anim_round_trip() {
        for (raw, expected) in [
            ("auto", Size::Auto),
            ("small", Size::Small),
            ("compact", Size::Small),
            ("normal", Size::Normal),
            ("big", Size::Big),
            ("large", Size::Big),
            ("huge", Size::Huge),
            ("larger", Size::Huge),
        ] {
            let c = Config::parse(&format!("[general]\nsize = \"{raw}\"\n"));
            assert_eq!(c.general.size, expected, "size {raw}");
        }
        assert!(Size::Auto.factor_for(720.0) < Size::Auto.factor_for(1080.0));
        assert!(Size::Auto.factor_for(1440.0) > Size::Auto.factor_for(1080.0));
        assert!(Size::Small.factor() < Size::Normal.factor());
        assert!(Size::Normal.factor() < Size::Big.factor());
        assert!(Size::Big.factor() < Size::Huge.factor());
        assert!(Config::default().look.window_anim);
        assert!(!Config::parse("[look]\nwindow_anim = false\n").look.window_anim);
    }

    #[test]
    fn spaces_groups_and_removable_islands_round_trip() {
        let mut c = Config::default();
        assert!(!Island::Pill.fixed() && !Island::Apps.fixed() && !Island::Status.fixed() && !Island::Clock.fixed() && !Island::Activity.fixed());
        // Removing Pill & Status while moving Activity persists cleanly.
        c.bar.order = vec![Island::Activity, Island::Apps, Island::Clock];
        c.bar.idle = PillIdle::DateWeather;
        c.bar.start_groups.push(AppGroup {
            id: "dev".into(),
            name: "Dev".into(),
            apps: vec!["Terminal".into(), "Code".into()],
        });
        c.spaces.items.push(Space {
            id: "focus-1".into(),
            name: "Deep Work".into(),
            icon: SpaceIcon::Code,
            apps: vec![SpaceApp { target: "https://docs.rs".into(), name: "Docs".into(), bounds: Some([0.0, 0.0, 960.0, 1040.0]) }],
            layout: SpaceLayout::Focus,
            dnd: true,
            all_at_once: true,
            keep_open: false,
        });
        let saved = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(saved.bar.order, vec![Island::Activity, Island::Apps, Island::Clock]);
        assert_eq!(saved.bar.idle, PillIdle::DateWeather);
        assert_eq!(saved.bar.start_groups, c.bar.start_groups);
        assert_eq!(saved.spaces, c.spaces);
        assert!(!saved.spaces.items.last().unwrap().keep_open);
        // Backwards compatibility: old configs omitting `keep_open` default to `true`.
        let legacy = Config::parse("[[spaces.items]]\nid = \"old\"\nname = \"Old\"\n");
        assert!(legacy.spaces.items[0].keep_open);
    }

    #[test]
    fn v4_music_panel_styles_and_wallpaper_cfg_round_trip() {
        let mut c = Config::default();
        assert_eq!(c.look.color_theme, ColorTheme::PureBlack);
        assert_eq!(c.look.music_style, MusicStyle::Original);
        assert_eq!(c.look.panel_style_for("day"), PanelStyle::Original);
        c.look.music_style = MusicStyle::Vinyl;
        c.look.set_panel_style("day", PanelStyle::Pebbles);
        c.look.set_panel_style("music", PanelStyle::Ink);
        c.look.wallpaper = WallpaperCfg {
            preset: WallpaperPreset::NorthernAurora,
            color: Some("#34d399".into()),
            live: true,
            live_speed: 1.35,
            pause_when_covered: false,
        };
        c.look.set_theme(ThemePart::Everywhere, ColorTheme::Ocean);
        assert_eq!(c.look.color_theme, ColorTheme::Ocean);
        assert!(c.look.accent.is_empty());

        let saved = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(saved.look.music_style, MusicStyle::Vinyl);
        assert_eq!(saved.look.panel_style_for("day"), PanelStyle::Pebbles);
        assert_eq!(saved.look.panel_style_for("music"), PanelStyle::Ink);
        assert_eq!(saved.look.panel_style_for("wifi"), PanelStyle::Original);
        assert_eq!(saved.look.wallpaper.preset, WallpaperPreset::NorthernAurora);
        assert_eq!(saved.look.wallpaper.color.as_deref(), Some("#34d399"));
        assert!(saved.look.wallpaper.live);
        assert!((saved.look.wallpaper.live_speed - 1.35).abs() < 1e-4);
        assert!(!saved.look.wallpaper.pause_when_covered);

        // Defaults: static System wallpaper, 1.0x speed, pause_when_covered on, bt_battery_alerts & live_transfers on.
        let def = Config::default();
        assert_eq!(def.look.wallpaper.preset, WallpaperPreset::System);
        assert!(!def.look.wallpaper.live);
        assert_eq!(def.look.wallpaper.live_speed, 1.0);
        assert!(def.look.wallpaper.pause_when_covered);
        assert!(def.alerts.bt_battery_alerts);
        assert!(def.alerts.live_transfers);
        assert_eq!(WallpaperPreset::ALL.len(), 7);
        assert_eq!(WallpaperPreset::SCENES.len(), 6);

        // Backwards-compatible deserialization of legacy preset names + clamping live_speed + invalid color repair.
        let bad = Config::parse("[look.wallpaper]\npreset = \"dunes\"\ncolor = \"not-a-hex\"\nlive_speed = 9.0\n");
        assert_eq!(bad.look.wallpaper.preset, WallpaperPreset::AmberHorizon);
        assert_eq!(bad.look.wallpaper.color, None);
        assert_eq!(bad.look.wallpaper.live_speed, WallpaperCfg::LIVE_SPEED_MAX);
        for (legacy, expected) in [
            ("silk", WallpaperPreset::ObsidianSilk),
            ("aurora", WallpaperPreset::NorthernAurora),
            ("contours", WallpaperPreset::AlpineTwilight),
            ("horizon", WallpaperPreset::AmberHorizon),
            ("dunes", WallpaperPreset::AmberHorizon),
            ("pebbles", WallpaperPreset::DeepCaustics),
            ("celestial-mesh", WallpaperPreset::CelestialMesh),
            ("system", WallpaperPreset::System),
            ("unknown-old-name", WallpaperPreset::System),
        ] {
            let parsed = Config::parse(&format!("[look.wallpaper]\npreset = \"{legacy}\"\nlive_speed = 0.1\n"));
            assert_eq!(parsed.look.wallpaper.preset, expected, "legacy preset {legacy}");
            assert_eq!(parsed.look.wallpaper.live_speed, WallpaperCfg::LIVE_SPEED_MIN);
        }
    }

    #[test]
    fn unified_multi_account_ai_vault_and_mail_config_round_trip_and_migration() {
        // 1. Legacy config with old `[feeds].mail` and `[ai]` toggles migrates seamlessly.
        let legacy = Config::parse(
            r#"
[feeds]
[[feeds.mail]]
email = "ada@gmail.com"
host = "imap.gmail.com"
port = 993
provider = "gmail"

[ai]
claude = true
codex = false
sources = ["https://example.com/quota.json"]
"#,
        );
        assert_eq!(legacy.mail.accounts.len(), 1);
        assert_eq!(legacy.mail.accounts[0].email, "ada@gmail.com");
        assert_eq!(legacy.mail.accounts[0].imap_port, 993);
        assert!(legacy.ai.show_island);
        assert!(legacy.ai.connections.iter().any(|a| a.provider == AiProvider::Claude));
        assert!(!legacy.ai.connections.iter().any(|a| a.provider == AiProvider::Codex));
        assert!(legacy.ai.connections.iter().any(|a| a.provider == AiProvider::Custom && a.endpoint == "https://example.com/quota.json"));

        // 2. Multi-account AI, Vault (Bitwarden + Proton Pass), and Mail round-trip cleanly.
        let mut c = Config::default();
        c.ai.show_island = true;
        c.ai.connections = vec![
            AiAccount {
                id: "ai:claude:work".into(),
                provider: AiProvider::Claude,
                label: "Work Claude".into(),
                handle: "ada@work.io".into(),
                auth: AiAuthKind::ApiKey,
                endpoint: String::new(),
                enabled: true,
            },
            AiAccount {
                id: "ai:copilot:personal".into(),
                provider: AiProvider::Copilot,
                label: "Personal Copilot".into(),
                handle: "@ada".into(),
                auth: AiAuthKind::GitHubDevice,
                endpoint: String::new(),
                enabled: true,
            },
        ];
        c.vault.lock_minutes = 10;
        c.vault.clear_clipboard_secs = 25;
        c.vault.accounts = vec![
            VaultAccount {
                id: "vault:bw:work".into(),
                provider: VaultProvider::Bitwarden,
                label: "Work Vaultwarden".into(),
                email: "ada@work.io".into(),
                server_url: "https://vw.work.io".into(),
                auth: VaultAuthKind::BitwardenPassword,
                enabled: true,
            },
            VaultAccount {
                id: "vault:pp:personal".into(),
                provider: VaultProvider::ProtonPass,
                label: "Personal Proton".into(),
                email: "ada@proton.me".into(),
                server_url: String::new(),
                auth: VaultAuthKind::ProtonPassCli,
                enabled: true,
            },
        ];
        c.mail.accounts = vec![
            MailAccount {
                id: "mail:work".into(),
                provider: "gmail".into(),
                label: "Work".into(),
                email: "ada@work.io".into(),
                imap_host: "imap.gmail.com".into(),
                imap_port: 993,
                smtp_host: "smtp.gmail.com".into(),
                smtp_port: 465,
                enabled: true,
            },
            MailAccount {
                id: "mail:personal".into(),
                provider: "icloud".into(),
                label: "Personal".into(),
                email: "ada@icloud.com".into(),
                imap_host: "imap.mail.me.com".into(),
                imap_port: 993,
                smtp_host: "smtp.mail.me.com".into(),
                smtp_port: 587,
                enabled: true,
            },
        ];
        let rt = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(rt.ai.connections, c.ai.connections);
        assert_eq!(rt.vault, c.vault);
        assert_eq!(rt.mail.accounts, c.mail.accounts);
        assert_eq!(rt.feeds.mail.len(), 2);

        // 3. Vault clamping guards out-of-range lock / clipboard durations.
        let clamped = Config::parse("[vault]\nlock_minutes = 0\nclear_clipboard_secs = 999\n");
        assert_eq!(clamped.vault.lock_minutes, 1);
        assert_eq!(clamped.vault.clear_clipboard_secs, 120);
    }

    #[test]
    fn live_float_pos_and_voice_mixer_config_round_trip_and_repair() {
        // 1. Defaults: floating live pill centered at Bottom (slot 0); Voice Mixer OFF with 4 curated presets.
        let mut c = Config::default();
        assert_eq!(c.bar.live_pos, LiveFloatPos { edge: FloatEdge::Bottom, slot: 0 });
        assert!(!c.voice.enabled);
        assert_eq!(c.voice.active_preset, "clean-studio");
        assert_eq!(c.voice.presets.len(), 4);
        assert_eq!(c.voice.routed_app, None);

        // 2. Customize floating live pill + Voice Mixer A1/A2/B1/B2 buses, Coda effects, routed app, and presets.
        c.bar.live_pos = LiveFloatPos { edge: FloatEdge::Top, slot: -3 };
        c.voice.enabled = true;
        c.voice.input_device = "mic-usb-01".into();
        c.voice.out_a1_device = "headphones-01".into();
        c.voice.out_a2_device = "speakers-02".into();
        c.voice.out_b1_device = "coda-virtual-mic".into();
        c.voice.out_b2_device = "vb-cable-b".into();
        c.voice.send_a1 = true;
        c.voice.send_a2 = false;
        c.voice.send_b1 = true;
        c.voice.send_b2 = true;
        c.voice.mic_mute = false;
        c.voice.mic_mono = false;
        c.voice.mic_pan = -0.25;
        c.voice.input_gain_db = 4.5;
        c.voice.monitor_gain = 0.85;
        c.voice.routed_app = Some("spotify.exe".into());
        c.voice.routed_app_gain = 0.65;
        c.voice.app_send_a1 = true;
        c.voice.app_send_b1 = true;
        assert!(c.voice.select_preset("broadcast-warm"));
        assert_eq!(c.voice.dsp.eq_low_db, 4.0);
        assert!(c.voice.dsp.voice_tone_on);
        assert!(c.voice.dsp.air_exciter_on);
        c.voice.dsp.fun_fx.pitch_shift = true;
        c.voice.dsp.fun_fx.pitch_semitones = -3.5;
        c.voice.dsp.sub_bass_on = true;
        c.voice.dsp.sub_bass_depth = 0.62;
        c.voice.dsp.ping_pong_on = true;
        c.voice.dsp.ping_pong_time_ms = 340.0;
        c.voice.custom_overrides = true;
        let custom_id = c.voice.save_custom_preset("Late Night Pod");
        assert!(!c.voice.custom_overrides);
        assert_eq!(c.voice.active_preset, custom_id);
        assert_eq!(c.voice.presets.len(), 5);
        // Live edit after saving persists `custom_overrides` & exact DSP values across TOML round-trip.
        c.voice.dsp.eq_high_db = 5.5;
        c.voice.custom_overrides = true;

        let rt = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(rt.bar.live_pos, LiveFloatPos { edge: FloatEdge::Top, slot: -3 });
        assert_eq!(rt.voice, c.voice);

        // ANY preset (including ALL starter presets!) can be deleted cleanly, and empty stays empty across restarts!
        let mut d = rt.clone();
        assert!(d.voice.delete_preset("clean-studio").is_some());
        assert_eq!(d.voice.presets.len(), 4);
        assert!(d.voice.delete_preset(&custom_id).is_some());
        assert_eq!(d.voice.presets.len(), 3);
        assert_eq!(d.voice.active_preset, "broadcast-warm");
        // Deleting every remaining preset leaves `presets` empty and `presets_initialized == true`.
        let ids: Vec<String> = d.voice.presets.iter().map(|p| p.id.clone()).collect();
        for id in ids {
            assert!(d.voice.delete_preset(&id).is_some());
        }
        assert!(d.voice.presets.is_empty());
        assert!(d.voice.presets_initialized);
        assert!(d.voice.active_preset.is_empty());
        let rt_empty = Config::parse(&toml::to_string_pretty(&d).unwrap());
        assert!(rt_empty.voice.presets.is_empty(), "deleted presets must never resurrect after restart");
        assert!(rt_empty.voice.presets_initialized);
        d.voice.restore_default_presets();
        assert_eq!(d.voice.presets.len(), 4);

        // 3. Seamless v0.7.0 config migration (`virtual_output` -> `out_b1_device`, `monitor_device` -> `out_a1_device`,
        // `monitor_on` -> `send_a1`, linear `input_gain` -> `input_gain_db`).
        let migrated = Config::parse(
            "[voice]\nvirtual_output = \"vb-cable-in\"\nmonitor_device = \"sony-xm5\"\nmonitor_on = true\ninput_gain = 2.0\n",
        );
        assert_eq!(migrated.voice.out_b1_device, "vb-cable-in");
        assert_eq!(migrated.voice.out_a1_device, "sony-xm5");
        assert!(migrated.voice.send_a1);
        assert!(migrated.voice.send_b1);
        assert!((migrated.voice.input_gain_db - 6.02).abs() < 0.05);
        assert_eq!(migrated.voice.input_gain, None);

        // 4. Out-of-range values are clamped cleanly by `Config::repair()`.
        let repaired = Config::parse(
            "[bar.live_pos]\nedge = \"top\"\nslot = 42\n[voice]\nactive_preset = \"missing\"\npresets = []\nmonitor_gain = 99.0\ninput_gain_db = -99.0\nmic_pan = 9.0\nrouted_app = \"   \"\nrouted_app_gain = 9.0\n[voice.dsp]\nhigh_pass_hz = 999.0\ngate_threshold_db = -120.0\ndenoise_strength = 5.0\ncompressor_ratio = 50.0\npitch_semitones = -90.0\nlimiter_ceiling_db = 2.0\nvoice_tone_warmth = -9.0\nvoice_tone_presence = 4.0\nair_exciter_range_khz = 99.0\nsub_bass_freq_hz = 10.0\nping_pong_time_ms = 2000.0\nping_pong_feedback = 1.5\n[voice.dsp.fun_fx]\npitch_shift = true\npitch_semitones = -90.0\n",
        );
        assert_eq!(repaired.bar.live_pos, LiveFloatPos { edge: FloatEdge::Top, slot: 4 });
        assert_eq!(repaired.voice.presets.len(), 4);
        assert_eq!(repaired.voice.active_preset, "clean-studio");
        assert_eq!(repaired.voice.monitor_gain, 2.0);
        assert_eq!(repaired.voice.input_gain_db, -24.0);
        assert_eq!(repaired.voice.mic_pan, 1.0);
        assert_eq!(repaired.voice.routed_app, None);
        assert_eq!(repaired.voice.routed_app_gain, 1.5);
        assert_eq!(repaired.voice.dsp.high_pass_hz, 240.0);
        assert_eq!(repaired.voice.dsp.gate_threshold_db, -80.0);
        assert_eq!(repaired.voice.dsp.denoise_strength, 1.0);
        assert_eq!(repaired.voice.dsp.compressor_ratio, 12.0);
        assert_eq!(repaired.voice.dsp.pitch_semitones, -40.0);
        assert_eq!(repaired.voice.dsp.fun_fx.pitch_semitones, -40.0);
        assert_eq!(repaired.voice.dsp.limiter_ceiling_db, -0.1);
        assert_eq!(repaired.voice.dsp.voice_tone_warmth, -1.0);
        assert_eq!(repaired.voice.dsp.voice_tone_presence, 1.0);
        assert_eq!(repaired.voice.dsp.air_exciter_range_khz, 12.0);
        assert_eq!(repaired.voice.dsp.sub_bass_freq_hz, 40.0);
        assert_eq!(repaired.voice.dsp.ping_pong_time_ms, 800.0);
        assert_eq!(repaired.voice.dsp.ping_pong_feedback, 0.92);
    }

    #[test]
    fn custom_two_key_shortcuts_round_trip_and_repair() {
        let mut c = Config::default();
        assert_eq!(c.keys.commands.get(ShortcutCmd::MuteMic), KeyBinding::new(MOD_CTRL, 0x78));
        assert_eq!(c.keys.commands.get(ShortcutCmd::Deafen), KeyBinding::new(MOD_CTRL, 0x79));
        assert_eq!(c.keys.commands.to_platform_bindings().len(), ShortcutCmd::ALL.len());

        // Rebind MuteMic to Ctrl+M, clear OpenShelf, and round-trip via TOML.
        c.keys.commands.set(ShortcutCmd::MuteMic, KeyBinding::new(MOD_CTRL, b'M' as u16));
        c.keys.commands.set(ShortcutCmd::OpenShelf, KeyBinding::disabled());
        let rt = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(rt.keys.commands.get(ShortcutCmd::MuteMic), KeyBinding::new(MOD_CTRL, b'M' as u16));
        assert!(!rt.keys.commands.get(ShortcutCmd::OpenShelf).is_enabled());
        assert_eq!(rt.keys.commands.to_platform_bindings().len(), ShortcutCmd::ALL.len() - 1);

        // Out-of-range modifier bits and disabled bindings are sanitized cleanly.
        let repaired = Config::parse("[keys.commands]\nmute_mic = { mods = 255, vk = 77 }\ndeafen = { mods = 7, vk = 0 }\n");
        assert_eq!(repaired.keys.commands.get(ShortcutCmd::MuteMic), KeyBinding::new(0x0F, 77));
        assert_eq!(repaired.keys.commands.get(ShortcutCmd::Deafen), KeyBinding::disabled());
    }

    #[test]
    fn v080_groups_split_edges_pulse_hidden_tray_and_cursors_round_trip_and_repair() {
        // 1. Defaults match v0.8.0 spec.
        let mut c = Config::default();
        assert!(c.bar.bar_groups.is_empty());
        assert_eq!(c.bar.group_open, GroupOpen::Popup);
        assert!(c.bar.island_edges.is_empty());
        assert!(!c.bar.center_start);
        // Stale v0.8.0/v0.8.1 `center_start = true` resets cleanly to `false` so Start morphs from Island::Pill;
        // explicit opt-in uses `float_center_start = true`.
        assert!(!Config::parse("[bar]\ncenter_start = true\n").bar.center_start);
        assert!(Config::parse("[bar]\nfloat_center_start = true\n").bar.center_start);
        assert!(c.bar.hidden_tray.is_empty());
        assert!(c.alerts.pulse);
        assert_eq!(c.cursors, CursorConfig { style: CursorStyle::System, cursor_problem: false });
        assert_eq!(c.bar.edge_for(Island::Clock), Edge::Bottom);
        assert!(!c.bar.has_split_edges());

        // 2. Customize all v0.8.0 settings and verify TOML round-trip.
        c.bar.bar_groups.push(BarGroup {
            id: "dev-tools".into(),
            name: "Dev".into(),
            apps: vec!["code.exe".into(), "wt.exe".into()],
        });
        c.bar.group_open = GroupOpen::Inline;
        c.bar.set_island_edge(Island::Clock, FloatEdge::Top);
        c.bar.set_island_edge(Island::Status, FloatEdge::Top);
        c.bar.set_island_edge(Island::Apps, FloatEdge::Bottom); // matches default bar.edge -> not stored
        assert!(!c.bar.island_edges.contains_key(&Island::Apps));
        assert_eq!(c.bar.edge_for(Island::Clock), Edge::Top);
        assert_eq!(c.bar.edge_for(Island::Apps), Edge::Bottom);
        assert!(c.bar.has_split_edges());
        assert_eq!(c.bar.group_for_app("CODE.EXE").map(|g| g.id.as_str()), Some("dev-tools"));

        c.bar.center_start = true;
        assert!(c.bar.toggle_hidden_tray("app:steam:1"));
        assert!(c.bar.is_tray_hidden("APP:STEAM:1"));
        c.alerts.pulse = false;
        c.cursors = CursorConfig { style: CursorStyle::AccentGlow, cursor_problem: true };

        let rt = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(rt, c);
        assert_eq!(rt.bar.edge_for(Island::Clock), Edge::Top);
        assert_eq!(rt.cursors.style.display_name(), "Accent Glow");
        assert!(rt.cursors.cursor_problem);

        // 3. Unhiding / pinning tray app stays mutually exclusive; removing last app cleans group.
        let mut m = rt.clone();
        m.bar.toggle_tray_pin("app:steam:1");
        assert!(!m.bar.is_tray_hidden("app:steam:1"));
        assert!(m.bar.tray_pins.contains(&"app:steam:1".to_string()));
        m.bar.remove_app_from_groups("code.exe");
        assert_eq!(m.bar.bar_groups.len(), 1);
        m.bar.remove_app_from_groups("wt.exe");
        assert!(m.bar.bar_groups.is_empty());

        // 4. All CursorStyle variants round-trip cleanly.
        for &style in CursorStyle::ALL {
            let mut tmp = Config::default();
            tmp.cursors.style = style;
            let parsed = Config::parse(&toml::to_string_pretty(&tmp).unwrap());
            assert_eq!(parsed.cursors.style, style);
            assert!(!style.display_name().is_empty());
        }

        // 5. Repair sanitizes blank group IDs/names, duplicate apps, and duplicate hidden tray entries.
        let repaired = Config::parse(
            r#"
[bar]
hidden_tray = [" app:discord:1 ", "APP:DISCORD:1", "   ", "guid:99"]
[[bar.bar_groups]]
id = "  "
name = " "
apps = [" code.exe ", "CODE.EXE", "", "wt.exe"]
"#,
        );
        assert_eq!(repaired.bar.hidden_tray, vec!["app:discord:1", "guid:99"]);
        assert_eq!(repaired.bar.bar_groups.len(), 1);
        assert_eq!(repaired.bar.bar_groups[0].id, "group-1");
        assert_eq!(repaired.bar.bar_groups[0].name, "Group 1");
        assert_eq!(repaired.bar.bar_groups[0].apps, vec!["code.exe", "wt.exe"]);
    }

    #[test]
    fn drop_cfg_defaults_round_trips_and_repairs() {
        // Old configs without [drop] load cleanly.
        let old = Config::parse("[bar]\nheight = 40\n");
        assert!(old.drop.pc_id.is_empty());
        assert!(!old.drop.always_ready);
        assert!(old.drop.paired.is_empty());
        assert!(!old.drop.should_auto_start());

        let mut c = Config::default();
        let id1 = c.drop.ensure_pc_id().to_string();
        assert_eq!(id1.len(), 16);
        assert!(id1.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(c.drop.ensure_pc_id(), id1);

        c.drop.always_ready = true;
        c.drop.upsert_paired(PairedPhone {
            id: "0123456789abcdef".into(),
            name: "Pixel 9 Pro".into(),
            token: "0123456789abcdef0123456789abcdef".into(),
            added_at: 1_700_000_000,
        });
        assert!(c.drop.should_auto_start());
        let rt = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(rt.drop, c.drop);

        let repaired = Config::parse(
            r#"
[drop]
pc_id = "  AABBCCDDEEFF0011  "
always_ready = true
[[drop.paired]]
id = ""
name = " "
token = "  ABCDEF0123456789ABCDEF0123456789 "
added_at = 42
[[drop.paired]]
id = "dup"
name = "Duplicate"
token = "abcdef0123456789abcdef0123456789"
added_at = 43
[[drop.paired]]
id = "empty"
name = "NoToken"
token = "   "
added_at = 44
"#,
        );
        assert_eq!(repaired.drop.pc_id, "aabbccddeeff0011");
        assert_eq!(repaired.drop.paired.len(), 1);
        assert_eq!(repaired.drop.paired[0].name, "Android Phone");
        assert_eq!(repaired.drop.paired[0].id, "abcdef0123456789");
        assert_eq!(repaired.drop.paired[0].token, "abcdef0123456789abcdef0123456789");
    }

    #[test]
    fn capture_config_defaults_bitrate_resolution_and_round_trip() {
        let def = Config::default();
        assert_eq!(def.capture.shot_quality, ShotQuality::Lossless);
        assert!(def.capture.shot_open_editor);
        assert!(def.capture.shot_copy_clipboard);
        assert!(!def.capture.shot_include_cursor);
        assert_eq!(def.capture.rec_fps, RecFps::Fps60);
        assert_eq!(def.capture.rec_fps.fps(), 60);
        assert_eq!(def.capture.rec_quality, RecQuality::High);
        assert_eq!(def.capture.rec_resolution, RecResolution::Native);
        assert!(def.capture.rec_hardware_encode);
        assert!(def.capture.rec_audio_system);
        assert!(!def.capture.rec_audio_mic);
        assert!(def.capture.rec_include_cursor);
        assert!(def.capture.replace_win_shift_s);
        assert!(def.capture.shortcut_record);

        // Bitrate scaling increases cleanly across quality tiers, resolution, and fps.
        let b_compact = RecQuality::Compact.bitrate_bps(1920, 1080, 60);
        let b_bal = RecQuality::Balanced.bitrate_bps(1920, 1080, 60);
        let b_high = RecQuality::High.bitrate_bps(1920, 1080, 60);
        let b_ultra = RecQuality::Ultra.bitrate_bps(1920, 1080, 60);
        assert!(b_compact < b_bal && b_bal < b_high && b_high < b_ultra);
        assert!(RecQuality::High.bitrate_bps(1920, 1080, 30) < b_high);
        assert!(RecQuality::High.bitrate_bps(1920, 1080, 120) > b_high);
        assert!(RecQuality::High.bitrate_bps(3840, 2160, 60) > b_high);

        // Even H.264 dimension clamping for Native, 1080p, and 720p (including odd inputs!).
        for (res, input, expect) in [
            (RecResolution::Native, (1921, 1081), (1920, 1080)),
            (RecResolution::P1080, (2560, 1440), (1920, 1080)),
            (RecResolution::P720, (1920, 1080), (1280, 720)),
            (RecResolution::P720, (1365, 769), (1278, 720)),
            (RecResolution::P1080, (801, 601), (800, 600)),
        ] {
            let (w, h) = res.fit(input.0, input.1);
            assert_eq!(w % 2, 0, "width must be even");
            assert_eq!(h % 2, 0, "height must be even");
            assert_eq!((w, h), expect);
        }

        // TOML round-trip preserves all capture settings and old configs load defaults cleanly.
        let old = Config::parse("[bar]\nheight = 44\n");
        assert_eq!(old.capture, CaptureConfig::default());

        let mut c = Config::default();
        c.capture.shot_quality = ShotQuality::Balanced;
        c.capture.shot_open_editor = false;
        c.capture.shot_include_cursor = true;
        c.capture.rec_fps = RecFps::Fps120;
        c.capture.rec_quality = RecQuality::Ultra;
        c.capture.rec_resolution = RecResolution::P1080;
        c.capture.rec_hardware_encode = false;
        c.capture.rec_audio_mic = true;
        c.capture.replace_win_shift_s = false;
        c.capture.shortcut_record = false;
        let rt = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert_eq!(rt.capture, c.capture);
    }
}
