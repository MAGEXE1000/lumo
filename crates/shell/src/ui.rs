//! The controls. A view is a function that draws itself and says what can be clicked;
//! anything that has to move is declared here and carried out by the compositor.
use crate::state::*;
#[allow(unused_imports)]
pub use lumo_compose::{
    brand_color, draw_ai_thinking_dots, draw_ai_working_ring, draw_brand, draw_mail_hero_stack, draw_provider_badge, draw_soft_pulse_ring, draw_storage_dot_matrix, draw_wall_preview, Brand, Entrance, MailBrand, MatrixSegment, WallScene,
};
use lumo_compose::{Align, Bitmap, Painter, TextStyle, Thumb};
use lumo_core::color::{rgb, Color, Palette};
use lumo_core::config::{StartIcon, WallpaperPreset};
use lumo_core::{rect, Rect};
use std::rc::Rc;

/// Map a saved `WallpaperPreset` to its flagship `WallScene` (`None` for `System`).
pub const fn wall_scene_for(preset: WallpaperPreset) -> Option<WallScene> {
    match preset {
        WallpaperPreset::System => None,
        WallpaperPreset::ObsidianSilk => Some(WallScene::ObsidianSilk),
        WallpaperPreset::NorthernAurora => Some(WallScene::NorthernAurora),
        WallpaperPreset::AlpineTwilight => Some(WallScene::AlpineTwilight),
        WallpaperPreset::AmberHorizon => Some(WallScene::AmberHorizon),
        WallpaperPreset::DeepCaustics => Some(WallScene::DeepCaustics),
        WallpaperPreset::CelestialMesh => Some(WallScene::CelestialMesh),
    }
}

/// Map a flagship `WallScene` back to its `WallpaperPreset`.
#[allow(dead_code)]
pub const fn preset_for_wall_scene(scene: WallScene) -> WallpaperPreset {
    match scene {
        WallScene::ObsidianSilk => WallpaperPreset::ObsidianSilk,
        WallScene::NorthernAurora => WallpaperPreset::NorthernAurora,
        WallScene::AlpineTwilight => WallpaperPreset::AlpineTwilight,
        WallScene::AmberHorizon => WallpaperPreset::AmberHorizon,
        WallScene::DeepCaustics => WallpaperPreset::DeepCaustics,
        WallScene::CelestialMesh => WallpaperPreset::CelestialMesh,
    }
}

#[allow(dead_code)]
pub mod g {
    //! Icon codes mapped to authentic rounded Coolicons vector paths in `lumo_compose::icons`.
    use lumo_compose::icons::glyph as cg;
    pub const SETTINGS: char = '\u{E713}';
    pub const SEARCH: char = '\u{E721}';
    pub const REFRESH: char = '\u{E72C}';
    pub const WIFI: [char; 5] = ['\u{EB5E}', '\u{E872}', '\u{E873}', '\u{E874}', '\u{E701}'];
    pub const ETHERNET: char = '\u{E839}';
    pub const OFFLINE: char = '\u{F384}';
    pub const BLUETOOTH: char = '\u{E702}';
    pub const VOLUME: [char; 4] = ['\u{E992}', '\u{E993}', '\u{E994}', '\u{E995}'];
    pub const MUTE: char = '\u{E74F}';
    pub const POWER: char = '\u{E7E8}';
    pub const LOCK: char = '\u{E72E}';
    pub const MOON: char = '\u{E708}';
    pub const RESTART: char = '\u{E777}';
    pub const SIGN_OUT: char = '\u{F3B1}';
    pub const PLAY: char = '\u{F5B0}';
    pub const PAUSE: char = '\u{F8AE}';
    pub const NEXT: char = '\u{F8AD}';
    pub const PREV: char = '\u{F8AC}';
    pub const BELL: char = '\u{EA8F}';
    pub const CALENDAR: char = '\u{E787}';
    pub const ADD: char = '\u{E710}';
    pub const DOWNLOAD: char = '\u{E896}';
    pub const DELETE: char = '\u{E74D}';
    pub const PIN: char = '\u{E718}';
    pub const UNPIN: char = '\u{E77A}';
    pub const CLOSE: char = '\u{E711}';
    pub const CHECK: char = '\u{E73E}';
    pub const RIGHT: char = '\u{E76C}';
    pub const LEFT: char = '\u{E76B}';
    pub const DOWN: char = '\u{E70D}';
    pub const UP: char = '\u{E70E}';
    pub const BACK: char = '\u{E72B}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const FILE: char = '\u{E8A5}';
    pub const GLOBE: char = '\u{E774}';
    pub const CALC: char = '\u{E8EF}';
    pub const COPY: char = '\u{E8C8}';
    pub const PASTE: char = '\u{E77F}';
    pub const CAMERA: char = '\u{E722}';
    pub const MIC: char = '\u{E720}';
    pub const MIC_OFF: char = '\u{EC54}';
    pub const PHONE: char = '\u{E717}';
    pub const GAME: char = '\u{E7FC}';
    pub const SUN: char = '\u{E706}';
    pub const NIGHT: char = '\u{F08C}';
    pub const TIMER: char = '\u{E916}';
    pub const CLOCK: char = '\u{E823}';
    pub const CPU: char = '\u{E950}';
    pub const MEMORY: char = '\u{EEA0}';
    pub const DISK: char = '\u{EDA2}';
    pub const NETWORK: char = '\u{E968}';
    pub const HEADPHONES: char = '\u{E7F6}';
    pub const SPEAKER: char = '\u{E7F5}';
    pub const KEYBOARD: char = '\u{E765}';
    pub const PERSON: char = '\u{E77B}';
    pub const BRUSH: char = '\u{E771}';
    pub const APPS: char = '\u{E71D}';
    pub const INFO: char = '\u{E946}';
    pub const LINK: char = '\u{E71B}';
    pub const SHIELD: char = '\u{EA18}';
    pub const PICTURE: char = '\u{E8B9}';
    pub const TEXT: char = '\u{E8D2}';
    pub const MORE: char = '\u{E712}';
    pub const LEAF: char = '\u{EC0A}';
    pub const SPEED: char = '\u{EC4A}';
    pub const CODE: char = '\u{E943}';
    pub const HOME: char = '\u{E80F}';
    pub const HIDE: char = '\u{ED1A}';
    pub const WINDOW: char = '\u{E8A7}';
    pub const FOCUS: char = '\u{F272}';
    pub const TODO: char = '\u{E9D5}';
    pub const STASH: char = '\u{F0E3}';
    pub const BOLT: char = '\u{E945}';
    pub const SCREEN: char = '\u{E7F4}';
    pub const PLACE: char = '\u{E707}';
    pub const CAST: char = '\u{EC15}';
    pub const PICKER: char = '\u{EF3C}';
    pub const ACCESS: char = '\u{E776}';
    pub const EDIT: char = '\u{E70F}';
    pub const KEY: char = '\u{E8D7}';
    pub const STOP: char = '\u{E71A}';
    pub const MAIL: char = '\u{E715}';
    pub const RECORD: char = '\u{E7C8}';
    pub const HANGUP: char = '\u{E778}';
    pub const SLIDERS: char = '\u{E9E9}';
    pub const TILE: char = '\u{F0E2}';
    pub const EXTERNAL: char = '\u{E8A7}';
    pub const AIRPLANE: char = '\u{E709}';
    pub const HOTSPOT: char = '\u{E704}';
    pub const SNIP: char = '\u{F406}';
    pub const DISPLAYS: char = '\u{E7F3}';
    pub const SPARKLE: char = '\u{F4A5}';
    pub const TASK_VIEW: char = '\u{E7C4}';
    pub const MOUSE: char = '\u{E962}';
    pub const MOBILE: char = '\u{E8EA}';
    pub const SKY_PARTLY: char = '\u{F101}';
    pub const SKY_CLOUDY: char = '\u{F102}';
    pub const SKY_FOG: char = '\u{F103}';
    pub const SKY_RAIN: char = '\u{F104}';
    pub const SKY_SNOW: char = '\u{F105}';
    pub const SKY_STORM: char = '\u{F106}';
    pub const BATTERY: [char; 11] = ['\u{E850}', '\u{E851}', '\u{E852}', '\u{E853}', '\u{E854}', '\u{E855}', '\u{E856}', '\u{E857}', '\u{E858}', '\u{E859}', '\u{E83F}'];
    pub const CHARGING: [char; 11] = ['\u{E85A}', '\u{E85B}', '\u{E85C}', '\u{E85D}', '\u{E85E}', '\u{E85F}', '\u{E860}', '\u{E861}', '\u{E862}', '\u{E83E}', '\u{EA93}'];

    // Rounded Coolicons v2 glyphs (verified in `lumo_compose::icons::glyph`).
    pub const POWER_BATTERY: char = cg::POWER_BATTERY;
    pub const TOOLS: char = cg::TOOLS;
    pub const TOOLBOX: char = cg::TOOLBOX;
    pub const SPACES: char = cg::SPACES;
    pub const SPACE_STUDY: char = cg::SPACE_STUDY;
    pub const SPACE_WORK: char = cg::SPACE_WORK;
    pub const SPACE_WEB: char = cg::SPACE_WEB;
    pub const SPACE_CREATE: char = cg::SPACE_CREATE;
    pub const SPACE_MUSIC: char = cg::SPACE_MUSIC;
    pub const LAYOUT_FREE: char = cg::LAYOUT_FREE;
    pub const LAYOUT_HALVES: char = cg::LAYOUT_HALVES;
    pub const LAYOUT_FOCUS: char = cg::LAYOUT_FOCUS;
    pub const LAYOUT_THIRDS: char = cg::LAYOUT_THIRDS;
    pub const LAYOUT_GRID: char = cg::LAYOUT_GRID;
    pub const FLAME: char = cg::FLAME;
    pub const ALARM: char = cg::ALARM;
    pub const BELL_OFF: char = cg::BELL_OFF;
    pub const CLEAR_ALL: char = cg::CLEAR_ALL;
    pub const ACTIVITY: char = cg::ACTIVITY;
    pub const FOLDER_PLUS: char = cg::FOLDER_PLUS;
    pub const APPS_GROUP: char = cg::APPS_GROUP;
    pub const NOTES: char = cg::NOTES;
    pub const CONVERT: char = cg::CONVERT;
    pub const DESKTOP: char = cg::DESKTOP;
    pub const ZAP: char = cg::ZAP;
    pub const TERMINAL: char = cg::TERMINAL;
    pub const CHECK_ALL: char = cg::CHECK_ALL;
    // Rounded Coolicons v3 glyphs (verified in `lumo_compose::icons::glyph`).
    pub const PAPERCLIP: char = cg::PAPERCLIP;
    pub const REPLY: char = cg::REPLY;
    pub const TRASH_FULL: char = cg::TRASH_FULL;
    pub const CLIPBOARD: char = cg::CLIPBOARD;
    pub const UNDO: char = cg::UNDO;
    pub const INBOX: char = cg::INBOX;
    pub const ARCHIVE: char = cg::ARCHIVE;
    pub const STAR: char = cg::STAR;
    pub const EYE: char = cg::EYE;
    // Rounded Coolicons v5 glyphs (verified in `lumo_compose::icons::glyph`).
    pub const COFFEE: char = cg::COFFEE;
    pub const USB_DRIVE: char = cg::USB_DRIVE;
    pub const EJECT: char = cg::EJECT;
    pub const ARCHIVE_ZIP: char = cg::ARCHIVE_ZIP;
    pub const IMAGE_FX: char = cg::IMAGE_FX;
    pub const BUNDLE_IO: char = cg::BUNDLE_IO;
    pub const TRANSFER: char = cg::TRANSFER;
    // Rounded Coolicons v5 Voice Mixer glyphs (verified in `lumo_compose::icons::glyph`).
    pub const PTT: char = cg::PTT;
    pub const ROBOT_FX: char = cg::ROBOT_FX;
    pub const MEGAPHONE: char = cg::MEGAPHONE;
    pub const AUTOTUNE: char = cg::AUTOTUNE;
    pub const PITCH_WAVE: char = cg::PITCH_WAVE;
    pub const REVERB_WAVES: char = cg::REVERB_WAVES;
    pub const EAR_DESTROYER: char = cg::EAR_DESTROYER;
    pub const SPARKLE_FX: char = cg::SPARKLE_FX;
    // Rounded Coolicons v4 glyphs for Personalize & Music (verified in `lumo_compose::icons::glyph`).
    pub const GALLERY: char = cg::GALLERY;
    pub const WALLPAPER: char = cg::WALLPAPER;
    pub const CURSOR: char = cg::CURSOR;
    pub const BAR: char = cg::BAR;
    pub const WINDOWS: char = cg::WINDOWS;
    pub const GAMEPAD: char = cg::GAMEPAD;
    pub const SPARKLES: char = cg::SPARKLES;
    pub const LOOK: char = cg::LOOK;
    pub const SHIELD_LOCK: char = cg::SHIELD_LOCK;
    pub const IMAGES: char = cg::IMAGES;
    pub const VINYL: char = cg::VINYL;
    // Rounded Coolicons v5 glyphs for full IMAP Mail & Multi-Select (verified in `lumo_compose::icons::glyph`).
    pub const SEND: char = cg::SEND;
    pub const MAIL_OPEN: char = cg::MAIL_OPEN;
    pub const CHECK_SQUARE: char = cg::CHECK_SQUARE;
    pub const LIST_CHECK: char = cg::LIST_CHECK;
    pub const STAR_FILLED: char = cg::STAR_FILLED;
    // Rounded Coolicons v5 v8 glyphs (DND Moon fill, Synced Lyrics, Video/Stream).
    pub const MOON_FILLED: char = cg::MOON_FILLED;
    pub const LYRICS: char = cg::LYRICS;
    pub const VIDEO: char = cg::VIDEO;
    pub const TV: char = cg::TV;
    // Rounded Coolicons v5 v9 glyphs (Multi-Select, Mail Unsubscribe/Snooze, Force Uninstall).
    pub const SQUARE: char = cg::SQUARE;
    pub const UNSUBSCRIBE: char = cg::UNSUBSCRIBE;
    pub const SNOOZE: char = cg::SNOOZE;
    pub const FORCE_UNINSTALL: char = cg::FORCE_UNINSTALL;
    pub const WARNING_OCTAGON: char = cg::WARNING_OCTAGON;
    // Rounded Coolicons v5 v10 glyphs (Mail Forward/Resend, Center-Bar Update, What's New Changelog).
    pub const FORWARD: char = cg::FORWARD;
    pub const CLOUD_DOWNLOAD: char = cg::CLOUD_DOWNLOAD;
    pub const ROCKET: char = cg::ROCKET;
    // Rounded Coolicons v5 v11 glyphs (Drop File Shelf & drag-out grip handle; UNDO already above).
    pub const SHELF: char = cg::SHELF;
    pub const DRAG: char = cg::DRAG;
    // Rounded Coolicons v5 v12 glyphs (Vault / Connected Accounts).
    pub const SHIELD_CHECK: char = cg::SHIELD_CHECK;
    pub const USER_PLUS: char = cg::USER_PLUS;
    pub const UNLOCK: char = cg::UNLOCK;
    pub const KEY_ICON: char = cg::KEY;
    pub const EYE_OFF: char = cg::EYE_OFF;
    pub const PLUS: char = cg::PLUS;
    // Rounded Coolicons v5 v13 glyphs (Coda Voice Mixer).
    pub const VOICE_MIXER: char = cg::VOICE_MIXER;
    pub const EQUALIZER: char = cg::EQUALIZER;
    pub const EFFECTS_WAND: char = cg::EFFECTS_WAND;
    pub const HEADPHONES_OFF: char = cg::HEADPHONES_OFF;
    pub const HEADPHONES_MONITOR: char = cg::HEADPHONES_MONITOR;
    // Rounded Coolicons v5 v14 glyphs (v0.8.0: Taskbar Groups, Voice Swipe, Cursors, Edit).
    pub const UNGROUP: char = cg::UNGROUP;
    pub const SWIPE_HINT: char = cg::SWIPE_HINT;
    pub const HAND_POINTER: char = cg::HAND_POINTER;
    pub const CURSOR_PTR: char = cg::CURSOR_PTR;
    pub const PENCIL: char = cg::PENCIL;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    Toggle(bool),
    Radio(bool),
    Slider,
    Field,
}

#[derive(Clone)]
pub struct Spot {
    pub r: Rect,
    pub act: Act,
    /// Right click.
    pub alt: Act,
    /// For screen readers.
    pub label: String,
    /// What it shows at the moment, also for them; may change while the button is held.
    pub detail: String,
    pub role: Role,
    /// Corner radius of the hover highlight; `None`: no highlight.
    pub glow: Option<f32>,
    /// When `true`, `Surface::hover` NEVER draws a generic `Frame` hover rectangle over this spot
    /// (used for segmented tabs driven by GPU `TabPill` so hover never creates double pills!).
    pub no_hover_plate: bool,
    /// A slider's value.
    pub value: f32,
    /// Shown in a bubble while hovering.
    pub tip: Option<String>,
    /// Can be dragged along the bar.
    pub drag: Option<String>,
    /// Something of the stash that can be dragged into other programs.
    pub take: Option<u64>,
    /// The sprite that gives way when this is pressed.
    pub pic: Option<String>,
}

/// A picture that keeps its identity between redraws, so it can glide to its new place.
#[derive(Clone)]
pub struct Sprite {
    pub key: String,
    pub r: Rect,
    pub draw: Drawn,
    /// Grows when the pointer comes near.
    pub magnify: bool,
    /// Optional stagger delay in milliseconds for entrance/state-change spring animations.
    pub delay_ms: u32,
}
#[derive(Clone)]
pub enum Drawn {
    Icon(Rc<Bitmap>, f32),
    /// Name to take a letter from while there is no icon.
    Letter(String),
    Dot(Color),
    /// One animated digit tile of a login code card.
    PillDigit {
        ch: char,
        bg: Color,
        fg: Color,
        radius: f32,
    },
    /// The mark of Start.
    Mark(StartIcon),
    /// Animated gliding thumb for every toggle switch.
    ToggleThumb {
        col: Color,
    },
    /// Legacy animated gliding active pill (superseded by GPU underlay `Drawn::TabPill`).
    #[allow(dead_code)]
    SegmentPill {
        label: String,
        bg: Color,
        fg: Color,
        radius: f32,
    },
    /// True GPU DirectComposition underlay sliding pill (`lumo_compose::TabPill`) gliding strictly
    /// BELOW crisp Direct2D text labels with zero text blur and zero double-pill hover collision.
    TabPill {
        key: u64,
        rect: Rect,
        rad: f32,
        color: Color,
    },
    /// Bouncy popping counter / status badge pill (unread notifications, live tags).
    BadgePill {
        text: String,
        bg: Color,
        fg: Color,
    },
    /// Breathing live indicator dot for active voice calls & gaming parties.
    PulseDot {
        col: Color,
    },
    /// Staggered popping icon/avatar tile inside notification & live call banners.
    /// For messaging notifications, renders the person/group avatar BIG (`icon`) with the true app
    /// icon in a crisp circular badge (`app_badge`) at the bottom-right corner.
    ToastBadge {
        icon: Option<Rc<Bitmap>>,
        app_badge: Option<Rc<Bitmap>>,
        glyph: char,
        bg: Color,
        fg: Color,
        ring: Color,
        round: bool,
        is_photo: bool,
    },
    /// Animated To-Do checkbox circle that pops on check and glides smoothly on row add/delete.
    CheckDot {
        checked: bool,
        bg: Color,
        fg: Color,
    },
    /// Animated Timer quick-preset pill button (`15 min`, `25 min`, `50 min`).
    PresetPill {
        label: String,
        bg: Color,
        fg: Color,
        radius: f32,
    },
    /// Compositor-animated circular progress gauge (`lumo_compose::RingGauge`): sweeps smoothly
    /// from `0% -> value` on panel open and glides to live telemetry updates without resetting.
    Ring {
        col: Color,
        track: Color,
        stroke: f32,
        value: f32,
        delay_ms: u16,
    },
    /// Staggered bottom-up entrance sprite carrying a pre-configured `Entrance` choreography
    /// (Home cards, Start tiles, Start search bar, Settings cards) — replays ONLY on fresh panel
    /// open / page switch, NEVER on background 1s telemetry ticks or scrolling.
    EnterCard {
        inner: Box<Drawn>,
        entrance: Entrance,
    },
    /// Start menu app or 2×2 folder tile sprite supporting tactile `1.06×` drop-folder target
    /// bloom (`play::group_target_bloom`) and `1.10 -> 1.0` merge/open pop (`play::group_merge_pop`).
    GroupTile {
        icons: Vec<Option<Rc<Bitmap>>>,
        label: String,
        is_folder: bool,
        drop_target: bool,
        pop_seq: u32,
        entrance: Entrance,
    },
    /// GPU-composited capsule slider bar (`lumo_compose::SliderBar`) for immediate Volume &
    /// Brightness controls with silky `Motion::slider_glide()` inertia and clean 0% track edge.
    Slider {
        fill_col: Color,
        track_col: Color,
        value: f32,
        glyph: Option<char>,
        readout: String,
        on_fill: Color,
        on_track: Color,
    },
    /// Crisp animated text/header block sprite (for `Ui::enter_header` / `Ui::enter_text_line`).
    Text {
        text: String,
        size: f32,
        weight: u16,
        color: Color,
        align: Align,
    },
    /// GPU-composited Material 3 Expressive wavy progress bar (`lumo_compose::WavyBar`).
    Wavy {
        value: f32,
        active_col: Color,
        track_col: Color,
        moving: bool,
    },
    /// GPU-composited DND Moon button (`lumo_compose::MoonFill`): liquid crescent fill/empty
    /// with gentle tilt & spring pop and ZERO white background circle.
    MoonToggle {
        on: bool,
        size: f32,
        dim_col: Color,
        active_col: Color,
    },
    /// Keyed notification group card rendered inside `Body.sprites` so single dismiss and
    /// `Clear all` play butter-smooth `play::card_vanish_scaled` while surviving cards glide
    /// upward smoothly to close the gap (0% idle CPU). When `stack_order` is `Some(idx)`,
    /// expanding/collapsing a stacked group runs `play::stack_deploy` / `play::stack_collapse`.
    NotifyCard {
        group_key: String,
        app: String,
        title: String,
        body: String,
        when: String,
        count: usize,
        tint: Option<Color>,
        avatar: Option<Rc<Bitmap>>,
        app_badge: Option<Rc<Bitmap>>,
        avatar_round: bool,
        avatar_is_photo: bool,
        rad: f32,
        vanish_order: u16,
        stack_order: Option<usize>,
    },
    /// Keyed clipboard item card rendered inside `Body.sprites` so single & multi-select
    /// deletion plays butter-smooth `play::card_vanish_scaled` while surviving items glide smoothly.
    ClipCard {
        title: String,
        sub: String,
        when: String,
        glyph: char,
        swatch: Option<Color>,
        thumb: Option<Rc<Bitmap>>,
        pinned: bool,
        selected: bool,
        selecting: bool,
        checked: bool,
        rad: f32,
        vanish_order: u16,
    },
    /// Animated green-check celebration badge (`play::success_check_pop`) for Uninstall completion.
    SuccessCheck {
        bg: Color,
        fg: Color,
    },
    /// Zero-CPU GPU orbiting luminous comet halo around a working AI brand icon (`lumo_compose::AiOrbitRing`).
    AiOrbit {
        accent: Color,
        active: bool,
    },
    /// Zero-CPU GPU staggered 3-dot thinking wave (`lumo_compose::AiThinkingDots`).
    AiDots {
        color: Color,
        active: bool,
    },
}
impl PartialEq for Drawn {
    fn eq(&self, o: &Self) -> bool {
        match (self, o) {
            (Drawn::Icon(a, x), Drawn::Icon(b, y)) => Rc::ptr_eq(a, b) && x == y,
            (Drawn::Letter(a), Drawn::Letter(b)) => a == b,
            (Drawn::Dot(a), Drawn::Dot(b)) => a == b,
            (Drawn::PillDigit { ch: a, bg: ab, fg: af, radius: ar }, Drawn::PillDigit { ch: b, bg: bb, fg: bf, radius: br }) => {
                a == b && ab == bb && af == bf && ar == br
            }
            (Drawn::Mark(a), Drawn::Mark(b)) => a == b,
            (Drawn::ToggleThumb { col: a }, Drawn::ToggleThumb { col: b }) => a == b,
            (Drawn::SegmentPill { label: al, bg: ab, fg: af, radius: ar }, Drawn::SegmentPill { label: bl, bg: bb, fg: bf, radius: br }) => {
                al == bl && ab == bb && af == bf && ar == br
            }
            (Drawn::TabPill { key: ak, rect: ar, rad: ad, color: ac }, Drawn::TabPill { key: bk, rect: br, rad: bd, color: bc }) => {
                ak == bk && ar == br && (ad - bd).abs() < 0.05 && ac == bc
            }
            (Drawn::BadgePill { text: at, bg: ab, fg: af }, Drawn::BadgePill { text: bt, bg: bb, fg: bf }) => at == bt && ab == bb && af == bf,
            (Drawn::PulseDot { col: a }, Drawn::PulseDot { col: b }) => a == b,
            (
                Drawn::ToastBadge { icon: ai, app_badge: aab, glyph: ag, bg: ab, fg: af, ring: arg, round: ar, is_photo: ap },
                Drawn::ToastBadge { icon: bi, app_badge: bab, glyph: bg, bg: bb, fg: bf, ring: brg, round: br, is_photo: bp },
            ) => {
                let same_rc = |x: &Option<Rc<Bitmap>>, y: &Option<Rc<Bitmap>>| match (x, y) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                same_rc(ai, bi) && same_rc(aab, bab) && ag == bg && ab == bb && af == bf && arg == brg && ar == br && ap == bp
            }
            (Drawn::CheckDot { checked: ac, bg: ab, fg: af }, Drawn::CheckDot { checked: bc, bg: bb, fg: bf }) => ac == bc && ab == bb && af == bf,
            (Drawn::PresetPill { label: al, bg: ab, fg: af, radius: ar }, Drawn::PresetPill { label: bl, bg: bb, fg: bf, radius: br }) => {
                al == bl && ab == bb && af == bf && ar == br
            }
            (
                Drawn::Ring { col: ac, track: at, stroke: as_, value: av, delay_ms: ad },
                Drawn::Ring { col: bc, track: bt, stroke: bs, value: bv, delay_ms: bd },
            ) => ac == bc && at == bt && (as_ - bs).abs() < 0.05 && (av - bv).abs() < 0.002 && ad == bd,
            (Drawn::EnterCard { inner: ai, entrance: ae }, Drawn::EnterCard { inner: bi, entrance: be }) => ai == bi && ae == be,
            (
                Drawn::GroupTile { icons: ai, label: al, is_folder: af, drop_target: ad, pop_seq: ap, entrance: ae },
                Drawn::GroupTile { icons: bi, label: bl, is_folder: bf, drop_target: bd, pop_seq: bp, entrance: be },
            ) => {
                ai.len() == bi.len()
                    && ai.iter().zip(bi.iter()).all(|(x, y)| match (x, y) {
                        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                        (None, None) => true,
                        _ => false,
                    })
                    && al == bl
                    && af == bf
                    && ad == bd
                    && ap == bp
                    && ae == be
            }
            (
                Drawn::Slider { fill_col: af, track_col: at, value: av, glyph: ag, readout: ar, on_fill: aof, on_track: aot },
                Drawn::Slider { fill_col: bf, track_col: bt, value: bv, glyph: bg, readout: br, on_fill: bof, on_track: bot },
            ) => af == bf && at == bt && (av - bv).abs() < 0.0005 && ag == bg && ar == br && aof == bof && aot == bot,
            (
                Drawn::Text { text: at, size: as_, weight: aw, color: ac, align: aa },
                Drawn::Text { text: bt, size: bs, weight: bw, color: bc, align: ba },
            ) => at == bt && (as_ - bs).abs() < 0.05 && aw == bw && ac == bc && aa == ba,
            (
                Drawn::Wavy { value: av, active_col: aa, track_col: at, moving: am },
                Drawn::Wavy { value: bv, active_col: ba, track_col: bt, moving: bm },
            ) => (av - bv).abs() < 0.0005 && aa == ba && at == bt && am == bm,
            (
                Drawn::MoonToggle { on: ao, size: as_, dim_col: ad, active_col: aa },
                Drawn::MoonToggle { on: bo, size: bs, dim_col: bd, active_col: ba },
            ) => ao == bo && (as_ - bs).abs() < 0.1 && ad == bd && aa == ba,
            (
                Drawn::NotifyCard {
                    group_key: agk,
                    app: aa,
                    title: at,
                    body: ab,
                    when: aw,
                    count: ac,
                    tint: ati,
                    avatar: aav,
                    app_badge: aab,
                    avatar_round: ar,
                    avatar_is_photo: ap,
                    rad: ard,
                    stack_order: aso,
                    ..
                },
                Drawn::NotifyCard {
                    group_key: bgk,
                    app: ba,
                    title: bt,
                    body: bb,
                    when: bw,
                    count: bc,
                    tint: bti,
                    avatar: bav,
                    app_badge: bab,
                    avatar_round: br,
                    avatar_is_photo: bp,
                    rad: brd,
                    stack_order: bso,
                    ..
                },
            ) => {
                let same_rc = |x: &Option<Rc<Bitmap>>, y: &Option<Rc<Bitmap>>| match (x, y) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                agk == bgk
                    && aa == ba
                    && at == bt
                    && ab == bb
                    && aw == bw
                    && ac == bc
                    && ati == bti
                    && same_rc(aav, bav)
                    && same_rc(aab, bab)
                    && ar == br
                    && ap == bp
                    && (ard - brd).abs() < 0.1
                    && aso == bso
            }
            (
                Drawn::ClipCard {
                    title: at,
                    sub: asu,
                    when: aw,
                    glyph: ag,
                    swatch: asw,
                    thumb: ath,
                    pinned: ap,
                    selected: ase,
                    selecting: asg,
                    checked: ac,
                    rad: ar,
                    ..
                },
                Drawn::ClipCard {
                    title: bt,
                    sub: bsu,
                    when: bw,
                    glyph: bg,
                    swatch: bsw,
                    thumb: bth,
                    pinned: bp,
                    selected: bse,
                    selecting: bsg,
                    checked: bc,
                    rad: br,
                    ..
                },
            ) => {
                let same_rc = |x: &Option<Rc<Bitmap>>, y: &Option<Rc<Bitmap>>| match (x, y) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                };
                at == bt
                    && asu == bsu
                    && aw == bw
                    && ag == bg
                    && asw == bsw
                    && same_rc(ath, bth)
                    && ap == bp
                    && ase == bse
                    && asg == bsg
                    && ac == bc
                    && (ar - br).abs() < 0.1
            }
            (Drawn::SuccessCheck { bg: ab, fg: af }, Drawn::SuccessCheck { bg: bb, fg: bf }) => ab == bb && af == bf,
            (Drawn::AiOrbit { accent: aa, active: ab }, Drawn::AiOrbit { accent: ba, active: bb }) => aa == ba && ab == bb,
            (Drawn::AiDots { color: aa, active: ab }, Drawn::AiDots { color: ba, active: bb }) => aa == ba && ab == bb,
            _ => false,
        }
    }
}

/// Everything a view declares besides what it paints.
#[derive(Default, Clone)]
pub struct Out {
    pub spots: Vec<Spot>,
    /// Where the scrolled part goes and how tall it is.
    pub body: Option<(Rect, f32)>,
    /// Optional smooth GPU spring auto-scroll target in DIPs for `Body` (e.g. synced real-time lyrics).
    pub auto_scroll_y: Option<f32>,
    pub caret: Option<Rect>,
    /// The selection frame; it glides between places.
    pub ring: Option<(Rect, f32)>,
    pub sprites: Vec<Sprite>,
    pub wave: Option<(Rect, Color)>,
    /// GPU radial countdown ring: `(id, rect, remaining_fraction, remaining_duration, paused, color, track)`.
    pub countdown: Option<(u64, Rect, f32, std::time::Duration, bool, Color, Color)>,
    pub thumbs: Vec<Thumb>,
    /// Text too long for its place: it scrolls by.
    pub marquee: Option<(Rect, String, TextStyle)>,
    /// Optional staggered bottom-up entrance choreography for the surface's body/chrome sprites.
    /// Views can also attach `Entrance` directly per sprite via `Ui::enter_sprite(...)` or
    /// `Drawn::EnterCard { .. }`, or declare ring gauges via `Ui::ring_gauge(...)` / `Drawn::Ring`.
    pub entrance: Option<Entrance>,
    /// Text fields: where the text starts, how wide it is, its size.
    pub edits: Vec<(Field, Rect, f32)>,
    /// Y positions (DIPs, in the view's own coordinates) inside the empty gap between two cards or sections.
    /// A panel's open-bounce may be cut there and nowhere else, so no card is ever torn across two layers.
    pub breaks: Vec<f32>,
}

pub struct Ui<'a, 'p> {
    pub p: &'a mut Painter<'p>,
    pub st: &'a State,
    pub c: Palette,
    pub out: Out,
    pub ctx: Ctx,
    /// True during static offscreen `--render` so `tab_pill` paints directly under D2D text.
    pub offscreen: bool,
}

/// What depends on the screen the view is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ctx {
    /// How many app buttons fit in the bar.
    pub apps: usize,
    pub monitor: isize,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Normal,
    Quiet,
}

impl<'a, 'p> Ui<'a, 'p> {
    pub fn new(p: &'a mut Painter<'p>, st: &'a State, ctx: Ctx) -> Self {
        Ui { p, st, c: st.pal, out: Out::default(), ctx, offscreen: false }
    }
    pub fn with_palette(p: &'a mut Painter<'p>, st: &'a State, ctx: Ctx, c: Palette) -> Self {
        Ui { p, st, c, out: Out::default(), ctx, offscreen: false }
    }
    pub fn with_palette_offscreen(p: &'a mut Painter<'p>, st: &'a State, ctx: Ctx, c: Palette) -> Self {
        Ui { p, st, c, out: Out::default(), ctx, offscreen: true }
    }
    pub fn style(size: f32, weight: u16, color: Color, align: Align) -> TextStyle {
        TextStyle { size, weight, align, color, wrap: false }
    }
    pub fn text(&self, s: &str, r: Rect, size: f32, weight: u16, color: Color) {
        self.p.text(s, r, Self::style(size, weight, color, Align::Left));
    }
    pub fn center(&self, s: &str, r: Rect, size: f32, weight: u16, color: Color) {
        self.p.text(s, r, Self::style(size, weight, color, Align::Center));
    }
    pub fn right(&self, s: &str, r: Rect, size: f32, weight: u16, color: Color) {
        self.p.text(s, r, Self::style(size, weight, color, Align::Right));
    }
    /// Wrapped text. Returns its height.
    pub fn para(&self, s: &str, r: Rect, size: f32, color: Color) -> f32 {
        let h = self.p.shared().measure(s, size, 500, Some(r.w)).1;
        self.p.text(s, rect(r.x, r.y, r.w, h.min(r.h) + 1.0), TextStyle { size, weight: 500, align: Align::Left, color, wrap: true });
        h
    }
    /// Mark `y` (DIPs) as a safe place to cut the panel (or its scrolled body) for the open-bounce:
    /// it MUST lie in the empty transparent gap between two cards / sections, never across a card or text.
    pub fn section_break(&mut self, y: f32) {
        self.out.breaks.push(y);
    }
    pub fn card(&self, r: Rect) {
        let q = self.c.card_radius;
        self.p.fill(r, q, self.c.card);
        if self.c.pack == lumo_core::color::Pack::Ink {
            self.p.stroke(r, q, 1.0, self.c.line);
        }
    }
    /// Make an area clickable.
    pub fn spot(&mut self, r: Rect, label: &str, glow: f32, act: Act) -> &mut Spot {
        self.out.spots.push(Spot {
            r,
            act,
            alt: Act::None,
            label: label.into(),
            detail: String::new(),
            role: Role::Button,
            glow: Some(glow),
            no_hover_plate: false,
            value: 0.0,
            tip: None,
            drag: None,
            take: None,
            pic: None,
        });
        self.out.spots.last_mut().unwrap()
    }
    pub fn icon_button(&mut self, r: Rect, glyph: char, label: &str, act: Act) -> &mut Spot {
        self.p.icon(glyph, r, 15.5, self.c.dim);
        self.spot(r, label, r.h / 2.0, act)
    }
    /// Unified prominent `34×34` circular top-left Back button for sub-panels.
    pub fn back_button(&mut self, head: &mut Rect, act: Act) {
        let back = head.cut_left(36.0).center(34.0, 34.0);
        self.p.fill(back, 17.0, self.c.card);
        self.p.stroke(back, 17.0, 1.0, self.c.line);
        self.p.icon(g::LEFT, back, 17.5, self.c.text);
        let label = lumo_core::i18n::tr("Back");
        self.spot(back, label, 17.0, act).tip = Some(label.into());
        head.cut_left(8.0);
    }
    /// Unified prominent `34×34` circular top-left Back button for tinted headers (e.g. Weather).
    pub fn back_button_tinted(&mut self, head: &mut Rect, bg: Color, fg: Color, act: Act) {
        let back = head.cut_left(36.0).center(34.0, 34.0);
        self.p.fill(back, 17.0, bg);
        self.p.stroke(back, 17.0, 1.0, fg.alpha(fg.a * 0.22));
        self.p.icon(g::LEFT, back, 17.5, fg);
        let label = lumo_core::i18n::tr("Back");
        self.spot(back, label, 17.0, act).tip = Some(label.into());
        head.cut_left(8.0);
    }
    pub fn button(&mut self, r: Rect, glyph: Option<char>, label: &str, kind: Kind, act: Act) -> &mut Spot {
        let (bg, fg, weight) = match kind {
            Kind::Primary => (self.c.accent, self.c.on_accent, 700),
            Kind::Normal => (self.c.track, self.c.text, 600),
            Kind::Quiet => (Color::BLACK.alpha(0.0), self.c.dim, 600),
        };
        let q = match self.c.pack {
            lumo_core::color::Pack::Pebbles => r.h / 2.0,
            _ => (r.h / 2.0).min(self.c.control_radius),
        };
        self.p.fill(r, q, bg);
        match glyph {
            Some(gl) if label.is_empty() => self.p.icon(gl, r, 14.5, fg),
            Some(gl) => {
                let w = self.p.measure(label, 13.0, weight) + 22.0;
                let mut row = r.center(w.min(r.w - 12.0), r.h);
                self.p.icon(gl, row.cut_left(16.0), 14.5, fg);
                row.cut_left(6.0);
                self.text(label, row, 13.0, weight, fg);
            }
            None => self.center(label, r.inset(8.0, 0.0), 13.0, weight, fg),
        }
        self.spot(r, label, q, act)
    }
    /// The whole row is interactive. Padding positions only the switch itself.
    /// Uses `Palette::toggle_colors(on)` (>= 4.0:1 track-to-thumb contrast in every theme)
    /// and a stable action/label sprite key (never `r.y`) so scrolling never collides thumbs.
    pub fn toggle(&mut self, r: Rect, pad: f32, radius: f32, on: bool, label: &str, act: Act) {
        let (track, thumb) = self.c.toggle_colors(on);
        let t = rect(r.right() - pad - 46.0, r.cy() - 13.0, 46.0, 26.0);
        self.p.fill(t, 13.0, track);
        let x = if on { t.right() - 13.0 } else { t.x + 13.0 };
        let thumb_r = rect(x - 9.5, t.cy() - 9.5, 19.0, 19.0);
        let key = toggle_sprite_key(label, &act);
        self.out.sprites.push(Sprite {
            key,
            r: thumb_r,
            draw: Drawn::ToggleThumb { col: thumb },
            magnify: false,
            delay_ms: 0,
        });
        self.spot(r, label, radius, act).role = Role::Toggle(on);
    }
    /// Thick pure-contrast GPU-composited capsule slider (Volume & Brightness bars) backed by
    /// `lumo_compose::SliderBar` (`Motion::slider_glide()`). At `value <= 0.01`, renders pure
    /// clean track with zero clipped white sliver behind the icon!
    pub fn capsule_slider(&mut self, r: Rect, value: f32, glyph: char, readout: &str, label: &str, slide: Slide) {
        let v = value.clamp(0.0, 1.0);
        let q = r.h / 2.0;
        let fill_col = if self.c.dark { Color::WHITE } else { rgb(0x141418) };
        let on_fill = if self.c.dark { rgb(0x0d0d10) } else { Color::WHITE };
        let key = slider_sprite_key(&slide);
        self.out.sprites.push(Sprite {
            key,
            r,
            draw: Drawn::Slider {
                fill_col,
                track_col: self.c.track,
                value: v,
                glyph: Some(glyph),
                readout: readout.into(),
                on_fill,
                on_track: self.c.text,
            },
            magnify: false,
            delay_ms: 0,
        });
        let s = self.spot(r, label, q, Act::Slide(slide));
        s.role = Role::Slider;
        s.glow = None;
        s.value = v;
    }
    /// A pack-aware slider: notched LEDs in Graphite, crisp hairline in Ink, bold high-contrast
    /// block in Poster, lush rounded pill in Smooth/Pebbles/Glow.
    pub fn slider(&mut self, r: Rect, value: f32, glyph: Option<char>, label: &str, slide: Slide) {
        let v = value.clamp(0.0, 1.0);
        let q = match self.c.pack {
            lumo_core::color::Pack::Pebbles => r.h / 2.0,
            _ => (r.h / 2.0).min(self.c.control_radius),
        };
        match self.c.pack {
            lumo_core::color::Pack::Graphite => {
                let segs = 18usize;
                let lit = (v * segs as f32).round() as usize;
                let gap = 2.5;
                let sw = ((r.w - (segs as f32 - 1.0) * gap) / segs as f32).max(2.0);
                for i in 0..segs {
                    let sx = r.x + i as f32 * (sw + gap);
                    self.p.fill(rect(sx, r.y + 4.0, sw, (r.h - 8.0).max(8.0)), 2.0, if i < lit { self.c.accent } else { self.c.track });
                }
            }
            lumo_core::color::Pack::Ink => {
                let bar = rect(r.x, r.cy() - 1.5, r.w, 3.0);
                self.p.fill(bar, 1.5, self.c.track);
                self.p.fill(rect(bar.x, bar.y, bar.w * v, 3.0), 1.5, self.c.text);
                self.p.circle(bar.x + bar.w * v, bar.cy(), 5.5, self.c.text);
            }
            _ => {
                self.p.fill(r, q, self.c.track);
                let fill = rect(r.x, r.y, (r.h + (r.w - r.h) * v).max(r.h), r.h);
                self.p.fill(fill, q, self.c.accent);
                if let Some(gl) = glyph {
                    self.p.icon(gl, rect(r.x, r.y, r.h, r.h), (r.h * 0.44).min(17.0), self.c.on_accent);
                }
            }
        }
        let s = self.spot(r, label, q, Act::Slide(slide));
        s.role = Role::Slider;
        s.glow = None;
        s.value = v;
    }
    /// Emit a true GPU DirectComposition underlay sliding pill (`lumo_compose::TabPill`) that
    /// glides strictly underneath crisp Direct2D text labels (and paints directly in `--render`).
    pub fn tab_pill(&mut self, key: u64, active_rect: Rect, rad: f32, color: Color) {
        if self.offscreen {
            self.p.fill(active_rect, rad, color);
        }
        self.out.sprites.push(Sprite {
            key: format!("seg:tab:{key}"),
            r: active_rect,
            draw: Drawn::TabPill { key, rect: active_rect, rad, color },
            magnify: false,
            delay_ms: 0,
        });
    }
    /// Clickable segmented tab spot with `no_hover_plate = true` so the generic hover `Frame`
    /// never draws a colliding second rectangle over a sliding `TabPill`.
    pub fn tab_spot(&mut self, r: Rect, label: &str, active: bool, act: Act) -> &mut Spot {
        let s = self.spot(r, label, 0.0, act);
        s.role = Role::Radio(active);
        s.glow = None;
        s.no_hover_plate = true;
        s
    }
    pub fn segments(&mut self, r: Rect, items: &[(String, bool, Act)]) {
        let outer_r = (r.h / 2.0).min(self.c.control_radius);
        let inner_r = (outer_r - 2.5).max(5.0);
        self.p.fill(r, outer_r, self.c.well);
        let cells = r.inset(3.0, 3.0).columns(items.len(), 3.0);
        // Stable deterministic FNV-1a key per segmented group so the single GPU `TabPill` glides smoothly across clicks.
        let mut h: u64 = 0xcbf29ce484222325;
        for (lbl, _, _) in items {
            for b in lbl.as_bytes() {
                h ^= *b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            h ^= 0xff;
            h = h.wrapping_mul(0x100000001b3);
        }
        let pill_bg = match self.c.pack {
            lumo_core::color::Pack::Poster | lumo_core::color::Pack::Graphite | lumo_core::color::Pack::Pebbles => self.c.accent,
            _ => self.c.raised,
        };
        let pill_fg = match self.c.pack {
            lumo_core::color::Pack::Poster | lumo_core::color::Pack::Graphite | lumo_core::color::Pack::Pebbles => self.c.on_accent,
            _ => self.c.text,
        };
        if let Some((_, cell)) = items.iter().zip(&cells).find(|(( _, on, _), _)| *on) {
            self.tab_pill(h, *cell, inner_r, pill_bg);
        }
        for ((label, on, act), cell) in items.iter().zip(cells) {
            if *on {
                self.center(label, cell.inset(4.0, 0.0), 12.5, 700, pill_fg);
            } else {
                self.center(label, cell.inset(4.0, 0.0), 12.5, 600, self.c.dim);
            }
            self.tab_spot(cell, label, *on, act.clone());
        }
    }
    pub fn field(&mut self, r: Rect, f: Field, placeholder: &str, glyph: Option<char>, size: f32) {
        let on = self.st.field == Some(f);
        let rad = (r.h / 2.0).min(self.c.control_radius + 2.0);
        self.p.fill(r, rad, if on { self.c.raised } else { self.c.well });
        if on {
            self.p.stroke(r, rad, 1.0, self.c.text.alpha(0.18));
        }
        let mut a = r.inset(14.0, 0.0);
        if let Some(gl) = glyph {
            self.p.icon(gl, a.cut_left(18.0), 15.0, self.c.dim);
            a.cut_left(8.0);
        }
        let s = self.spot(r, placeholder, rad, Act::Field(f));
        s.role = Role::Field;
        s.glow = None;
        self.edit(a, f, placeholder, size);
    }
    /// The text of a field, its selection, inline IME composition and caret.
    pub fn edit(&mut self, a: Rect, f: Field, placeholder: &str, size: f32) {
        let empty = Default::default();
        let t = self.st.drafts.get(&f).unwrap_or(&empty);
        let on = self.st.field == Some(f);
        let secret = matches!(
            f,
            Field::WifiPassword | Field::MailPassword | Field::AiSecret | Field::VaultPassword | Field::VaultApiSecret
        );
        let mask = |s: String| {
            if secret {
                "•".repeat(s.chars().count())
            } else {
                s.replace('\n', "↵")
            }
        };
        let shown = mask(if on { t.display_text() } else { t.text.clone() });
        if shown.is_empty() {
            self.text(placeholder, a, size, 500, self.c.faint);
        }
        let x = |at: usize| {
            let prefix: String = shown.chars().take(at).collect();
            self.p.measure(&prefix, size, 500)
        };
        let caret = x(if on { t.display_caret() } else { t.caret });
        let preedit = on.then(|| t.preedit_range()).flatten().map(|(l, r)| (x(l), x(r)));
        let marked = if preedit.is_some() {
            None
        } else {
            let m = t.selection();
            (m.0 != m.1).then(|| (x(m.0), x(m.1)))
        };
        // Keep the caret in view while focused; at rest show from the start without slicing the left edge.
        let shift = if on { (caret - a.w + 4.0).max(0.0) } else { 0.0 };
        self.out.edits.push((f, rect(a.x - shift, a.y, a.w + shift, a.h), size));
        self.p.clip(a.inset(-1.0, 0.0));
        if let Some((l, r)) = marked.filter(|_| on) {
            self.p.fill(rect(a.x + l - shift, a.cy() - size * 0.75, r - l, size * 1.5), 4.0, self.c.accent.alpha(0.35));
        }
        if !shown.is_empty() {
            self.text(&shown, rect(a.x - shift, a.y, a.w + shift + 1000.0, a.h), size, 500, self.c.text);
        }
        if let Some((l, r)) = preedit {
            let y = a.cy() + size * 0.65;
            self.p.fill(rect(a.x + l - shift, y, (r - l).max(2.0), 1.5), 0.75, self.c.accent.alpha(0.85));
        }
        self.p.unclip();
        if on {
            self.out.caret = Some(rect(a.x + caret - shift, a.cy() - size * 0.7, 1.6, size * 1.4));
        }
    }
    /// Draw an app, file, mail image, or clipboard thumbnail, or its first letter until it arrives.
    pub fn picture(&self, i: &IconRef, r: Rect) {
        // Out of sight there is no need to load anything either.
        if !self.p.sees(r) {
            return;
        }
        match i {
            IconRef::Glyph(gl) => self.p.icon(*gl, r, r.h * 0.56, self.c.text),
            IconRef::App(k) | IconRef::File(k) => match self.st.icon(k) {
                Some(b) => self.p.image_fit(&b, r, 1.0),
                None => letter(self.p, &self.c, &self.st.app_name(k), r),
            },
            IconRef::MailImage(k) => {
                if let Some(b) = self.st.mail_image(k) {
                    self.p.image_fit_rounded(&b, r, 10.0, 1.0);
                }
            }
            IconRef::WallPreset(preset_id) => {
                if let Some(b) = self.st.wall_preset_thumb(preset_id) {
                    self.p.image(&b, r, 12.0, 1.0);
                } else {
                    self.p.fill(r, 12.0, self.c.card);
                }
            }
        }
    }
    /// Draw a subtle left-to-right ambient color-tinted card (used for Notifications cards, tinted
    /// by the app/sender icon's dominant color).
    #[allow(dead_code)]
    pub fn tinted_card(&self, r: Rect, radius: f32, tint: Option<Color>) {
        self.p.tinted_card(r, radius, self.c.card, tint, self.c.dark);
    }
    /// Declare a compositor-animated circular progress ring (`0% -> value` smooth sweep on panel
    /// open via `RingGauge`; also falls back cleanly to static `p.ring` in headless `--render`).
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn ring_gauge(&mut self, key: impl Into<String>, r: Rect, stroke: f32, value: f32, col: Color, track: Color, delay_ms: u16) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::Ring { col, track, stroke, value: value.clamp(0.0, 1.0), delay_ms },
            magnify: false,
            delay_ms: delay_ms as u32,
        });
    }
    /// Declare a GPU-composited Material 3 Expressive wavy progress bar (`lumo_compose::WavyBar`).
    /// Pass `value < 0.0` (e.g. `-1.0`) for true M3 Expressive indeterminate sweeping capsule mode;
    /// pass `0.0..=1.0` for determinate advancing wavy progress.
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn wavy_progress(&mut self, key: impl Into<String>, r: Rect, value: f32, active_col: Color, track_col: Color, moving: bool) {
        let v = if value < 0.0 { -1.0 } else { value.clamp(0.0, 1.0) };
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::Wavy { value: v, active_col, track_col, moving },
            magnify: false,
            delay_ms: 0,
        });
    }
    /// Declare an animated green-check celebration badge powered by `play::success_check_pop`.
    #[allow(dead_code)]
    pub fn success_check_badge(&mut self, key: impl Into<String>, r: Rect, bg: Color, fg: Color) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::SuccessCheck { bg, fg },
            magnify: false,
            delay_ms: 0,
        });
    }
    /// Declare a zero-CPU GPU orbiting comet ring around a working AI icon (`AiOrbitRing`).
    /// When `active == false`, compositor animations stop immediately (0% idle GPU/CPU).
    #[allow(dead_code)]
    pub fn ai_orbit_ring(&mut self, key: impl Into<String>, r: Rect, accent: Color, active: bool) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::AiOrbit { accent, active },
            magnify: false,
            delay_ms: 0,
        });
    }
    /// Declare zero-CPU GPU staggered 3-dot AI thinking wave (`AiThinkingDots`).
    #[allow(dead_code)]
    pub fn ai_thinking_dots(&mut self, key: impl Into<String>, r: Rect, color: Color, active: bool) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::AiDots { color, active },
            magnify: false,
            delay_ms: 0,
        });
    }
    /// Declare a GPU-composited DND Moon button (`lumo_compose::MoonFill`): liquid crescent fill
    /// when `on == true` and outline crescent when `on == false`, with ZERO white background circle.
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn moon_toggle(&mut self, key: impl Into<String>, r: Rect, on: bool, size: f32, dim_col: Color, active_col: Color) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::MoonToggle { on, size, dim_col, active_col },
            magnify: false,
            delay_ms: 0,
        });
    }
    /// Declare a keyed notification card sprite inside `Body.sprites` for smooth GPU vanish +
    /// automatic gap-close gliding on single dismiss and staggered `Clear all`.
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn notify_card_sprite(
        &mut self,
        key: impl Into<String>,
        group_key: impl Into<String>,
        r: Rect,
        app: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        when: impl Into<String>,
        count: usize,
        tint: Option<Color>,
        avatar: Option<Rc<Bitmap>>,
        app_badge: Option<Rc<Bitmap>>,
        avatar_round: bool,
        avatar_is_photo: bool,
        rad: f32,
        vanish_order: u16,
    ) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::NotifyCard {
                group_key: group_key.into(),
                app: app.into(),
                title: title.into(),
                body: body.into(),
                when: when.into(),
                count,
                tint,
                avatar,
                app_badge,
                avatar_round,
                avatar_is_photo,
                rad,
                vanish_order,
                stack_order: None,
            },
            magnify: false,
            delay_ms: 0,
        });
    }
    /// Declare a keyed stacked notification child card inside `Body.sprites` that cascades out
    /// smoothly with `play::stack_deploy` on group expand and collapses cleanly with `play::stack_collapse`.
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn notify_stack_card_sprite(
        &mut self,
        key: impl Into<String>,
        group_key: impl Into<String>,
        r: Rect,
        app: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        when: impl Into<String>,
        count: usize,
        tint: Option<Color>,
        avatar: Option<Rc<Bitmap>>,
        app_badge: Option<Rc<Bitmap>>,
        avatar_round: bool,
        avatar_is_photo: bool,
        rad: f32,
        vanish_order: u16,
        stack_order: Option<usize>,
    ) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::NotifyCard {
                group_key: group_key.into(),
                app: app.into(),
                title: title.into(),
                body: body.into(),
                when: when.into(),
                count,
                tint,
                avatar,
                app_badge,
                avatar_round,
                avatar_is_photo,
                rad,
                vanish_order,
                stack_order,
            },
            magnify: false,
            delay_ms: 0,
        });
    }
    /// Declare a keyed clipboard card sprite inside `Body.sprites` for smooth `play::card_vanish_scaled`
    /// deletion and automatic gap-close gliding in both single and multi-select modes.
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn clip_card_sprite(
        &mut self,
        key: impl Into<String>,
        r: Rect,
        title: impl Into<String>,
        sub: impl Into<String>,
        when: impl Into<String>,
        glyph: char,
        swatch: Option<Color>,
        thumb: Option<Rc<Bitmap>>,
        pinned: bool,
        selected: bool,
        selecting: bool,
        checked: bool,
        rad: f32,
        vanish_order: u16,
    ) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::ClipCard {
                title: title.into(),
                sub: sub.into(),
                when: when.into(),
                glyph,
                swatch,
                thumb,
                pinned,
                selected,
                selecting,
                checked,
                rad,
                vanish_order,
            },
            magnify: false,
            delay_ms: 0,
        });
    }
    /// Declare a sprite with staggered bottom-up entrance choreography (`Entrance::card(i)`,
    /// `Entrance::tile(i)`, `Entrance::search_bar()`, `Entrance::label(i)`).
    #[allow(dead_code)]
    pub fn enter_sprite(&mut self, key: impl Into<String>, r: Rect, draw: Drawn, entrance: Entrance) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::EnterCard { inner: Box::new(draw), entrance },
            magnify: false,
            delay_ms: entrance.stagger_ms as u32,
        });
    }
    /// Declare an island header element (clock, greeting, title row) bouncing up smoothly on
    /// fresh panel open / route change via `Entrance::header()` (`Motion::text_enter()`).
    #[allow(dead_code)]
    pub fn enter_header(&mut self, key: impl Into<String>, r: Rect, draw: Drawn) {
        self.enter_sprite(key, r, draw, Entrance::header());
    }
    /// Declare a staggered element/text block bouncing up smoothly on fresh panel open / route
    /// change via `Entrance::text_line(line_idx)` (`Motion::text_enter()`).
    #[allow(dead_code)]
    pub fn enter_text(&mut self, key: impl Into<String>, r: Rect, draw: Drawn, line_idx: usize) {
        self.enter_sprite(key, r, draw, Entrance::text_line(line_idx));
    }
    /// Convenience helper for an animated header text string (`Entrance::header()`).
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn enter_heading(&mut self, key: impl Into<String>, text: impl Into<String>, r: Rect, size: f32, weight: u16, color: Color, align: Align) {
        self.enter_header(key, r, Drawn::Text { text: text.into(), size, weight, color, align });
    }
    /// Convenience helper for an animated staggered text line (`Entrance::text_line(line_idx)`).
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn enter_text_line(&mut self, key: impl Into<String>, text: impl Into<String>, r: Rect, size: f32, weight: u16, color: Color, align: Align, line_idx: usize) {
        self.enter_text(key, r, Drawn::Text { text: text.into(), size, weight, color, align }, line_idx);
    }
    /// Declare an animated Start menu app or 2×2 folder tile sprite supporting tactile `1.06×`
    /// drop-folder target bloom (`play::group_target_bloom`) and merge/open pop (`play::group_merge_pop`).
    #[allow(dead_code, clippy::too_many_arguments)]
    pub fn group_tile_sprite(
        &mut self,
        key: impl Into<String>,
        r: Rect,
        icons: Vec<Option<Rc<Bitmap>>>,
        label: impl Into<String>,
        is_folder: bool,
        drop_target: bool,
        pop_seq: u32,
        entrance: Entrance,
    ) {
        self.out.sprites.push(Sprite {
            key: key.into(),
            r,
            draw: Drawn::GroupTile {
                icons,
                label: label.into(),
                is_folder,
                drop_target,
                pop_seq,
                entrance,
            },
            magnify: false,
            delay_ms: entrance.stagger_ms as u32,
        });
    }
    /// Draw a bounded aspect-fit rounded image cleanly.
    #[allow(dead_code)]
    pub fn image_fit_rounded(&self, b: &Bitmap, r: Rect, radius: f32) -> Rect {
        self.p.image_fit_rounded(b, r, radius, 1.0)
    }
    /// Who a notification is from: messaging/contact picture BIG with the true app icon in a crisp
    /// circular badge on the bottom-right corner, or the true app icon BIG.
    pub fn sender(&self, n: &lumo_platform::notify::Note, r: Rect) {
        let sender_key = self.st.sender(n);
        let app_bmp = (!sender_key.is_empty()).then(|| self.st.icon(&sender_key)).flatten();
        let app_ref = if sender_key.is_empty() { IconRef::Glyph(g::BELL) } else { IconRef::App(sender_key.clone()) };
        let messaging = lumo_core::toast::is_messaging_app(&n.aumid, &n.app);
        match n.face.as_ref().filter(|_| self.p.sees(r)).and_then(|f| Some((self.st.icon(&format!("{}{}", crate::icons::FACE, f.path))?, f.round))) {
            Some((b, round)) => {
                let rad = if round || messaging { r.h / 2.0 } else { r.h * 0.28 };
                self.p.image(&b, r, rad, 1.0);
                if let Some(app_icon) = app_bmp {
                    draw_corner_app_badge(self.p, &app_icon, r, self.c.card);
                } else if !n.aumid.is_empty() {
                    let s = (r.h * 0.40).clamp(15.0, 18.0).round();
                    let pad = 2.0;
                    let badge = rect(r.right() - s - pad, r.bottom() - s - pad, s, s);
                    self.p.circle(badge.cx(), badge.cy(), s * 0.5 + pad, self.c.card);
                    self.picture(&app_ref, badge);
                }
            }
            None => match app_bmp {
                Some(b) => self.p.image_fit(&b, r, 1.0),
                None => self.picture(&app_ref, r),
            },
        }
    }
    pub fn empty(&self, r: Rect, glyph: char, title: &str, sub: &str) {
        let a = r.center(r.w - 40.0, 78.0);
        self.p.icon(glyph, rect(a.x, a.y, a.w, 26.0), 22.0, self.c.faint);
        self.center(title, rect(a.x, a.y + 32.0, a.w, 20.0), 13.5, 700, self.c.dim);
        self.center(sub, rect(a.x, a.y + 52.0, a.w, 18.0), 12.0, 500, self.c.faint);
    }
}

/// Crisp capsule battery pill: solid vibrant emerald green with a centered filled Iconoir lightning
/// bolt inside while charging (zero mid-bolt seam); clean matte outline & charge bar on battery.
pub fn draw_battery_pill(p: &Painter, c: &Palette, b: &lumo_platform::power::Battery, r: Rect) {
    let pct = (b.percent as f32 / 100.0).clamp(0.0, 1.0);
    let bw = (r.w - 3.5).max(18.0);
    let bh = r.h.clamp(12.0, 15.0);
    let body = rect(r.x, r.cy() - bh * 0.5, bw, bh);
    let nub = rect(body.right() + 1.3, r.cy() - bh * 0.22, 2.1, bh * 0.44);
    let rad = (bh * 0.38).clamp(3.5, 5.5);
    if b.charging {
        let green = c.good;
        // Solid luminous emerald pill so the centered white lightning bolt pops at EVERY percentage.
        p.fill(body, rad, green);
        p.fill(nub, 1.0, green);
        p.icon(g::BOLT, body, (bh * 0.84).clamp(9.5, 13.0), Color::WHITE);
    } else {
        let fill_col = if b.percent <= 10 {
            c.bad
        } else if b.percent <= 20 {
            c.warn
        } else {
            c.text
        };
        let border = if b.percent <= 20 { fill_col.alpha(0.85) } else { c.text.alpha(0.48) };
        p.fill(body, rad, c.text.alpha(0.08));
        let inner = body.inset(2.0, 2.0);
        let fill_w = (inner.w * pct).max(if b.percent > 0 { 2.5 } else { 0.0 });
        if fill_w > 0.0 {
            p.fill(rect(inner.x, inner.y, fill_w, inner.h), (rad - 1.5).max(1.2), fill_col);
        }
        p.stroke(body, rad, 1.35, border);
        p.fill(nub, 1.0, border);
    }
}

/// Draw a small circular app icon badge anchored cleanly inside the bottom-right corner of `bounds`,
/// framed by a crisp surface-color ring (strictly inside `bounds` so compositor sprite layers never clip it).
pub fn draw_corner_app_badge(p: &Painter, app_icon: &Bitmap, bounds: Rect, ring_col: Color) {
    let s = (bounds.h * 0.40).clamp(16.0, 20.0).round();
    let pad = 2.0;
    let bx = bounds.right() - s - pad;
    let by = bounds.bottom() - s - pad;
    let badge = rect(bx, by, s, s);
    p.circle(badge.cx(), badge.cy(), s * 0.5 + pad, ring_col);
    p.circle(badge.cx(), badge.cy(), s * 0.5, lumo_core::color::rgb(0x18181c));
    p.image(app_icon, badge.inset(1.0, 1.0), (s - 2.0) * 0.5, 1.0);
}

/// Pick crisp dark or white ink for maximum contrast on top of `bg`.
pub fn ink_on(bg: Color) -> Color {
    if bg.luminance() > 0.36 {
        lumo_core::color::rgb(0x0b0b0e)
    } else {
        Color::WHITE
    }
}

pub fn letter(p: &Painter, c: &Palette, name: &str, r: Rect) {
    p.fill(r, r.h * 0.26, c.track);
    let l: String = name.chars().next().unwrap_or('?').to_uppercase().collect();
    p.text(&l, r, Ui::style(r.h * 0.5, 600, c.dim, Align::Center));
}

/// Draw the Start mark: crisp Windows 11 blue 4-pane grid, accent-tinted Windows
/// grid, or Smooth's original 4-drop mark.
pub fn draw_start_mark(p: &Painter, c: &Palette, kind: StartIcon, r: Rect) {
    let side = r.w.min(r.h);
    match kind {
        StartIcon::WindowsBlue | StartIcon::WindowsAccent => {
            let gap = (side * 0.11).clamp(1.2, 2.4);
            let s = ((side - gap) / 2.0).max(2.0);
            let total = s * 2.0 + gap;
            let x0 = r.cx() - total / 2.0;
            let y0 = r.cy() - total / 2.0;
            let rad = (s * 0.24).clamp(1.2, 3.0);
            let cols = match kind {
                StartIcon::WindowsBlue => [rgb(0x5bcaff), rgb(0x3cb8ff), rgb(0x38b4ff), rgb(0x1b9bff)],
                StartIcon::WindowsAccent => [c.accent.mix(Color::WHITE, 0.22), c.accent, c.accent, c.accent.mix(Color::BLACK, 0.14)],
                StartIcon::Smooth => unreachable!(),
            };
            for (i, col) in cols.into_iter().enumerate() {
                let q = rect(x0 + (i % 2) as f32 * (s + gap), y0 + (i / 2) as f32 * (s + gap), s, s);
                p.fill(q, rad, col);
            }
        }
        StartIcon::Smooth => {
            let gap = (side * 0.10).clamp(1.4, 2.6);
            let s = ((side - gap) / 2.0).max(2.0);
            let total = s * 2.0 + gap;
            let x0 = r.cx() - total / 2.0;
            let y0 = r.cy() - total / 2.0;
            for (i, col) in [c.accent, c.accent.mix(c.text, 0.55), c.accent.mix(c.text, 0.55), c.accent].into_iter().enumerate() {
                let q = rect(x0 + (i % 2) as f32 * (s + gap), y0 + (i / 2) as f32 * (s + gap), s, s);
                p.fill(q, s * 0.38, col);
            }
        }
    }
}

pub fn draw_sprite(p: &Painter, c: &Palette, d: &Drawn, r: Rect) {
    match d {
        Drawn::Icon(b, o) => p.image_fit(b, r, *o),
        Drawn::Letter(n) => letter(p, c, n, r),
        Drawn::Dot(col) => p.fill(r, r.h / 2.0, *col),
        Drawn::PillDigit { ch, bg, fg, radius } => {
            p.fill(r, *radius, *bg);
            let s = ch.to_string();
            p.text(&s, r, Ui::style((r.h * 0.46).clamp(16.0, 28.0), 700, *fg, Align::Center));
        }
        Drawn::Mark(kind) => draw_start_mark(p, c, *kind, r),
        Drawn::ToggleThumb { col } => p.circle(r.cx(), r.cy(), (r.w.min(r.h) / 2.0).max(2.0), *col),
        Drawn::SegmentPill { label, bg, fg, radius } => {
            p.fill(r, *radius, *bg);
            p.text(label, r.inset(4.0, 0.0), Ui::style(12.5, 700, *fg, Align::Center));
        }
        // Rendered strictly underneath D2D text (via GPU `TabPill` live or `Ui::tab_pill` when offscreen).
        Drawn::TabPill { .. } => {}
        Drawn::BadgePill { text, bg, fg } => {
            p.fill(r, r.h / 2.0, *bg);
            p.text(text, r.inset(2.0, 0.0), Ui::style((r.h * 0.56).clamp(9.5, 11.5), 700, *fg, Align::Center));
        }
        Drawn::PulseDot { col } => {
            let rad = (r.w.min(r.h) / 2.0).max(2.0);
            p.circle(r.cx(), r.cy(), rad, col.alpha(0.28));
            p.circle(r.cx(), r.cy(), rad * 0.62, *col);
        }
        Drawn::ToastBadge { icon, app_badge, glyph, bg, fg, ring, round, is_photo } => {
            match icon {
                Some(b) if *is_photo => {
                    // Leave a clean 4px inset on bottom-right when badged so the circular app icon
                    // sits right on the edge of the person/group picture with zero layer clipping!
                    let photo = if app_badge.is_some() { rect(r.x, r.y, (r.w - 4.0).max(20.0), (r.h - 4.0).max(20.0)) } else { r };
                    let rad = if *round { photo.h / 2.0 } else { (photo.h * 0.28).min(13.0) };
                    p.image(b, photo, rad, 1.0);
                    if let Some(app_b) = app_badge {
                        draw_corner_app_badge(p, app_b, r, *ring);
                    }
                }
                Some(b) => {
                    // True app icon rendered big and crisp without cropping transparent bounds.
                    p.image_fit(b, r.inset(1.0, 1.0), 1.0);
                }
                None => {
                    let tile = if app_badge.is_some() { rect(r.x, r.y, (r.w - 4.0).max(20.0), (r.h - 4.0).max(20.0)) } else { r };
                    let rad = if *round { tile.h / 2.0 } else { (tile.h * 0.28).min(13.0) };
                    p.fill(tile, rad, *bg);
                    p.icon(*glyph, tile, (tile.h * 0.48).clamp(16.0, 24.0), *fg);
                    if let Some(app_b) = app_badge {
                        draw_corner_app_badge(p, app_b, r, *ring);
                    }
                }
            }
        }
        Drawn::CheckDot { checked, bg, fg } => {
            let rad = (r.w.min(r.h) / 2.0).max(2.0);
            if *checked {
                p.circle(r.cx(), r.cy(), rad, *bg);
                p.icon(g::CHECK, r, (r.h * 0.56).clamp(9.0, 13.0), *fg);
            } else {
                p.stroke(r.inset(1.0, 1.0), rad, 1.5, *bg);
            }
        }
        Drawn::PresetPill { label, bg, fg, radius } => {
            p.fill(r, *radius, *bg);
            p.text(label, r.inset(4.0, 0.0), Ui::style(12.0, 600, *fg, Align::Center));
        }
        Drawn::Ring { col, track, stroke, value, .. } => {
            let rad = (r.w.min(r.h) * 0.5 - stroke * 0.5 - 1.5).max(1.0);
            p.ring(r.cx(), r.cy(), rad, *stroke, *value, *col, *track);
        }
        Drawn::EnterCard { inner, .. } => draw_sprite(p, c, inner, r),
        Drawn::GroupTile { icons, label, is_folder, drop_target, .. } => {
            if *is_folder {
                let rad = (r.h * 0.28).clamp(11.0, 15.0);
                p.fill(r, rad, if *drop_target { c.accent.alpha(0.18) } else { c.card });
                p.stroke(r, rad, if *drop_target { 2.0 } else { 1.0 }, if *drop_target { c.accent } else { c.line });
                if icons.is_empty() {
                    p.icon(g::APPS_GROUP, r, (r.h * 0.42).clamp(16.0, 22.0), c.dim);
                } else {
                    let inner = r.inset(5.0, 5.0);
                    let gap = 4.0;
                    let cell = ((inner.w.min(inner.h) - gap) * 0.5).max(10.0);
                    let ox = inner.cx() - cell - gap * 0.5;
                    let oy = inner.cy() - cell - gap * 0.5;
                    for (idx, bmp) in icons.iter().take(4).enumerate() {
                        let cr = rect(ox + (idx % 2) as f32 * (cell + gap), oy + (idx / 2) as f32 * (cell + gap), cell, cell);
                        match bmp {
                            Some(b) => p.image_fit(b, cr, 1.0),
                            None => p.fill(cr, 5.0, c.track),
                        }
                    }
                }
            } else {
                if *drop_target {
                    let rad = (r.h * 0.28).clamp(10.0, 15.0);
                    p.fill(r, rad, c.accent.alpha(0.18));
                    p.stroke(r, rad, 2.0, c.accent);
                }
                let icon_box = if *drop_target { r.inset(3.0, 3.0) } else { r };
                match icons.first().and_then(|o| o.as_ref()) {
                    Some(b) => p.image_fit(b, icon_box, 1.0),
                    None => letter(p, c, label, icon_box),
                }
            }
        }
        Drawn::Slider { fill_col, track_col, value, glyph, readout, on_fill, on_track } => {
            let v = value.clamp(0.0, 1.0);
            let q = r.h / 2.0;
            p.fill(r, q, *track_col);
            let fill_w = if v <= 0.01 { 0.0 } else { (r.h + (r.w - r.h) * v).clamp(r.h, r.w) };
            if fill_w > 0.0 {
                p.fill(rect(r.x, r.y, fill_w, r.h), q, *fill_col);
            }
            draw_slider_overlay(p, r, v, *glyph, readout, *on_fill, *on_track);
        }
        Drawn::Text { text, size, weight, color, align } => {
            p.text(text, r, Ui::style(*size, *weight, *color, *align));
        }
        Drawn::Wavy { value, active_col, track_col, moving } => {
            if *value < 0.0 {
                p.wavy_progress(r, -1.0, *active_col, *track_col, 0.0);
            } else {
                let v = value.clamp(0.0, 1.0);
                if *moving && v > 0.004 && v < 0.996 {
                    p.wavy_progress(r, v, *active_col, *track_col, 0.0);
                } else {
                    let stroke = (r.h * 0.36).clamp(3.6, 4.6);
                    let half_s = stroke * 0.5;
                    let cy = r.cy();
                    let x0 = r.x + half_s;
                    let x1 = (r.right() - half_s).max(x0);
                    let span = (x1 - x0).max(0.0);
                    let active_end = x0 + span * v;
                    let gap = if v > 0.004 && v < 0.996 { 6.0 + stroke } else { 0.0 };
                    let track_start = if v > 0.004 { (active_end + gap).min(x1) } else { x0 };
                    if x1 - track_start > 1.0 {
                        p.line((track_start, cy), (x1, cy), stroke, *track_col);
                    }
                    if v < 0.992 {
                        p.circle(x1, cy, half_s, active_col.alpha((active_col.a * 0.90).clamp(0.0, 1.0)));
                    }
                    if v > 0.004 && active_end - x0 > 0.5 {
                        p.line((x0, cy), (active_end, cy), stroke, *active_col);
                    }
                }
            }
        }
        Drawn::MoonToggle { on, size, dim_col, active_col } => {
            let icon_sz = (size * 0.62).clamp(12.0, *size);
            if *on {
                p.icon(g::MOON_FILLED, r, icon_sz, *active_col);
            } else {
                p.icon(g::MOON, r, icon_sz, *dim_col);
            }
        }
        Drawn::NotifyCard {
            app,
            title,
            body,
            when,
            count,
            tint,
            avatar,
            app_badge,
            avatar_round,
            avatar_is_photo,
            rad,
            ..
        } => {
            let card_h = if *count > 1 { (r.h - 8.0).max(52.0) } else { r.h };
            let card = rect(r.x, r.y, r.w, card_h);
            if *count > 1 {
                let peek = rect(card.x + 12.0, card.bottom() - 10.0, card.w - 24.0, 16.0);
                let peek_col = if c.dark { Color::WHITE.alpha(0.065) } else { Color::BLACK.alpha(0.06) };
                p.fill(peek, (rad - 4.0).max(10.0), peek_col);
            }
            p.tinted_card(card, *rad, c.card, *tint, c.dark);
            let dismiss_r = rect(card.right() - 32.0, card.y + 8.0, 24.0, 24.0);
            p.icon(g::CLOSE, dismiss_r, 15.5, c.dim);

            let mut inner = card.inset(12.0, 10.0);
            let icon_slot = inner.cut_left(42.0).center(40.0, 40.0);
            match avatar {
                Some(b) if *avatar_is_photo => {
                    let photo = if app_badge.is_some() { rect(icon_slot.x, icon_slot.y, (icon_slot.w - 4.0).max(20.0), (icon_slot.h - 4.0).max(20.0)) } else { icon_slot };
                    let irad = if *avatar_round { photo.h / 2.0 } else { (photo.h * 0.28).min(13.0) };
                    p.image(b, photo, irad, 1.0);
                    if let Some(ab) = app_badge {
                        draw_corner_app_badge(p, ab, icon_slot, c.card);
                    }
                }
                Some(b) => p.image_fit(b, icon_slot, 1.0),
                None => {
                    if app.is_empty() {
                        p.icon(g::BELL, icon_slot, 20.0, c.dim);
                    } else {
                        letter(p, c, app, icon_slot);
                    }
                }
            }
            inner.cut_left(12.0);
            let mut top = inner.cut_top(20.0);
            top.cut_right(26.0);
            let tw = p.measure(when, 11.5, 500).ceil() + 6.0;
            p.text(when, top.cut_right(tw), Ui::style(11.5, 500, c.dim, Align::Right));
            top.cut_right(6.0);
            let heading = if title.is_empty() { app.as_str() } else { title.as_str() };
            p.text(heading, top, Ui::style(14.0, 700, c.text, Align::Left));
            inner.cut_top(2.0);
            if *count > 1 {
                let extra = format!("+{}", count - 1);
                let bw = (p.measure(&extra, 11.5, 700).ceil() + 14.0).max(28.0);
                let badge_slot = inner.cut_right(bw + 4.0);
                let badge = rect(badge_slot.right() - bw, badge_slot.bottom() - 22.0, bw, 22.0);
                p.fill(badge, 11.0, if c.dark { Color::WHITE.alpha(0.14) } else { Color::BLACK.alpha(0.10) });
                p.text(&extra, badge, Ui::style(11.5, 700, c.text, Align::Center));
            }
            let body_txt = if body.is_empty() { app.as_str() } else { body.as_str() };
            p.text(
                body_txt,
                rect(inner.x, inner.y, inner.w, 34.0),
                TextStyle { size: 12.5, weight: 500, align: Align::Left, color: c.dim, wrap: true },
            );
        }
        Drawn::ClipCard {
            title,
            sub,
            when,
            glyph,
            swatch,
            thumb,
            pinned,
            selected,
            selecting,
            checked,
            rad,
            ..
        } => {
            let bg = if *checked {
                c.accent.alpha(if c.dark { 0.22 } else { 0.16 })
            } else if *selected {
                c.raised
            } else {
                c.card
            };
            p.fill(r, *rad, bg);
            if *checked {
                p.stroke(r, *rad, 1.25, c.accent.alpha(0.65));
            } else if c.pack == lumo_core::color::Pack::Ink {
                p.stroke(r, *rad, 1.0, c.line);
            }
            let mut inner = r.inset(10.0, 7.0);
            if *selecting {
                let cb = inner.cut_left(22.0);
                p.icon(if *checked { g::CHECK_SQUARE } else { g::SQUARE }, cb, 16.0, if *checked { c.accent } else { c.dim });
                inner.cut_left(6.0);
            }
            let lead = inner.cut_left(30.0).center(28.0, 28.0);
            if let Some(b) = thumb {
                p.image_fit_rounded(b, lead, 6.0, 1.0);
            } else if let Some(col) = swatch {
                p.fill(lead.inset(3.0, 3.0), 7.0, *col);
                p.stroke(lead.inset(3.0, 3.0), 7.0, 1.0, c.line);
            } else {
                p.fill(lead, 8.0, c.well);
                p.icon(*glyph, lead, 14.5, if *pinned { c.accent } else { c.dim });
            }
            inner.cut_left(9.0);
            if !*selecting {
                // Reserve space on the right for pin/delete action icons drawn by spots.
                inner.cut_right(48.0);
            }
            let mut top = inner.cut_top(19.0);
            if !when.is_empty() {
                let tw = p.measure(when, 11.0, 500).ceil() + 6.0;
                p.text(when, top.cut_right(tw), Ui::style(11.0, 500, c.faint, Align::Right));
            }
            if *pinned {
                p.icon(g::PIN, top.cut_right(16.0), 11.0, c.accent);
            }
            p.text(title, top, Ui::style(13.0, 600, c.text, Align::Left));
            if !sub.is_empty() && inner.h >= 14.0 {
                p.text(sub, inner, Ui::style(11.5, 500, c.dim, Align::Left));
            }
        }
        Drawn::SuccessCheck { bg, fg } => {
            let rad = (r.w.min(r.h) * 0.5).max(4.0);
            p.circle(r.cx(), r.cy(), rad, bg.alpha(0.18));
            p.circle(r.cx(), r.cy(), rad * 0.78, *bg);
            p.icon(g::CHECK, r, (rad * 0.88).clamp(16.0, 32.0), *fg);
        }
        Drawn::AiOrbit { accent, active } => {
            if *active {
                draw_ai_working_ring(p, r.cx(), r.cy(), (r.w.min(r.h) * 0.48).max(4.0), 0.25, *accent);
            }
        }
        Drawn::AiDots { color, active } => {
            if *active {
                draw_ai_thinking_dots(p, r, 0.25, *color);
            }
        }
    }
}

/// Draw an integrated app's authentic icon: uses the real installed `.exe` icon (lazy-cached via
/// `icons::BRAND` + `lumo_platform::ai_accounts::resolve_brand_exe`) when available, or falls back
/// seamlessly to `lumo_compose::draw_brand(p, r, brand)`.
#[allow(dead_code)]
pub fn draw_app_brand(p: &Painter, st: &State, r: Rect, brand: Brand) {
    let key = format!("{}{}", crate::icons::BRAND, brand.name());
    if let Some(bmp) = st.icon(&key) {
        p.image_fit(&bmp, r, 1.0);
    } else {
        draw_brand(p, r, brand);
    }
}

/// Map `AiProvider` to its authentic multi-color `Brand` mark.
#[allow(dead_code)]
pub fn brand_for_ai(provider: lumo_core::config::AiProvider) -> Brand {
    use lumo_core::config::AiProvider as P;
    match provider {
        P::Antigravity => Brand::Antigravity,
        P::Claude => Brand::Claude,
        P::Codex => Brand::Codex,
        P::Copilot => Brand::Copilot,
        P::Gemini => Brand::Gemini,
        P::Cursor => Brand::Cursor,
        P::T3Code => Brand::T3Code,
        P::Custom => Brand::Custom,
    }
}

/// Map `VaultProvider` to its authentic multi-color `Brand` mark.
#[allow(dead_code)]
pub fn brand_for_vault(provider: lumo_core::config::VaultProvider) -> Brand {
    match provider {
        lumo_core::config::VaultProvider::Bitwarden => Brand::Bitwarden,
        lumo_core::config::VaultProvider::ProtonPass => Brand::ProtonPass,
    }
}

/// Paint ONLY the crisp left icon and right numeric readout of a capsule slider (used both in
/// static `--render` and as the transparent text overlay above the GPU `SliderBar`).
pub fn draw_slider_overlay(p: &Painter, r: Rect, value: f32, glyph: Option<char>, readout: &str, on_fill: Color, on_track: Color) {
    let v = value.clamp(0.0, 1.0);
    let fill_w = if v <= 0.01 { 0.0 } else { (r.h + (r.w - r.h) * v).clamp(r.h, r.w) };
    if let Some(gl) = glyph {
        let icon_col = if v <= 0.01 { on_track } else { on_fill };
        p.icon(gl, rect(r.x + 2.0, r.y, r.h - 2.0, r.h), (r.h * 0.42).clamp(15.0, 19.0), icon_col);
    }
    if !readout.is_empty() {
        let text_col = if fill_w >= r.w - 42.0 { on_fill } else { on_track };
        p.text(readout, rect(r.right() - 56.0, r.y, 42.0, r.h), Ui::style(13.0, 700, text_col, Align::Right));
    }
}

/// Stable sprite key for any GPU-composited slider so pointer drags and Fn-key steps glide
/// smoothly without recreating the compositor `SliderBar`.
fn slider_sprite_key(slide: &Slide) -> String {
    match slide {
        Slide::Volume => "sld:vol".into(),
        Slide::Brightness(m) => format!("sld:bri:{m}"),
        Slide::App(exe) => format!("sld:app:{exe}"),
        Slide::Seek => "sld:seek".into(),
        Slide::Tint => "sld:tint".into(),
        Slide::BarHeight => "sld:bh".into(),
        Slide::BarGap => "sld:bg".into(),
        Slide::IconSize => "sld:is".into(),
        Slide::Magnify => "sld:mag".into(),
        Slide::VoiceInputGain => "sld:v:in".into(),
        Slide::VoiceInputGainDb => "sld:v:indb".into(),
        Slide::VoiceMicPan => "sld:v:pan".into(),
        Slide::VoiceMonitorGain => "sld:v:mon".into(),
        Slide::VoiceRoutedAppGain => "sld:v:app".into(),
        Slide::VoiceGateThresh => "sld:v:gate".into(),
        Slide::VoiceDenoise => "sld:v:dn".into(),
        Slide::VoiceDeesser => "sld:v:ds".into(),
        Slide::VoiceCompThresh => "sld:v:ct".into(),
        Slide::VoiceCompRatio => "sld:v:cr".into(),
        Slide::VoiceCompMakeup => "sld:v:cm".into(),
        Slide::VoiceEqLow => "sld:v:eql".into(),
        Slide::VoiceEqMid => "sld:v:eqm".into(),
        Slide::VoiceEqHigh => "sld:v:eqh".into(),
        Slide::VoiceToneWarmth => "sld:v:tw".into(),
        Slide::VoiceTonePresence => "sld:v:tp".into(),
        Slide::VoiceAirHarmonics => "sld:v:ah".into(),
        Slide::VoiceAirRangeKhz => "sld:v:ar".into(),
        Slide::VoiceAirMix => "sld:v:am".into(),
        Slide::VoiceSubDepth => "sld:v:sd".into(),
        Slide::VoiceSubFreqHz => "sld:v:sf".into(),
        Slide::VoiceSubMix => "sld:v:sm".into(),
        Slide::VoicePingTimeMs => "sld:v:pt".into(),
        Slide::VoicePingFeedback => "sld:v:pf".into(),
        Slide::VoicePingMix => "sld:v:pm".into(),
        Slide::VoiceFxMix => "sld:v:fxm".into(),
        Slide::VoicePitch => "sld:v:pit".into(),
        Slide::VoiceTonePad => "sld:v:tpad".into(),
        Slide::VoiceGateHoldMs => "sld:v:gh".into(),
        Slide::VoiceGateReleaseMs => "sld:v:gr".into(),
        Slide::VoiceAiNoiseStrength => "sld:v:ain".into(),
        Slide::VoiceEarDestroyerAmt => "sld:v:ed".into(),
        Slide::VoiceAutotuneSpeed => "sld:v:at".into(),
        Slide::VoiceRobotFreq => "sld:v:rf".into(),
        Slide::VoiceRobotMix => "sld:v:rm".into(),
        Slide::VoiceMegaphoneDrive => "sld:v:md".into(),
        Slide::VoiceReverbSize => "sld:v:rs".into(),
        Slide::VoiceReverbMix => "sld:v:rv".into(),
        Slide::VoiceBitcrushAmt => "sld:v:bc".into(),
        Slide::VoiceChopperRate => "sld:v:chr".into(),
        Slide::VoiceChopperDepth => "sld:v:chd".into(),
        Slide::VoiceChorusDepth => "sld:v:cod".into(),
        Slide::VoiceChorusMix => "sld:v:com".into(),
        Slide::VoiceFlangerRate => "sld:v:flr".into(),
        Slide::VoiceFlangerDepth => "sld:v:fld".into(),
        Slide::VoiceAlienRate => "sld:v:alr".into(),
        Slide::VoiceAlienDepth => "sld:v:ald".into(),
    }
}

/// Stable sprite key for any toggle row (derived from action identity + label, NEVER `r.y`,
/// so scrolling lists or background telemetry updates never drop or collide toggle thumbs).
fn toggle_sprite_key(label: &str, act: &Act) -> String {
    match act {
        Act::ToggleStartup(id) => format!("tog:startup:{id}"),
        Act::DiskToggle(kind) => format!("tog:disk:{kind:?}"),
        Act::DiskToggleTarget(id) => format!("tog:diskt:{id}"),
        Act::VoiceTogglePower => "tog:voice_pwr".into(),
        Act::VoiceToggleMonitor => "tog:voice_mon".into(),
        Act::VoiceToggleBus(b) => format!("tog:voice_bus:{b}"),
        Act::VoiceToggleMicMute => "tog:voice_mute".into(),
        Act::VoiceToggleMicMono => "tog:voice_mono".into(),
        Act::VoiceToggleAppBus(b) => format!("tog:voice_appbus:{b}"),
        Act::UninstallToggleForce => "tog:uninst_force".into(),
        Act::UninstallToggleRecycle => "tog:uninst_recycle".into(),
        Act::UninstallToggleRemnant(idx) => format!("tog:uninst_rem:{idx}"),
        Act::ToggleBatterySaver => "tog:bat_saver".into(),
        Act::ToggleNightLight => "tog:night_light".into(),
        Act::SpaceDraftDnd => "tog:space_dnd".into(),
        Act::SpaceDraftAllAtOnce => "tog:space_all".into(),
        Act::SpaceDraftKeepOpen => "tog:space_keep".into(),
        Act::Wifi(_) => "tog:wifi".into(),
        Act::Bluetooth(_) => "tog:bt".into(),
        Act::Autostart(_) => "tog:autostart".into(),
        _ => format!("tog:{label}"),
    }
}

/// `1,5 GB` style, short.
pub fn bytes(n: u64) -> String {
    let n = n as f64;
    let (v, u) = match n {
        n if n >= 1e12 => (n / 1099511627776.0, "TB"),
        n if n >= 1e9 => (n / 1073741824.0, "GB"),
        n if n >= 1e6 => (n / 1048576.0, "MB"),
        _ => (n / 1024.0, "KB"),
    };
    let s = if v >= 100.0 || u == "KB" { format!("{v:.0}") } else { format!("{v:.1}") };
    format!("{} {}", if lumo_core::i18n::decimal_comma() { s.replace('.', ",") } else { s }, lumo_core::i18n::tr(u))
}
