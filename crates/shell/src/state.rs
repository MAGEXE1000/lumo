//! Everything the interface can show, and everything it can ask for.
use lumo_compose::Bitmap;
use lumo_core::agents::{Agent, Phase};
use lumo_core::annotate::{Annotation, AnnotationDoc, AnnotationTool};
use lumo_core::color::{Color, ColorTheme, Palette};
use lumo_core::config::{
    Agents, AiAuthKind, AiProvider, AppGroup, AppsOn, CaptureMode, Config, CursorStyle, FloatEdge, Island, MusicStyle, NotifyAnchor, PanelStyle, ShortcutCmd, Space, SpaceIcon, SpaceLayout, ThemePart, VaultAuthKind, VaultProvider,
};
use lumo_core::date::{minutes, Date};
use lumo_core::edit::TextBox;
use lumo_core::feeds::{Town, Weather};
use lumo_core::ics::Event;
use lumo_core::release::{Release, Version};
use lumo_core::stash::{Sort, Stash, StashItem};
use lumo_core::store::{Habit, OwnEvent, QuickNote, ScreenTime, Todo};
use lumo_core::tasks::Task;
use lumo_core::usage::Plan;
use lumo_core::Rect;
use lumo_platform as os;
use lumo_platform::image::Pixels;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

static NEXT_TOAST_SEQ: AtomicU64 = AtomicU64::new(1);

/// Something that can be shown in a piece of glass.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Island(Island),
    Home,
    /// Full-bleed album art music player expanded from Home.
    Music,
    /// Quick tools, unit converter & live inline calculator expanded from Home.
    Tools,
    /// Dedicated built-in interactive Calculator opened from Tools.
    Calc,
    /// Dedicated built-in interactive Unit Converter opened from Tools.
    Convert,
    /// Dedicated Disk Space & safe cache Cleanup panel opened from Home Free Space card.
    Disk,
    /// Workspaces list: launch & tile groups of apps in one go (`Win+Alt+1..9`).
    Spaces,
    /// Create or edit a Space (preset icons, monitor layout preview, DND & launch toggles).
    EditSpace,
    /// Daily habit streak tracker opened from Tools.
    Habits,
    /// Quick persisted scratchpad notes expanded from Tools or Home.
    Notes,
    /// Expanded live voice call / gaming party / recording control card.
    Call,
    /// Notification center + monthly calendar panel morphed from Pill 4 (Clock + Badge).
    Notifications,
    /// Native IMAP mail inbox and Windows-vault mailbox setup flow.
    Mail,
    /// In-background tray apps & memory shortcut morphed from the `^` chevron in Pill 5.
    Background,
    /// Standalone screen-anchored notification / screenshot toast card (when `anchor != InPill`).
    Toast,
    Start,
    Code,
    /// What was copied, to choose from.
    Clips,
    /// Drag-and-drop File Shelf carrying files, folders & URLs across Spaces and apps.
    Shelf,
    /// Dedicated AI Hub panel opened from `Island::Ai` or Home/Search.
    Ai,
    /// Native Bitwarden & Proton Pass Password Vault panel (`What::Vault`).
    Vault,
    /// Unified Connected Accounts hub (`AI`, `Passwords`, `Mail`).
    Accounts,
    /// Native Coda / VoxMix Voice Mixer (`What::Voice` — DSP, virtual output, monitor, single-app routing).
    Voice,
    /// The screenshot that was just taken.
    Shot,
    /// Received Phone Drop preview square morphed smoothly out of the main island.
    DropPreview,
    /// Native post-screenshot annotation editor (`Pen`, `Highlighter`, `Arrow`, `Rect`, `Blur`, `Text`, `Crop`).
    ShotEditor,
    /// A new version, and what is new in it.
    Update,
    /// Post-update "What's New" changelog shown once on the center pill until dismissed.
    Changelog,
    /// On-demand Uninstaller & Force Uninstaller sheet (inspects remnants, locks & cleans cleanly).
    Uninstall,
    /// Built-in native Task Manager (`Processes`, `Performance`, `Startup`, `Details`, `Services`).
    Tasks,
    Switcher,
    Quick(Quick),
    Widget(Island),
    Weather,
    /// The windows of one app.
    Windows(String),
    /// Floating popup card for one taskbar app group (`cfg.bar.bar_groups`).
    BarGroup(String),
    /// One of them, taken from there by the pointer.
    Carried(isize),
    Menu(Menu),
    Tip(String),
    Settings(Page),
    Welcome(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
    Main,
    Look,
    Tray,
    Wifi,
    Bluetooth,
    Sound,
    Power,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    App(String),
    StartApp(String),
    /// Right-click context menu for an app inside a Start menu folder/group `(app_id, group_id)`.
    StartGroupApp(String, String),
    /// Right-click context menu for a Start menu app group/folder (`Open`, `Rename group`, `Ungroup all`).
    StartGroup(String),
    /// Right-click context menu for a taskbar app group (`Open`, `Pick what goes in`, `Ungroup`).
    #[allow(dead_code)]
    BarGroup(String),
    /// Asks first: many uninstallers do not.
    Uninstall(String),
    File(String),
    Bar,
    Power,
    /// The languages to choose from.
    Language,
    Stash(u64),
    /// A program that may have nothing but its icon in the notification area.
    #[allow(dead_code)]
    Tray(Option<u32>, String),
    /// Clean Smooth glass menu for a background tray app (`Open`, `Pin`, `Quit`, `App's own menu`).
    TrayApp(usize),
    /// Clean Smooth glass desktop quick-actions menu.
    Desktop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Look,
    Panels,
    Bar,
    Wallpaper,
    Cursors,
    Music,
    Home,
    Search,
    Alerts,
    Capture,
    Windows,
    Everyday,
    Keys,
    Gaming,
    Ai,
    Feeds,
    Privacy,
    About,
}
/// Convenience alias matching `SettingsTab::Cursors` / `Page::Cursors`.
#[allow(dead_code)]
pub type SettingsTab = Page;

impl Page {
    pub const ALL: [Page; 19] = [
        Page::General,
        Page::Look,
        Page::Panels,
        Page::Bar,
        Page::Wallpaper,
        Page::Cursors,
        Page::Music,
        Page::Home,
        Page::Search,
        Page::Alerts,
        Page::Capture,
        Page::Windows,
        Page::Everyday,
        Page::Keys,
        Page::Gaming,
        Page::Ai,
        Page::Feeds,
        Page::Privacy,
        Page::About,
    ];
    /// Grouped v4 Personalize sidebar order (all real functional pages).
    pub const PERSONALIZE_GROUPS: &'static [(&'static str, &'static [Page])] = &[
        ("", &[Page::General]),
        ("STYLE", &[Page::Look, Page::Panels, Page::Bar, Page::Wallpaper, Page::Cursors]),
        ("FEATURES", &[Page::Music, Page::Alerts, Page::Capture, Page::Windows, Page::Everyday, Page::Keys]),
        ("THIS PC", &[Page::Gaming, Page::Privacy, Page::About]),
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Stash,
    Todo,
    Notes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[allow(dead_code)]
pub enum Field {
    Search,
    Todo,
    Agenda,
    Timer,
    WifiPassword,
    Town,
    Github,
    Calendar,
    /// A file or address with limits.
    Limits,
    Name,
    Font,
    Accent,
    Convert,
    NoteTitle,
    NoteBody,
    Filter,
    /// The search in what was copied.
    Clips,
    MailEmail,
    MailPassword,
    MailHost,
    MailPort,
    /// Live search filter inside the Personalize Settings window.
    SettingsSearch,
    /// Space name input inside `What::EditSpace`.
    SpaceName,
    /// App filter or URL entry inside `What::EditSpace`.
    SpaceApp,
    /// New habit title input inside `What::Habits` / `What::Tools`.
    Habit,
    /// Rename Start menu app group input inside `What::Start`.
    GroupName,
    /// Quick SMTP reply body input inside `What::Mail` reader.
    MailReply,
    /// Recipient email input for Mail Forward / Resend inside `What::Mail` reader.
    MailForwardTo,
    /// Optional top note input for Mail Forward / Resend inside `What::Mail` reader.
    MailForwardNote,
    /// Inline Add AI Account label (`Work Claude`, `Personal Copilot`, etc.).
    AiLabel,
    /// Inline Add AI Account handle/email.
    AiHandle,
    /// Inline Add AI Account secret (API key or OAuth token, masked, stored in Credential Manager).
    AiSecret,
    /// Inline Add AI Account endpoint URL (for CustomUrl or custom provider).
    AiEndpoint,
    /// Live search input inside `What::Vault`.
    VaultSearch,
    /// Inline Vault account label (`Work Bitwarden`, `Personal Proton`).
    VaultLabel,
    /// Inline Vault account email / login identifier.
    VaultEmail,
    /// Inline Vault master password (masked, never persisted in plaintext).
    VaultPassword,
    /// Inline Bitwarden/Vaultwarden server URL (default `https://vault.bitwarden.com`).
    VaultServer,
    /// Inline Bitwarden 2FA code input.
    Vault2FA,
    /// Inline Bitwarden API key client_id.
    VaultApiClient,
    /// Inline Bitwarden API key client_secret (masked).
    VaultApiSecret,
    /// Custom preset name input inside `What::Voice`.
    VoicePresetName,
    /// Inline rename input for a taskbar app group inside `What::BarGroup`.
    BarGroupName,
    /// Live search input inside built-in Task Manager (`Name, :port, file`).
    TasksSearch,
    /// Inline annotation text input inside `What::ShotEditor`.
    EditorText,
}

/// Top-level screen inside the compact Coda Voice Mixer (`What::Voice`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub enum VoicePage {
    #[default]
    Mixer,
    Fx,
}

/// Swipeable slide inside `VoicePage::Mixer` (`Input` mic fader <-> `Outputs` A1/A2/B1/B2 buses).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub enum VoiceMixerSlide {
    #[default]
    Input,
    Outputs,
}
impl VoiceMixerSlide {
    #[allow(dead_code)]
    pub const ALL: [VoiceMixerSlide; 2] = [VoiceMixerSlide::Input, VoiceMixerSlide::Outputs];
}

/// Active mode inside the unified Calculator & Unit Converter panel (`What::Calc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub enum CalcMode {
    #[default]
    Calc,
    Convert,
}
impl CalcMode {
    #[allow(dead_code)]
    pub const ALL: [CalcMode; 2] = [CalcMode::Calc, CalcMode::Convert];
}

/// Active FX rack tab inside `VoicePage::Fx`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub enum VoiceTab {
    #[default]
    Dynamics,
    Tone,
    Effects,
}
impl VoiceTab {
    #[allow(dead_code)]
    pub const ALL: [VoiceTab; 3] = [VoiceTab::Dynamics, VoiceTab::Tone, VoiceTab::Effects];
}

/// Active cleanup depth filter inside `What::Disk`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub enum DiskMode {
    #[default]
    Quick,
    Deep,
}
impl DiskMode {
    #[allow(dead_code)]
    pub const ALL: [DiskMode; 2] = [DiskMode::Quick, DiskMode::Deep];
}

/// Lazy built-in Task Manager navigation tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TaskTab {
    #[default]
    Processes,
    Performance,
    Startup,
    Details,
    Services,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PerfKind {
    #[default]
    Cpu,
    Memory,
    Disk,
    Network,
    Gpu,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TaskSort {
    Name,
    Cpu,
    #[default]
    Memory,
    Disk,
    Gpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ServiceOp {
    Start,
    Stop,
    Restart,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TaskCtxTarget {
    Group { key: String, name: String, exe: String, pids: Vec<u32>, primary_pid: u32, efficiency: bool },
    Process { pid: u32, name: String, exe: String, efficiency: bool },
    Service { name: String, running: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskCtxMenu {
    pub x: f32,
    pub y: f32,
    pub target: TaskCtxTarget,
}

#[derive(Clone, Debug, Default)]
pub struct TaskMgrState {
    pub tab: TaskTab,
    pub perf_kind: PerfKind,
    pub sort: TaskSort,
    pub sort_asc: bool,
    pub expanded: std::collections::HashSet<String>,
    pub selected_group: Option<String>,
    pub selected_pid: Option<u32>,
    pub selected_service: Option<String>,
    pub simple_view: bool,
    pub always_on_top: bool,
    pub ctx_menu: Option<TaskCtxMenu>,
    pub snapshot: Option<os::taskmgr::TaskMgrSnapshot>,
}

/// Live runtime state of the Coda / VoxMix Voice Mixer (`What::Voice`).
/// `engine` is lazy-allocated ONLY when `cfg.voice.enabled == true` (0 threads & 0 buffers when OFF!).
#[derive(Default)]
pub struct VoiceState {
    pub engine: Option<os::voice::VoiceEngine>,
    pub devices: Vec<os::voice::AudioDevice>,
    pub routable_apps: Vec<os::voice::RoutableApp>,
    pub meters: os::voice::VoiceMeters,
    pub page: VoicePage,
    pub mixer_slide: VoiceMixerSlide,
    pub section: VoiceTab,
    pub creating_preset: bool,
    pub error: Option<String>,
}

/// Active tab inside the unified Connected Accounts hub (`What::Accounts`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub enum AccountsTab {
    #[default]
    Ai,
    Passwords,
    Mail,
}
impl AccountsTab {
    #[allow(dead_code)]
    pub const ALL: [AccountsTab; 3] = [AccountsTab::Ai, AccountsTab::Passwords, AccountsTab::Mail];
}

/// Inline GitHub Copilot OAuth Device Flow state while awaiting user authorization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceFlowState {
    pub account_id: String,
    pub label: String,
    pub user_code: String,
    pub verification_uri: String,
    pub device_code: String,
    pub interval_secs: u64,
    pub status_msg: String,
}

/// Draft state for the inline Add AI Account form inside `What::Ai` / `What::Accounts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiConnectDraft {
    pub provider: AiProvider,
    pub auth: AiAuthKind,
    pub error: Option<String>,
}

/// Live in-memory state of the native Bitwarden & Proton Pass Password Vault (`What::Vault`).
/// Decrypted items live strictly in RAM and are zeroized automatically on lock or idle timeout.
#[derive(Clone)]
pub struct VaultState {
    pub unlocked: bool,
    pub syncing: bool,
    /// `None` = All connected vault accounts; `Some(id)` = filter to one specific account.
    pub active_account: Option<String>,
    pub items: Vec<os::vault::VaultItem>,
    pub revealed_id: Option<String>,
    pub copied_hint: Option<(String, Instant)>,
    pub error: Option<String>,
    /// Set when Bitwarden returns `TwoFactorRequired(providers)`: `(account_id, providers)`.
    pub two_factor_account: Option<(String, Vec<u8>)>,
    pub last_activity: Instant,
    pub proton_cli_available: bool,
    /// Inline Connect/Add Vault account drawer state (`Some(provider)` when open).
    pub adding: Option<VaultProvider>,
    pub add_auth: VaultAuthKind,
    /// Account currently prompting for master password unlock (`Some(account_id)`).
    pub unlock_target: Option<String>,
}

impl Default for VaultState {
    fn default() -> Self {
        Self {
            unlocked: false,
            syncing: false,
            active_account: None,
            items: Vec::new(),
            revealed_id: None,
            copied_hint: None,
            error: None,
            two_factor_account: None,
            last_activity: Instant::now(),
            proton_cli_available: false,
            adding: None,
            add_auth: VaultAuthKind::BitwardenPassword,
            unlock_target: None,
        }
    }
}

impl VaultState {
    /// Filtered vault items respecting `active_account` and `query` (uses `os::vault::filter_items`).
    #[allow(dead_code)]
    pub fn visible_items(&self, query: &str) -> Vec<&os::vault::VaultItem> {
        let filtered = os::vault::filter_items(&self.items, query, None);
        match &self.active_account {
            Some(acct) => filtered.into_iter().filter(|it| it.account_id == *acct).collect(),
            None => filtered,
        }
    }
    /// Lock the vault immediately and zeroize all decrypted secrets in RAM.
    pub fn lock(&mut self) {
        os::vault::lock_and_zeroize(&mut self.items);
        self.unlocked = false;
        self.syncing = false;
        self.revealed_id = None;
        self.copied_hint = None;
        self.two_factor_account = None;
    }
}

/// Which half of the Home Timer / To-do row is currently elastically expanded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HomeFocus {
    #[default]
    None,
    Timer,
    Todo,
}

/// Resolved drop target while dragging an app tile inside Start menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartDrop {
    /// Insert/reorder the dragged app to top-level Start slot `idx`.
    Reorder(usize),
    /// Stack the dragged app onto top-level slot `idx` (creates a new group or adds to an existing group).
    StackOn(usize),
    /// Pull the dragged app out of its open group back onto the top-level Start grid.
    PullOutOfGroup(String),
}

/// Live drag-to-reorder / drag-to-stack state inside `What::Start`.
#[derive(Clone, Debug, PartialEq)]
pub struct StartDrag {
    pub app_id: String,
    /// Source group ID when dragging an app out of an open group (`None` = top-level grid).
    pub from_group: Option<String>,
    /// Pointer position in Start panel local DIPs.
    pub pos: (f32, f32),
    /// Current resolved drop target (`Reorder`, `StackOn`, or `PullOutOfGroup`).
    pub target: Option<StartDrop>,
}

#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
pub enum Slide {
    Volume,
    Brightness(isize),
    App(String),
    Seek,
    Tint,
    BarHeight,
    BarGap,
    IconSize,
    Magnify,
    // Coda Voice Mixer real-time sliders (0.0..=1.0 mapped to DSP range, lock-free live swap).
    VoiceInputGain,
    VoiceInputGainDb,
    VoiceMicPan,
    VoiceMonitorGain,
    VoiceRoutedAppGain,
    VoiceGateThresh,
    VoiceDenoise,
    VoiceDeesser,
    VoiceCompThresh,
    VoiceCompRatio,
    VoiceCompMakeup,
    VoiceEqLow,
    VoiceEqMid,
    VoiceEqHigh,
    VoiceToneWarmth,
    VoiceTonePresence,
    VoiceAirHarmonics,
    VoiceAirRangeKhz,
    VoiceAirMix,
    VoiceSubDepth,
    VoiceSubFreqHz,
    VoiceSubMix,
    VoicePingTimeMs,
    VoicePingFeedback,
    VoicePingMix,
    VoiceFxMix,
    VoicePitch,
    /// Inverted-T (`⊥`) Tone / Color 2D XY Pad (`x` -> `-1..1` Warm/Bright, `y` -> `0..1` Color/Presence).
    VoiceTonePad,
    // v0.9.1 upgraded Gate / AI Denoise / Fun FX sliders:
    VoiceGateHoldMs,
    VoiceGateReleaseMs,
    VoiceAiNoiseStrength,
    VoiceEarDestroyerAmt,
    VoiceAutotuneSpeed,
    VoiceRobotFreq,
    VoiceRobotMix,
    VoiceMegaphoneDrive,
    VoiceReverbSize,
    VoiceReverbMix,
    // v0.9.2 5 exaggerated chainable Fun FX sliders:
    VoiceBitcrushAmt,
    VoiceChopperRate,
    VoiceChopperDepth,
    VoiceChorusDepth,
    VoiceChorusMix,
    VoiceFlangerRate,
    VoiceFlangerDepth,
    VoiceAlienRate,
    VoiceAlienDepth,
}

/// Typed field identifier for `Act::VoiceFxBool`, `Act::VoiceFxFloat`, and `Act::VoiceFxU8`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum FxField {
    GateHoldMs,
    GateReleaseMs,
    AiNoiseStrength,
    CompAutoMakeup,
    EarDestroyer,
    EarDestroyerAmt,
    Autotune,
    AutotuneSpeed,
    AutotuneKey,
    AutotuneScale,
    PitchShift,
    PitchSemitones,
    Robot,
    RobotFreq,
    RobotMix,
    Megaphone,
    MegaphoneDrive,
    Reverb,
    ReverbSize,
    ReverbMix,
    Bitcrush,
    BitcrushAmt,
    Chopper,
    ChopperRate,
    ChopperDepth,
    Chorus,
    ChorusDepth,
    ChorusMix,
    Flanger,
    FlangerRate,
    FlangerDepth,
    AlienWah,
    AlienRate,
    AlienDepth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
}

/// A change to the settings.
pub type Change = Rc<dyn Fn(&mut Config)>;
/// A live DSP parameter edit inside the Coda Voice Mixer.
pub type VoiceDspChange = Rc<dyn Fn(&mut lumo_core::config::VoiceDspSettings)>;

/// Which programs of Claude tell its limits. Claude Code has to be connected; the app is read as well then.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)]
pub enum Claude {
    Off,
    App,
    Code,
}

/// What happens when something is clicked.
#[derive(Clone)]
#[allow(dead_code)]
pub enum Act {
    None,
    Open(What),
    Toggle(What),
    Close,
    App(String),
    Windows(String),
    Launch(String),
    Admin(String),
    /// Reveal an installed app's executable/package/Steam folder via `os::apps::open_location`.
    OpenAppLocation(String),
    NewWindow(String),
    Pin(String),
    Unpin(String),
    StartPin(String, bool),
    Uninstall(String),
    /// Open Smooth's on-demand Uninstaller sheet (`force = true` pre-enables Force Uninstall mode).
    OpenUninstall { id: String, force: bool },
    /// Toggle Force Uninstall mode inside `What::Uninstall`.
    UninstallToggleForce,
    /// Toggle Recycle Bin vs permanent delete for leftovers inside `What::Uninstall`.
    UninstallToggleRecycle,
    /// Toggle a scanned remnant checkbox by index inside `What::Uninstall`.
    UninstallToggleRemnant(usize),
    /// Execute the confirmed uninstall & remnant cleanup job inside `What::Uninstall`.
    UninstallRun,
    /// Close `What::Uninstall` and clear its state cleanly.
    UninstallClose,
    HideApp(String),
    ChooseIcon(String),
    ResetIcon(String),
    CloseApp(String),
    EndTask(String),
    EndProcess(u32),
    Window(isize),
    ShowDesktop,
    CloseWindow(isize),
    Media(os::media::Cmd),
    /// Toggle live synced LRC lyrics inside `What::Music`.
    ToggleLyrics,
    /// Seek active media playback to an exact timestamp in seconds (e.g. clicking a synced lyric line).
    SeekTo(f64),
    /// Cycle active live activity (`-1` previous, `+1` next) across calls, recordings, and SMTC sessions.
    ActivityCycle(i8),
    /// Select a specific live activity directly (Call, Recording, or SMTC media source by id).
    SelectActivity(ActivityPick),
    /// Focus or launch the currently playing media application (Brave Nightly, Spotify, VLC, etc.).
    OpenMediaApp,
    Timer(i64),
    Focus,
    /// Adjust running or default Timer duration by signed delta minutes (`+1`, `-1`, `+5`, etc.).
    TimerAdjust(i32),
    TimerPause,
    TimerStop,
    /// Cancel/clear a running, paused, or ringing timer immediately.
    TimerCancel,
    /// Reset timer back to the configured default focus duration and stop it.
    TimerReset,
    Tab(Tab),
    /// Toggle an inline drawer (Notifications / Stash) inside Home.
    HomeDrawer(Option<Tab>),
    /// Inline calculator key press ("0"-"9", ".", "+", "-", "*", "/", "%", "C", "B", "=", "COPY").
    Calc(String),
    /// Built-in Calculator panel key press (alias of `Calc` supporting "+/-", "()", "sqrt", etc.).
    CalcKey(String),
    /// Copy current Calculator result/expression to clipboard.
    CalcCopy,
    /// Select or flip a unit conversion preset (`0` = km↔mi, `1` = kg↔lb, `2` = °C↔°F).
    ConvertPreset(u8),
    /// Switch active category in `What::Convert`.
    ConvertCat(lumo_core::convert::Category),
    /// Select `from` (`true`) or `to` (`false`) unit in `What::Convert`.
    ConvertUnit { from: bool, unit: lumo_core::convert::Unit },
    /// Swap `convert_from` and `convert_to` in `What::Convert`.
    ConvertSwap,
    /// Set numeric input directly in `What::Convert`.
    ConvertInput(String),
    /// Copy the current unit conversion output to the clipboard.
    ConvertCopy,
    /// Refresh safe storage cleanup summary (`What::Disk`).
    DiskRefresh,
    /// Toggle a cleanup category checkbox (`What::Disk`).
    DiskToggle(os::disk::CleanupKind),
    /// Execute safe cleanup on all selected categories (`What::Disk`).
    DiskClean,
    /// Adjust brightness by a signed delta (`-0.05..+0.05`) and trigger the Brightness OSD.
    BrightnessStep(f32),
    /// Scroll the Settings tab strip by delta DIPs.
    SettingsTabScroll(f32),
    /// Switch Quick Settings paginated 4×3 tile grid page (`0` or `1`).
    QuickPage(u8),
    /// Select a Spotlight Search result by index in the 2-column Start search split.
    SearchSelect(usize),
    /// Switch Start menu app grid page (`0..N`, supports horizontal touchpad swipe).
    StartPage(usize),
    /// Commit a Start menu drag-to-reorder / drag-to-stack / pull-out-of-group drop.
    StartDropApp {
        app_id: String,
        from_group: Option<String>,
        target: StartDrop,
    },
    /// Open the Coverflow window switcher directly from the bar.
    OpenSwitcher,
    /// Create a new quick note in `What::Notes`.
    NoteNew,
    /// Select a saved quick note for editing.
    NoteSelect(u64),
    /// Delete a saved quick note.
    NoteRemove(u64),
    /// Copy a saved quick note to the clipboard.
    NoteCopy(u64),
    /// Step through the 6 visual panel looks in Quick::Look (-1 or +1).
    LookStep(i32),
    /// Toggle real system microphone mute during a live call/party.
    ToggleMicMute,
    /// Toggle mute/deafen on the active call's audio output session.
    ToggleCallMute,
    /// Switch default input (`Speak into`) microphone device.
    InputDevice(String),
    /// Bring the active call/party/recording app window to the foreground.
    CallOpenApp,
    /// Hang up or leave the active call/party cleanly.
    CallHangUp,
    /// Stop the active screen recording cleanly.
    StopRecording,
    /// Hide the live call/recording pill for this session (or end a preview).
    CallDismiss,
    /// Trigger a live sample bouncy notification banner from Settings.
    PreviewToast,
    /// Trigger a live Xbox-style party banner + live call pill preview from Settings.
    PreviewCall,
    /// Trigger a live screen recording pill preview from Settings.
    PreviewRecording,
    /// Advance immediately to the next queued notification on the same toast card.
    ToastNext,
    /// Copy a screenshot from the toast/mini-pill to the clipboard.
    ShotCopy(u64),
    /// Reveal a saved screenshot in Explorer.
    ShotSave(u64),
    /// Open a saved screenshot image directly (e.g. clicking a screenshot notification).
    OpenShot(u64),
    /// Toggle between clean pinned grid and full All Apps directory inside Start.
    ToggleStartAllApps,
    /// Toggle `"Edit apps"` organization mode in Start (create/rename groups, reorder pins).
    ToggleStartEdit,
    /// Open (`Some(id)`) or close (`None`) a Start menu app group/folder.
    GroupOpen(Option<String>),
    /// Delete a Start menu app group/folder by ID.
    GroupDelete(String),
    /// Ungroup all apps in a Start menu folder back onto the top-level grid and remove the folder.
    GroupUngroup(String),
    /// Open a Start menu group and immediately focus its rename input (`Field::GroupName`).
    GroupRename(String),
    /// Add or remove an app ID in a Start menu app group `(group_id, app_id)`.
    GroupToggleApp(String, String),
    /// Remove an app from a Start menu group (auto-dissolving groups that drop to <= 1 item).
    GroupRemoveApp(String, String),
    /// Move a Start pinned item left (`-1`) or right (`+1`) in Edit mode.
    StartPinMove(usize, isize),
    /// Set elastic focus split on Home's Timer / To-do cards.
    HomeFocus(HomeFocus),
    /// Toggle horizontal expansion of quick focus timer presets inside Home.
    ToggleTimerPresets,
    /// Choose a focus timer preset (in minutes) and collapse the preset strip.
    TimerPreset(i64),
    /// Toggle Windows Battery Saver (`Quick::Power`).
    ToggleBatterySaver,
    /// Toggle Windows Night Light (`Quick::Power`).
    ToggleNightLight,
    /// Open Windows Power & Battery settings (`ms-settings:powersleep`).
    OpenPowerSettings,
    /// Toggle a Windows Startup App (`StartupApproved` binary entry) by stable `StartupApp.id`.
    ToggleStartup(String),
    /// Open Windows Startup Apps settings (`ms-settings:startupapps`).
    OpenStartupSettings,
    /// Open Windows Task Manager.
    OpenTaskManager,
    /// Launch & tile a configured Space by index (`0..9`, also bound to `Win+Alt+1..9`).
    SpaceRun(usize),
    /// End the currently active Space (restoring Do Not Disturb if enabled by the Space).
    SpaceEnd,
    /// Open `What::EditSpace` for an existing Space by index in `cfg.spaces.items`.
    SpaceEdit(usize),
    /// Open `What::EditSpace` with a fresh empty Space draft.
    SpaceNew,
    /// Snapshot currently open user apps on screen into `What::EditSpace` (`"Keep what's open"`).
    SpaceKeepOpen,
    /// Add a built-in starter template from `Space::templates()` by index.
    SpaceAddTemplate(usize),
    /// Pick preset icon on `st.space_draft`.
    SpaceDraftIcon(SpaceIcon),
    /// Pick window tiling layout on `st.space_draft`.
    SpaceDraftLayout(SpaceLayout),
    /// Click an app slot in the `EditSpace` monitor preview to swap it with the next app.
    SpaceDraftSwap(usize),
    /// Toggle an app ID or URL into/out of `st.space_draft.apps`.
    SpaceDraftToggleApp(String),
    /// Remove an app by index from `st.space_draft.apps`.
    SpaceDraftRemoveApp(usize),
    /// Toggle `dnd` on `st.space_draft`.
    SpaceDraftDnd,
    /// Toggle `all_at_once` on `st.space_draft`.
    SpaceDraftAllAtOnce,
    /// Toggle `keep_open` on `st.space_draft` (`false` minimizes unrelated windows when launched).
    SpaceDraftKeepOpen,
    /// Move an app inside `st.space_draft.apps` by `delta` (`-1` or `+1`).
    SpaceDraftMoveApp(usize, isize),
    /// Persist `st.space_draft` into `cfg.spaces.items` and return to `What::Spaces`.
    SpaceDraftSave,
    /// Delete the Space currently open in `st.space_draft` and return to `What::Spaces`.
    SpaceDraftDelete,
    /// Select a saved Space row in `What::Spaces` (for quick inspect/run/edit/delete).
    SpaceSelect(usize),
    /// Delete a saved Space directly by index in `cfg.spaces.items`.
    SpaceDeleteIdx(usize),
    /// Delete a saved Space directly by ID.
    SpaceDelete(String),
    /// Toggle today's completion for a Habit by ID.
    HabitToggle(u64),
    /// Delete a Habit by ID.
    HabitDelete(u64),
    /// Add a new Habit by name.
    HabitAdd(String),
    /// Forward a native tray context menu click explicitly when requested from Smooth's tray menu.
    TrayNativeMenu(usize),
    /// Refresh the Windows desktop icons (`SHELLDLL_DefView`).
    DesktopRefresh,
    /// Create a new folder on the user's Desktop.
    DesktopNewFolder,
    /// Open Windows Terminal (or PowerShell fallback) in the Desktop folder.
    DesktopOpenTerminal,
    /// Toggle visibility of Windows desktop icons.
    DesktopToggleIcons,
    /// Gracefully quit a tray/background app by index in `st.tray`.
    TrayQuit(usize),
    /// Force-quit a tray/background app by index in `st.tray`.
    TrayForceQuit(usize),
    /// Close an executable shown in the Memory usage list (`os::stats::close_exe`).
    CloseExe(String),
    /// Tile open windows cleanly on the current monitor.
    TileWindows,
    /// Connect and verify an IMAP mailbox (password stored strictly in Windows Credential Manager).
    MailConnect,
    /// Refresh all connected IMAP mailboxes.
    MailRefresh,
    /// Switch Mail inbox filter (`true` = Unread only, `false` = All).
    MailFilter(bool),
    /// Open a Mail message by UID (fetches full rich body and marks read asynchronously).
    MailOpen(u32),
    /// Open Smooth Mail directly to `(account_email, uid)` (e.g. from a Mail notification click).
    MailOpenAccount(String, u32),
    /// Launch the detected provider's App Password / IMAP setup URL in the default browser.
    MailOpenSetup,
    /// Lazily fetch a remote email image URL for message `uid`.
    MailLoadImage(u32, String),
    /// Toggle read/unread status of a Mail message by UID.
    MailMarkUnread(u32, bool),
    /// Return from Mail message reader back to the inbox list.
    MailBack,
    /// Enter (`true`) or leave (`false`) the Mail account setup screen.
    MailSetup(bool),
    /// Select a Mail provider preset during setup.
    MailProvider(os::mail::Provider),
    /// Toggle custom IMAP host/port inputs during setup.
    MailToggleCustom,
    /// Remove a connected Mail account and delete its password from Windows Credential Manager.
    MailRemove(String),
    /// Switch active IMAP Mail folder (`Inbox`, `Starred`, `Sent`, `Archive`, `Trash`).
    MailFolder(os::mail::MailFolder),
    /// Delete a single Mail message by UID (moves to Trash, or expunges when already in Trash).
    MailDelete(u32),
    /// Delete all currently selected Mail messages (`st.mail.selected`).
    MailDeleteSelected,
    /// Toggle Star / Favorite (`\Flagged`) on a Mail message by UID.
    MailStar(u32),
    /// Mark all unread messages in the active Mail folder as read.
    MailMarkAllRead,
    /// Toggle Mail multi-select checkbox mode (`st.mail.selecting`).
    MailToggleSelectMode,
    /// Toggle selection of a single message UID in Mail multi-select mode.
    MailToggleSelect(u32),
    /// Select all visible messages in the active Mail folder (or deselect all if already selected).
    MailSelectAll,
    /// Mark all currently selected Mail messages as read.
    MailMarkSelectedRead,
    /// Toggle inline quick-reply box inside the Mail message reader.
    MailReplyToggle,
    /// Send the quick SMTP reply (`Field::MailReply`) for the currently open Mail message.
    MailReplySend,
    /// Toggle inline Forward / Resend drawer inside the Mail message reader.
    MailForwardToggle,
    /// Send the forwarded Mail message (`Field::MailForwardTo` + optional `Field::MailForwardNote`).
    MailForwardSend,
    /// One-click RFC 8058 / `mailto:` / browser Unsubscribe for Mail message `uid`.
    MailUnsubscribe(u32),
    /// Filter Mail inbox by specific account email (`None` = Unified Inbox across all accounts).
    MailSelectAccount(Option<String>),
    /// Open inline Add Mail Account flow inside Mail or Accounts hub.
    MailAddAccount,
    /// Remove a connected Mail account by email or account id.
    MailRemoveAccount(String),
    /// Open or toggle the dedicated AI Hub (`What::Ai`).
    OpenAi,
    /// Open the unified Connected Accounts hub on a specific tab (`Ai`, `Passwords`, `Mail`).
    OpenAccounts(AccountsTab),
    /// Begin inline Add AI Account flow for `provider`.
    AiConnectStart(AiProvider),
    /// Cancel inline Add AI Account flow.
    AiConnectCancel,
    /// Select authentication mode inside the Add AI Account form.
    AiConnectAuth(AiAuthKind),
    /// Save the drafted AI account into `cfg.ai.connections` + Credential Manager & refresh immediately.
    AiConnectSubmit,
    /// Launch 1-click GitHub Copilot OAuth Device Flow (`user_code` + browser verification).
    AiConnectCopilotDevice,
    /// Cancel active GitHub Copilot Device Flow polling.
    AiCancelDeviceFlow,
    /// Toggle `enabled` on connected AI account `id`.
    AiToggleAccount(String),
    /// Remove connected AI account `id` (deletes Credential Manager token too).
    AiRemoveAccount(String),
    /// Trigger an immediate background poll across all connected AI accounts.
    AiRefreshNow,
    /// Toggle the dedicated animated AI Island (`cfg.ai.show_island`).
    ToggleAiIsland,
    /// Open or toggle the native Bitwarden & Proton Pass Password Vault (`What::Vault`).
    OpenVault,
    /// Filter Vault items by connected account ID (`None` = All accounts).
    VaultSelectAccount(Option<String>),
    /// Begin inline Add Vault Account flow (`Bitwarden` or `ProtonPass`).
    VaultAddStart(VaultProvider),
    /// Cancel inline Add/Unlock Vault form.
    VaultAddCancel,
    /// Select Vault auth mode (`BitwardenPassword`, `BitwardenApiKey`, `ProtonPassCli`, `ProtonEncryptedImport`).
    VaultAddAuth(VaultAuthKind),
    /// Prompt unlock for an existing locked Bitwarden account `id` (or unlock immediately with entered master password).
    VaultUnlockBitwarden(String),
    /// Connect & sync a new Bitwarden / Vaultwarden account from the inline form.
    VaultConnectBitwarden,
    /// Submit 2FA verification code for Bitwarden account `id`.
    VaultSubmit2FA(String),
    /// Connect & sync Proton Pass via official `pass-cli`.
    VaultConnectProtonCli,
    /// Open official guided `pass-cli login` terminal so Proton handles SRP/2FA/Passkeys cleanly.
    VaultLaunchProtonLogin,
    /// Open native file picker to import a Proton Pass JSON export (encrypted at rest with Windows DPAPI).
    VaultImportProtonJson,
    /// Sync all unlocked / CLI / DPAPI vault accounts now.
    VaultSyncAll,
    /// Lock the vault immediately and zeroize all decrypted passwords in RAM.
    VaultLock,
    /// Remove a connected vault account by `id` (deletes Credential Manager secret + DPAPI file).
    VaultRemoveAccount(String),
    /// Copy vault item username cleanly.
    VaultCopyUser(String),
    /// Copy vault item password via `copy_secret_to_clipboard` (excluded from clipboard history + auto-wiped).
    VaultCopyPassword(String),
    /// Compute live RFC 6238 TOTP code and copy via `copy_secret_to_clipboard`.
    VaultCopyTotp(String),
    /// Toggle password visibility for vault item `id`.
    VaultToggleReveal(String),
    /// Open vault item's primary URI in the default browser.
    VaultOpenUri(String),
    /// Mute future toast popups from an app.
    MuteNotify(String),
    /// Copy it and put it where the user was writing.
    Paste(u64),
    StashCopy(u64),
    StashPin(u64),
    StashDelete(u64),
    StashClear,
    /// Toggle multi-select checkbox mode inside `What::Clips`.
    ClipsToggleSelectMode,
    /// Toggle selection of clipboard item `id` in `What::Clips`.
    ClipsToggleSelect(u64),
    /// Select all visible items in `What::Clips` (or clear selection if all are selected).
    ClipsSelectAll,
    /// Delete all checked items in `What::Clips` with staggered vanish animation.
    ClipsDeleteSelected,
    /// Delete a single clipboard item in `What::Clips` with vanish animation.
    ClipsDelete(u64),
    /// Open or toggle the Drag-and-Drop File Shelf (`What::Shelf`).
    OpenShelf,
    /// Start native Windows OLE drag-out for one Shelf item (`id`).
    ShelfDragItem(u64),
    /// Start native Windows OLE drag-out for all items currently on the File Shelf.
    ShelfDragAll,
    /// Copy a Shelf item's path or URL to the clipboard.
    ShelfCopy(u64),
    /// Open a Shelf file/folder/URL with Windows' default handler.
    ShelfOpen(u64),
    /// Remove a single item from the File Shelf (arms 4.5s `UndoToast`).
    ShelfRemove(u64),
    /// Clear all items from the File Shelf (arms 4.5s `UndoToast`).
    ShelfClear,
    /// Convert a Shelf image item (`id`) to PNG, JPG, or WebP via native Windows WIC.
    ShelfConvertImage(u64, os::shelf_ops::ImageFormat),
    /// Resize & compress a Shelf image item (`id`, max 1920px, quality 0.82) via native Windows WIC.
    ShelfCompressImage(u64),
    /// Strip all EXIF/GPS/camera metadata from a Shelf image item (`id`).
    ShelfStripExif(u64),
    /// Dismiss the morphed `What::DropPreview` square cleanly back into the main island pill.
    DropPreviewDismiss,
    /// Launch native Lumo capture overlay (`Region`, `Window`, `Full`, `Record`).
    StartCapture(CaptureMode),
    /// Pause or resume Lumo's active native screen recording.
    ToggleRecordPause,
    /// Select active annotation tool inside `What::ShotEditor`.
    EditorTool(AnnotationTool),
    /// Select active ARGB annotation color inside `What::ShotEditor`.
    EditorColor(u32),
    /// Select stroke thickness inside `What::ShotEditor`.
    EditorThickness(f32),
    EditorUndo,
    EditorRedo,
    EditorClear,
    EditorCopy,
    EditorSave,
    EditorToShelf,
    EditorCommitText,
    /// Compress all file items currently on the File Shelf into one `.zip` archive added right back to the Shelf.
    ShelfZipAll,
    /// Open a completed/active transfer file (or Downloads folder if still in progress).
    TransferOpen(String),
    /// Reveal a transfer file in Windows Explorer.
    TransferReveal(String),
    /// Dismiss the live/completed transfer pill notification immediately.
    TransferDismiss,
    /// Set Caffeine (Keep Awake): `None` = Off, `Some(0)` = Until closed, `Some(mins)` = timed minutes.
    CaffeineSet(Option<u32>),
    /// Re-scan connected removable USB drives off the UI thread.
    UsbRefresh,
    /// Safely lock, dismount, and eject removable drive `letter` (or inspect locking apps via Restart Manager).
    UsbEject(char),
    /// Open native Windows SaveFileDialog and export a privacy-sanitized `.lumo` setup bundle.
    BundleExport,
    /// Open native Windows OpenFileDialog and import a `.lumo` setup bundle (preserving connected accounts).
    BundleImport,
    /// Restore the items captured in the active 4.5s `UndoToast` (`Ctrl+Z` or Undo pill button).
    UndoDelete,
    /// Dismiss the active `UndoToast` immediately without restoring.
    UndoDismiss,
    Sort(Sort),
    /// Draw on a picture.
    Edit(String),
    TodoDone(usize),
    TodoDelete(usize),
    NoteOpen(u32),
    /// Expand or collapse a stacked notification group by group key (`aumid` / `app` lowercase).
    ToggleNoteGroup(String),
    /// Dismiss an entire stacked notification group in one click (`aumid` / `app` lowercase).
    NoteDismissGroup(String),
    /// Show a thread of T3 Code.
    Agent(String),
    NoteDismiss(u32),
    NotesClear,
    CopyCode,
    Day(Date),
    /// Smoothly select a day on the Home 7-day calendar strip (synced with `st.day` and `st.selected_day`).
    SelectDay(Date),
    Month,
    EventDelete(usize),
    Field(Field),
    Submit(Field),
    Slide(Slide),
    Result(usize),
    Session(Session),
    Wifi(bool),
    RefreshWifi,
    Bluetooth(bool),
    Connect(String, bool),
    Disconnect,
    Output(String),
    Mixer,
    Mute,
    MuteApp(String, bool),
    Mode(os::power::Mode),
    Plan(u128),
    Tray(usize),
    TrayMenu(usize),
    Wallpaper(String),
    ScreenDay(i64),
    Url(String),
    Reveal(String),
    Copy(String),
    Town(Town),
    /// Fetch or auto-detect current weather immediately (`os::weather::fetch_or_detect`).
    RefreshWeather,
    Set(Change),
    /// Select which part of the UI the Theme Studio edits (Everywhere, Bar, Start, Quick, Home, Alerts, Settings).
    ThemeTarget(ThemePart),
    /// Apply a curated `ColorTheme` either everywhere or to one specific UI part.
    SetTheme(ThemePart, ColorTheme),
    /// Apply a flagship `ColorTheme` uniformly across the ENTIRE app (clears conflicting custom accent & per-part overrides).
    SetThemeGlobal(ColorTheme),
    /// Clear a per-part theme override so it inherits the global theme again.
    ResetPartTheme(ThemePart),
    /// Switch the expanded Music player layout (`Settings -> Music`).
    SetMusicStyle(MusicStyle),
    /// Select which panel is highlighted inside `Settings -> Panels` (`"settings"`, `"wifi"`, `"day"`, etc.).
    SelectSettingsPanel(String),
    /// Set a per-panel visual style override (`Settings -> Panels`).
    SetPanelStyle(String, PanelStyle),
    /// Select a curated flagship studio wallpaper scene (`WallpaperPreset::System` restores Windows' wallpaper).
    WallSelect(lumo_core::config::WallpaperPreset),
    /// Toggle Lumo's 60Hz DirectComposition GPU live wallpaper mode on/off.
    WallToggleLive,
    /// Set live GPU wallpaper motion speed multiplier (`0.4..=2.0`).
    WallSetSpeed(f32),
    /// Toggle auto-pausing the GPU live wallpaper at 0% CPU/GPU whenever a window/game covers the desktop.
    WallTogglePauseCovered,
    Autostart(bool),
    Claude(Claude),
    /// Ask for a new version now.
    LookForUpdate,
    Update,
    /// Permanently dismiss the center-bar update prompt for the currently offered version.
    UpdateDismiss,
    /// Open the post-update "What's New" changelog on the center island.
    ChangelogOpen,
    /// Close and permanently mark the current version's "What's New" changelog as seen.
    ChangelogDismiss,
    /// Navigate back inside the same owning island (`st.panel_back` stack) or close if empty.
    PanelBack,
    /// Open File Shelf and start Phone Drop (Android ↔ PC Wi-Fi AirDrop) if not already running.
    OpenDrop,
    /// Toggle the local Wi-Fi Phone Drop server on/off inside `What::Shelf`.
    DropToggle,
    /// Copy the active Phone Drop URL to the clipboard.
    DropCopyUrl,
    /// Open `%USERPROFILE%\Downloads\Lumo Drop` in Explorer.
    DropOpenFolder,
    /// Toggle background 0%-CPU listening for paired phones when the QR card is closed.
    DropToggleAlwaysReady,
    /// Revoke and remove a paired phone by ID.
    DropUnpair(String),
    /// Open the native Coda Voice Mixer (`What::Voice`) in-place on the current island (or Pill/Activity).
    OpenVoice,
    /// Start or stop the lazy-allocated Coda Voice Mixer audio engine.
    VoiceTogglePower,
    /// Master enable/bypass toggle for all Voice FX & DSP processing without stopping the mic engine.
    VoiceToggleFxMaster,
    /// Toggle `•••` options drawer inside `What::Weather`.
    WeatherMenuToggle,
    /// Toggle `°C` / `°F` units directly from `What::Weather`.
    WeatherToggleUnits,
    /// Built-in Task Manager actions.
    TasksOpenTab(TaskTab),
    TasksSelectPerf(PerfKind),
    TasksSortBy(TaskSort),
    TasksToggleGroup(String),
    TasksSelectGroup(String),
    TasksSelectPid(u32),
    TasksSelectService(String),
    TasksToggleSimple,
    TasksToggleOnTop,
    TasksRunAsAdmin,
    TasksEndSelected,
    TasksEndPid(u32),
    TasksEndTree(Vec<u32>),
    TasksToggleEfficiency(u32),
    TasksCyclePriority(u32),
    TasksOpenLocation(String),
    TasksSearchOnline(String),
    TasksCopyPath(String),
    TasksServiceAction(String, ServiceOp),
    TasksCtxMenu(Option<TaskCtxMenu>),
    /// Switch active Voice Mixer preset (loads DSP settings & pushes lock-free live update).
    VoiceSelectPreset(String),
    /// Open inline custom preset name input in `What::Voice`.
    VoiceSavePresetStart,
    /// Save current live DSP settings as a named custom preset (`Field::VoicePresetName`).
    VoiceSavePresetSubmit,
    /// Cancel inline custom preset creation.
    VoiceSavePresetCancel,
    /// Delete ANY Voice Mixer preset by ID (as long as at least 1 preset remains).
    VoiceDeletePreset(String),
    /// Restore any missing curated starter presets without deleting custom presets.
    VoiceRestoreDefaultPresets,
    /// Switch between main Coda Mixer (`VoicePage::Mixer`) and FX Rack (`VoicePage::Fx`).
    VoiceSetPage(VoicePage),
    /// Switch horizontal mixer slide (`Input` mic fader <-> `Outputs` A1/A2/B1/B2 routing).
    VoiceSetMixerSlide(VoiceMixerSlide),
    /// Switch Voice Mixer FX Rack tab (`Dynamics`, `Tone`, `Effects`).
    VoiceSetTab(VoiceTab),
    /// Apply a live DSP tweak to `cfg.voice.dsp`, push lock-free `engine.update_from_core`, and debounce-save.
    VoiceSetDsp(VoiceDspChange),
    /// Set Inverted-T (`⊥`) Tone / Color XY Pad (`tone_x: -1..1`, `tone_y: 0..1`) with live DSP push.
    VoiceTonePad(f32, f32),
    /// Reset Inverted-T Tone / Color XY Pad back to `(0.0, 0.0)`.
    VoiceTonePadReset,
    /// Toggle Push-to-Talk (PTT) on/off.
    VoicePttToggle,
    /// Enter key/mouse capture mode to bind the Push-to-Talk hold key (`Esc` cancels).
    VoicePttCaptureStart,
    /// Set Push-to-Talk clickless release tail in ms (`20..=1500`).
    VoicePttReleaseMs(u32),
    /// Toggle a boolean Voice Mixer DSP/Fun-FX parameter (`comp_auto_makeup`, `ear_destroyer`, `autotune`, etc.).
    VoiceFxBool(FxField, bool),
    /// Set a float Voice Mixer DSP/Fun-FX parameter (`gate_hold_ms`, `ai_noise_strength`, `ear_destroyer_amt`, etc.).
    VoiceFxFloat(FxField, f32),
    /// Set a discrete `u8` Voice Mixer Fun-FX parameter (`autotune_key: 0..=11`, `autotune_scale: 0..=2`).
    VoiceFxU8(FxField, u8),
    /// Toggle mic bus send (`0=A1, 1=A2, 2=B1, 3=B2`).
    VoiceToggleBus(u8),
    /// Toggle mic channel mute.
    VoiceToggleMicMute,
    /// Toggle mic mono sum.
    VoiceToggleMicMono,
    /// Toggle routed app send bus (`0=A1, 1=B1`).
    VoiceToggleAppBus(u8),
    /// Select output device endpoint for bus (`0=A1, 1=A2, 2=B1, 3=B2`).
    VoiceSelectOutput { bus: u8, id: String },
    /// Toggle live sidetone monitor (A1 bus alias).
    VoiceToggleMonitor,
    /// Set monitor sidetone gain (`0.0..=2.0`).
    VoiceSetMonitorGain(f32),
    /// Set mic input gain (`0.0..=2.0` linear, mapped to dB).
    VoiceSetInputGain(f32),
    /// Select WASAPI capture (microphone) endpoint ID.
    VoiceSelectInput(String),
    /// Select virtual output endpoint ID (B1 alias).
    VoiceSelectVirtualOut(String),
    /// Select monitor output endpoint ID (A1 alias).
    VoiceSelectMonitorOut(String),
    /// Select (or clear) the single running app routed into the virtual output.
    VoiceSelectRoutedApp(Option<String>),
    /// Set single-app routed audio mix gain (`0.0..=1.5`).
    VoiceSetRoutedAppGain(f32),
    /// Re-enumerate WASAPI capture/render/virtual devices & active audio apps off the UI thread.
    VoiceRefreshDevices,
    /// Open VB-Cable / Virtual Audio Cable setup page when no virtual output is installed.
    VoiceInstallVirtualCable,
    /// Switch Storage Disk Cleanup depth filter (`Quick` vs `Deep`).
    DiskSetMode(DiskMode),
    /// Toggle one granular Disk Cleanup target ID inside `What::Disk`.
    DiskToggleTarget(String),
    /// Select or deselect all Disk Cleanup targets inside `What::Disk`.
    DiskSelectAll(bool),
    /// Clean all selected Disk Cleanup targets with live progress feedback.
    DiskCleanSelected,
    /// Re-scan `C:\` storage breakdown & cleanup targets off the UI thread.
    DiskRescan,
    /// Enter live global shortcut capture mode for `cmd` (sets `keys::CAPTURING`).
    ShortcutStartCapture(ShortcutCmd),
    /// Cancel active global shortcut capture mode.
    ShortcutCancelCapture,
    /// Clear / unbind a customizable global shortcut (`vk = 0`).
    ShortcutClear(ShortcutCmd),
    /// Reset all customizable 2-key global shortcuts back to `Ctrl+F5..F12` defaults.
    ShortcutResetAll,
    /// Open or toggle a taskbar app group (`Popup` card or `Inline` expansion per `cfg.bar.group_open`).
    BarGroupOpen(String),
    /// Enter (`Some(gid)`) or leave (`None`) `"Pick what goes in"` app-picker mode for a taskbar group.
    BarGroupEdit(Option<String>),
    /// Add or remove an app inside a taskbar app group `(group_id, app_id)`.
    BarGroupToggleApp(String, String),
    /// Ungroup a taskbar app group back into individual icons.
    BarGroupUngroup(String),
    /// Create or join a taskbar app group from `(dragged_app_id, target_app_or_group_id)`.
    BarGroupCreate(String, String),
    /// Rename a taskbar app group `(group_id, name)`.
    BarGroupRename(String, String),
    /// Place an individual bar island on the Top or Bottom screen edge (`cfg.bar.island_edges`).
    SetIslandEdge(Island, FloatEdge),
    /// Toggle pin state on a persistent clipboard item and flush `clipboard.json` immediately.
    ClipTogglePin(u64),
    /// Hide or unhide a background tray app key inside `cfg.bar.hidden_tray`.
    TrayToggleHide(String),
    /// Reveal all hidden background tray apps (`cfg.bar.hidden_tray.clear()`).
    TrayShowAllHidden,
    /// Open the executable folder of a background tray app (`tray::open_tray_app_location`).
    TrayOpenLocation(usize),
    /// Switch unified `What::Calc` between Calculator and Unit Converter tabs.
    CalcSetMode(CalcMode),
    /// Apply a custom animated cursor theme (or restore `CursorStyle::System`).
    SetCursorStyle(CursorStyle),
    /// Toggle the `"Cursor problem"` DWM/visibility fix on `cfg.cursors.cursor_problem`.
    ToggleCursorProblem,
    ColorPicker,
    Quit,
    RestartExplorer,
}

#[derive(Clone, Debug, PartialEq)]
pub enum IconRef {
    Glyph(char),
    App(String),
    File(String),
    /// Decoded inline `cid:` or lazily fetched remote image inside an open Mail message.
    MailImage(String),
    /// Lazily rendered procedural wallpaper preview thumbnail (`"horizon"`, `"dunes"`, etc.).
    #[allow(dead_code)]
    WallPreset(String),
}

#[derive(Clone)]
pub struct Hit {
    pub title: String,
    pub sub: String,
    pub icon: IconRef,
    pub act: Act,
    pub kind: &'static str,
    /// Further things to do: glyph, name, action.
    pub more: Vec<(char, &'static str, Act)>,
    pub score: i32,
}

#[derive(Clone, Debug)]
pub struct Timer {
    pub total: i64,
    pub ends: Instant,
    pub paused: Option<Duration>,
    pub focus: bool,
}
impl Timer {
    pub fn left(&self) -> Duration {
        self.paused.unwrap_or_else(|| self.ends.saturating_duration_since(Instant::now()))
    }
}

/// A notification or screenshot toast card shown for a few seconds.
#[derive(Clone, Debug)]
pub struct Toast {
    /// Monotonic sequence number so every incoming notification triggers a fresh bounce swap and
    /// countdown reset even when two messages share the same sender, second, or `id == 0`.
    pub seq: u64,
    pub note: os::notify::Note,
    pub duration: Duration,
    pub shown_at: Instant,
    pub until: Instant,
    /// Remaining duration frozen while the pointer hovers over the toast.
    pub paused_left: Option<Duration>,
    /// Where a click leads.
    pub to: To,
    /// Non-`None` when this toast carries a freshly captured screenshot (routed to `alerts.anchor`).
    pub shot_id: Option<u64>,
}
impl Toast {
    pub fn new(note: os::notify::Note, duration: Duration, to: To) -> Self {
        let now = Instant::now();
        Self { seq: NEXT_TOAST_SEQ.fetch_add(1, Relaxed), note, duration, shown_at: now, until: now + duration, paused_left: None, to, shot_id: None }
    }
    pub fn shot(id: u64, note: os::notify::Note, duration: Duration) -> Self {
        let now = Instant::now();
        Self { seq: NEXT_TOAST_SEQ.fetch_add(1, Relaxed), note, duration, shown_at: now, until: now + duration, paused_left: None, to: To::Sender, shot_id: Some(id) }
    }
    pub fn is_paused(&self) -> bool {
        self.paused_left.is_some()
    }
    /// Pause expiration while the user is reading or interacting with the toast.
    pub fn pause(&mut self, now: Instant) -> bool {
        if self.paused_left.is_some() {
            return false;
        }
        self.paused_left = Some(self.until.saturating_duration_since(now));
        true
    }
    /// Resume expiration from where it was paused.
    pub fn resume(&mut self, now: Instant) -> bool {
        let Some(left) = self.paused_left.take() else { return false };
        self.until = now + left;
        true
    }
    pub fn active(&self, now: Instant) -> bool {
        self.paused_left.is_some() || self.until > now
    }
    /// Remaining fraction in `0.0..=1.0` and remaining duration.
    pub fn remaining(&self, now: Instant) -> (f32, Duration) {
        let left = self.paused_left.unwrap_or_else(|| self.until.saturating_duration_since(now));
        let total = self.duration.as_secs_f32().max(0.001);
        ((left.as_secs_f32() / total).clamp(0.0, 1.0), left)
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum To {
    /// Whoever sent it.
    Sender,
    /// A thread of T3 Code.
    Thread(String),
    Update,
}

/// What is known about new versions.
#[derive(Clone, Debug, Default)]
pub struct Update {
    /// The newest one, which may be the one that is running.
    pub release: Option<Release>,
    pub stage: Stage,
    /// When GitHub answered last, in local time.
    pub looked: Option<i64>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Rest,
    Looking,
    Fetching(f32),
    /// In place; this copy is about to end.
    Ready,
    Failed(String),
}
impl Update {
    /// A version newer than this one.
    pub fn newer(&self) -> Option<&Release> {
        self.release.as_ref().filter(|r| r.version > Version::own())
    }
    pub fn busy(&self) -> bool {
        matches!(self.stage, Stage::Fetching(_) | Stage::Ready)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub digits: String,
    pub from: String,
    pub copied: bool,
    /// When Copy was pressed, for holding the green wave before collapsing into the compact pill.
    pub copied_at: Option<Instant>,
    /// True after the green copy wave finishes: shows compact green-check pill.
    pub compact: bool,
    pub until: Instant,
}

/// A screenshot the pill has on offer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub id: u64,
    pub until: Instant,
    /// Its picture is still on the way there.
    pub away: bool,
}

/// An active voice/video call, gaming party, or screen recording session.
#[derive(Clone, Debug)]
pub struct LiveCall {
    pub info: lumo_core::live::CallInfo,
    pub activity: os::privacy::Activity,
    pub started: Instant,
    /// User chose to hide the live pill until this session ends.
    pub dismissed: bool,
    /// Non-`None` for interactive preview sessions triggered from Settings.
    pub demo_until: Option<Instant>,
}
impl LiveCall {
    pub fn elapsed_secs(&self, now: Instant) -> i64 {
        now.saturating_duration_since(self.started).as_secs() as i64
    }
    pub fn active(&self, now: Instant) -> bool {
        !self.dismissed && self.demo_until.is_none_or(|t| t > now)
    }
    pub fn is_recording(&self) -> bool {
        self.activity.is_recording() || self.info.kind == lumo_core::live::CallKind::Recording
    }
}

/// What the dedicated Live Activity pill (`Island::Activity`, right of the Date pill) shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityPill {
    Call,
    Recording,
    Media,
}

/// User-selected primary live activity focus when multiple live activities exist simultaneously.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivityFocus {
    #[default]
    Auto,
    Call,
    Recording,
    Media,
}

/// Target selector for `Act::SelectActivity` (unifies every active Call/Party, Recording, and SMTC source).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivityPick {
    Call(String),
    Recording,
    Media(String),
}

/// One live item in the unified multi-activity stack (`State::live_activities()`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveActivityEntry {
    pub pick: ActivityPick,
    pub label: String,
    pub sub: String,
    pub icon_key: String,
    pub active: bool,
}

/// Inline per-app scroll-to-volume HUD state shown in the pill for `1.4s`.
#[derive(Clone, Debug, PartialEq)]
pub struct AppVolOsd {
    pub seq: u64,
    pub app: String,
    pub exe: String,
    pub level: u8,
    pub muted: bool,
    pub matched_app: bool,
    pub until: Instant,
}

/// Live inspection, confirmation & progress state for `What::Uninstall`.
#[derive(Clone, Debug)]
pub struct UninstallState {
    pub app_id: String,
    pub app_name: String,
    pub force: bool,
    pub recycle_bin: bool,
    pub plan: Option<os::uninstall::UninstallPlan>,
    pub stage: os::uninstall::UninstallStage,
    pub detail: String,
    pub report: Option<os::uninstall::UninstallReport>,
    pub inspecting: bool,
    pub running: bool,
}

/// How long a deleted email stays tombstoned so in-flight IMAP syncs / disk cache reloads cannot resurrect it.
pub const MAIL_TOMBSTONE_TTL: Duration = Duration::from_secs(60);

/// State of the native IMAP Mail inbox & Windows Credential Manager setup flow.
#[derive(Clone, Default)]
pub struct MailState {
    pub setup: bool,
    pub provider: Option<os::mail::Provider>,
    pub detected: Option<os::mail::ProviderPreset>,
    pub custom_imap: bool,
    /// Active IMAP folder tab (`Inbox`, `Starred`, `Sent`, `Archive`, `Trash`).
    pub folder: os::mail::MailFolder,
    /// True while fetching messages for a newly selected folder.
    pub folder_loading: bool,
    /// Active account filter (`None` = Unified Inbox across all accounts, `Some(email)` = single account).
    pub active_account: Option<String>,
    /// Multi-select checkbox mode for batch delete / batch mark-read.
    pub selecting: bool,
    /// Currently checked message UIDs in multi-select mode.
    pub selected: HashSet<u32>,
    /// Active folder's messages (kept synced with `messages_by_folder[&self.folder]`).
    pub messages: Vec<os::mail::Message>,
    /// Strictly isolated per-folder IMAP message cache so switching tabs NEVER leaks Inbox emails.
    pub messages_by_folder: HashMap<os::mail::MailFolder, Vec<os::mail::Message>>,
    /// Folders that have completed at least one real IMAP sync (distinguishes synced-empty from uncached).
    pub folder_synced: HashSet<os::mail::MailFolder>,
    /// Pending-delete tombstones `(account_lowercase, folder, uid) -> deleted_at` (60s TTL) so
    /// in-flight `Synced` / `FolderSynced` responses or disk cache reloads NEVER resurrect deleted mail.
    pub deleted_tombstones: HashMap<(String, os::mail::MailFolder, u32), Instant>,
    pub total_inbox: u32,
    pub unread_only: bool,
    pub open_uid: Option<u32>,
    pub open_body: Option<(u32, String)>,
    pub open_rich: Option<(u32, os::mail::RichBody)>,
    /// Quick inline SMTP reply box state inside the Mail message reader.
    pub reply_open: bool,
    pub reply_sending: bool,
    pub reply_status: Option<String>,
    /// Inline SMTP Forward / Resend drawer state inside the Mail message reader.
    pub forward_open: bool,
    pub forward_sending: bool,
    pub forward_status: Option<String>,
    /// One-click Unsubscribe status inside the Mail message reader.
    pub unsubscribing: bool,
    pub unsub_status: Option<String>,
    /// Bounded decoded image bitmaps for the currently open email (keyed by `"cid:<id>"` or URL);
    /// cleared immediately when closing the email or Mail panel (`< 20 MB` RAM).
    pub images: HashMap<String, Rc<Bitmap>>,
    /// Remote image URLs currently in flight so each URL is fetched at most once.
    pub loading_images: HashSet<String>,
    pub syncing: bool,
    pub error: Option<String>,
    pub last_sync: Option<i64>,
}
impl MailState {
    fn folder_matches_delete(deleted_in: os::mail::MailFolder, candidate: os::mail::MailFolder) -> bool {
        candidate == deleted_in
            || (deleted_in == os::mail::MailFolder::Inbox && candidate == os::mail::MailFolder::Starred)
            || (deleted_in == os::mail::MailFolder::Starred && candidate == os::mail::MailFolder::Inbox)
    }
    pub fn unread_count(&self) -> usize {
        if let Some(inbox) = self.messages_by_folder.get(&os::mail::MailFolder::Inbox) {
            inbox.iter().filter(|m| m.unread).count()
        } else {
            self.messages.iter().filter(|m| m.folder == os::mail::MailFolder::Inbox && m.unread).count()
        }
    }
    /// Record pending-delete tombstones for `(account, uids)` in `folder` and prune them from all
    /// affected in-memory folder caches immediately.
    pub fn mark_deleted(&mut self, account: &str, folder: os::mail::MailFolder, uids: &[u32], now: Instant) {
        let acct = account.trim().to_ascii_lowercase();
        for &uid in uids {
            self.deleted_tombstones.insert((acct.clone(), folder, uid), now);
            if folder == os::mail::MailFolder::Inbox {
                self.deleted_tombstones.insert((acct.clone(), os::mail::MailFolder::Starred, uid), now);
            } else if folder == os::mail::MailFolder::Starred {
                self.deleted_tombstones.insert((acct.clone(), os::mail::MailFolder::Inbox, uid), now);
            }
            self.selected.remove(&uid);
        }
        let matches = |m: &os::mail::Message| {
            uids.contains(&m.uid) && (acct.is_empty() || m.account.eq_ignore_ascii_case(&acct))
        };
        if Self::folder_matches_delete(folder, self.folder) {
            self.messages.retain(|m| !matches(m));
        }
        for (&f, list) in &mut self.messages_by_folder {
            if Self::folder_matches_delete(folder, f) {
                list.retain(|m| !matches(m));
            }
        }
        if folder != os::mail::MailFolder::Trash {
            self.folder_synced.remove(&os::mail::MailFolder::Trash);
        }
        if Self::folder_matches_delete(folder, self.folder) && self.open_uid.is_some_and(|u| uids.contains(&u)) {
            self.clear_reader();
        }
    }
    /// Clear specific delete tombstones when IMAP reports an explicit failure so a refresh recovers truthfully.
    pub fn clear_deleted(&mut self, account: &str, folder: os::mail::MailFolder, uids: &[u32]) {
        let acct = account.trim().to_ascii_lowercase();
        for &uid in uids {
            self.deleted_tombstones.remove(&(acct.clone(), folder, uid));
            if folder == os::mail::MailFolder::Inbox {
                self.deleted_tombstones.remove(&(acct.clone(), os::mail::MailFolder::Starred, uid));
            } else if folder == os::mail::MailFolder::Starred {
                self.deleted_tombstones.remove(&(acct.clone(), os::mail::MailFolder::Inbox, uid));
            }
        }
    }
    /// Filter out any messages suppressed by active 60s delete tombstones at `now`.
    pub fn filter_deleted_at(
        &mut self,
        folder: os::mail::MailFolder,
        mut msgs: Vec<os::mail::Message>,
        now: Instant,
    ) -> Vec<os::mail::Message> {
        self.deleted_tombstones.retain(|_, at| now.saturating_duration_since(*at) < MAIL_TOMBSTONE_TTL);
        if self.deleted_tombstones.is_empty() {
            return msgs;
        }
        msgs.retain(|m| {
            let acct = m.account.trim().to_ascii_lowercase();
            !self.deleted_tombstones.contains_key(&(acct, folder, m.uid))
                && !self.deleted_tombstones.contains_key(&(String::new(), folder, m.uid))
        });
        msgs
    }
    /// Store freshly synced messages for `folder` (tombstone-filtered) and update the active list if `self.folder == folder`.
    pub fn set_folder_messages(&mut self, folder: os::mail::MailFolder, msgs: Vec<os::mail::Message>) {
        let msgs = self.filter_deleted_at(folder, msgs, Instant::now());
        self.folder_synced.insert(folder);
        if self.folder == folder {
            self.messages = msgs.clone();
        }
        self.messages_by_folder.insert(folder, msgs);
    }
    /// Seed `folder` immediately from the local disk cache (tombstone-filtered) without marking it server-synced.
    pub fn seed_cached_folder(&mut self, folder: os::mail::MailFolder, msgs: Vec<os::mail::Message>) {
        let msgs = self.filter_deleted_at(folder, msgs, Instant::now());
        if msgs.is_empty() || self.messages_by_folder.get(&folder).is_some_and(|v| !v.is_empty()) {
            return;
        }
        if self.folder == folder {
            self.messages = msgs.clone();
        }
        self.messages_by_folder.insert(folder, msgs);
    }
    /// Strictly return messages belonging to the active `self.folder` (and `self.active_account` if filtered).
    /// `unread_only` applies ONLY to `MailFolder::Inbox` so Sent/Starred/Archive/Trash never hide read mail.
    pub fn visible_messages(&self) -> Vec<&os::mail::Message> {
        let apply_unread = self.unread_only && self.folder == os::mail::MailFolder::Inbox;
        let acct = self.active_account.as_deref();
        let keep = |m: &&os::mail::Message| {
            (!apply_unread || m.unread) && acct.is_none_or(|a| m.account.eq_ignore_ascii_case(a))
        };
        if let Some(list) = self.messages_by_folder.get(&self.folder) {
            list.iter().filter(keep).collect()
        } else if self.folder_synced.contains(&self.folder) || !self.messages_by_folder.is_empty() || self.folder_loading {
            Vec::new()
        } else {
            self.messages.iter().filter(|m| m.folder == self.folder && keep(m)).collect()
        }
    }
    pub fn clear_selection(&mut self) {
        self.selecting = false;
        self.selected.clear();
    }
    pub fn clear_reader(&mut self) {
        self.open_uid = None;
        self.open_body = None;
        self.open_rich = None;
        self.reply_open = false;
        self.reply_sending = false;
        self.reply_status = None;
        self.forward_open = false;
        self.forward_sending = false;
        self.forward_status = None;
        self.unsubscribing = false;
        self.unsub_status = None;
        self.images.clear();
        self.images.shrink_to_fit();
        self.loading_images.clear();
        self.loading_images.shrink_to_fit();
    }
}

/// Maximum number of items held simultaneously on the File Shelf.
pub const SHELF_CAP: usize = 32;

/// One dropped file, folder, or URL held temporarily on Lumo's File Shelf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfItem {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub url: Option<String>,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub is_remote: bool,
    pub ext: String,
    pub added_at: Instant,
}

impl ShelfItem {
    /// Build a `ShelfItem` from a local/UNC file path via non-blocking `lumo_platform::drag::file_meta`.
    pub fn from_path(id: u64, path: PathBuf, added_at: Instant) -> Self {
        let meta = os::drag::file_meta(&path);
        Self {
            id,
            path: Some(meta.path),
            url: None,
            name: meta.name,
            size: meta.size,
            is_dir: meta.is_dir,
            is_remote: meta.is_remote,
            ext: meta.ext,
            added_at,
        }
    }

    /// Build a `ShelfItem` from a dropped URL or text snippet.
    pub fn from_text(id: u64, raw: String, added_at: Instant) -> Self {
        let trimmed = raw.trim().to_string();
        let is_url = trimmed.starts_with("http://") || trimmed.starts_with("https://");
        let name: String = if is_url {
            trimmed
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_end_matches('/')
                .chars()
                .take(48)
                .collect()
        } else {
            let line = trimmed.lines().next().unwrap_or("").trim();
            line.chars().take(48).collect()
        };
        Self {
            id,
            path: None,
            url: Some(trimmed),
            name: if name.is_empty() { "Text".into() } else { name },
            size: raw.len() as u64,
            is_dir: false,
            is_remote: is_url,
            ext: if is_url { "url".into() } else { "txt".into() },
            added_at,
        }
    }

    /// Deduplication key (case-insensitive path or trimmed URL/text).
    pub fn dedup_key(&self) -> String {
        if let Some(p) = &self.path {
            p.to_string_lossy().trim().to_ascii_lowercase()
        } else {
            self.url.as_deref().unwrap_or("").trim().to_string()
        }
    }
}

/// How long a delete Undo toast remains actionable on the center pill (`Ctrl+Z`).
pub const UNDO_DURATION: Duration = Duration::from_millis(4500);

/// Recoverable payload snapshot captured immediately on 1st-try delete.
#[derive(Clone, Debug)]
pub enum UndoKind {
    Clipboard(Vec<StashItem>),
    Todos(Vec<Todo>),
    Note(QuickNote),
    Shelf(Vec<ShelfItem>),
    VoicePreset(lumo_core::config::VoicePreset),
}

/// Live state for Lumo's native post-screenshot annotation editor (`What::ShotEditor`).
#[derive(Clone)]
pub struct EditorState {
    pub pixels: Option<Arc<Pixels>>,
    pub bitmap: Option<Rc<Bitmap>>,
    pub source_path: Option<PathBuf>,
    pub tool: AnnotationTool,
    pub color: u32,
    pub thickness: f32,
    pub doc: AnnotationDoc,
    pub active: Option<Annotation>,
    pub crop_drag: Option<((f32, f32), (f32, f32))>,
    pub text_at: Option<(f32, f32)>,
    pub canvas_rect: std::cell::Cell<Rect>,
    pub saved_notice: Option<(String, Instant)>,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            pixels: None,
            bitmap: None,
            source_path: None,
            tool: AnnotationTool::Pen,
            color: 0xFFFF453A,
            thickness: 3.5,
            doc: AnnotationDoc::default(),
            active: None,
            crop_drag: None,
            text_at: None,
            canvas_rect: std::cell::Cell::new(Rect::default()),
            saved_notice: None,
        }
    }
}

/// Live metadata for Lumo's built-in hardware screen recorder (exposed in `Island::Activity` & `What::Call`).
#[derive(Clone, Debug)]
pub struct NativeRecordingState {
    pub started: Instant,
    pub paused: bool,
    pub paused_total: Duration,
    pub paused_at: Option<Instant>,
    pub fps_target: u32,
    pub res_label: String,
    #[allow(dead_code)]
    pub quality_label: String,
}

impl NativeRecordingState {
    pub fn elapsed(&self, now: Instant) -> Duration {
        let extra = if self.paused {
            self.paused_at.map_or(Duration::ZERO, |t| now.saturating_duration_since(t))
        } else {
            Duration::ZERO
        };
        now.saturating_duration_since(self.started).saturating_sub(self.paused_total + extra)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropPreviewKind {
    Image(String),
    File { path: String, count: usize },
    Text(String),
}

#[derive(Clone, Debug)]
pub struct DropPreview {
    pub name: String,
    pub size: u64,
    pub kind: DropPreviewKind,
    pub shelf_id: Option<u64>,
    #[allow(dead_code)]
    pub shown_at: Instant,
}

/// Live state for local Wi-Fi Phone Drop (Android ↔ PC AirDrop).
#[derive(Clone, Debug, Default)]
pub struct DropState {
    pub active: bool,
    pub url: String,
    #[allow(dead_code)]
    pub pin: String,
    pub lan_ip: String,
    pub port: u16,
    pub incoming: Option<(String, u64, u64)>,
    pub batch: Option<(u32, u32)>,
    pub last_received: Option<(String, Instant)>,
    pub received_count: usize,
    pub error: Option<String>,
    pub qr: Option<lumo_core::qr::QrCode>,
}

/// Active 4.5-second delete Undo state shown on `Pill::Undo` and triggered via `Ctrl+Z`.
#[derive(Clone, Debug)]
pub struct UndoToast {
    pub kind: UndoKind,
    pub label: String,
    pub until: Instant,
}

impl UndoToast {
    pub fn new(kind: UndoKind, label: impl Into<String>, now: Instant) -> Self {
        Self { kind, label: label.into(), until: now + UNDO_DURATION }
    }

    pub fn active(&self, now: Instant) -> bool {
        self.until > now
    }
}

/// Live Caffeine (Keep Awake) runtime state (`st.caffeine`).
#[derive(Clone, Debug, Default)]
pub struct CaffeineState {
    pub active: bool,
    pub until: Option<Instant>,
    #[allow(dead_code)]
    pub label: String,
}

/// What the pill is showing while closed; the first that applies.
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
pub enum Pill {
    /// Active per-app scroll-to-volume OSD (`[App Icon] [Smooth Capsule Bar] [Volume %]`, 1.4s).
    AppVolume,
    /// Agents that wait or work, when there is nothing else to tell.
    Agents,
    Volume,
    Brightness,
    /// 4.5-second delete Undo toast (`Ctrl+Z` + Undo pill button).
    Undo,
    /// Active Drop File Shelf badge (live drop target while dragging, or count badge while populated).
    Shelf,
    Toast,
    Shot,
    Code,
    /// Live browser download or Explorer file-copy progress (or 6s completion pill).
    Transfer,
    /// Live call or gaming party indicator with elapsed timer and voice waveform.
    Call,
    Timer,
    /// A newer Lumo release is available and has not been dismissed for this version.
    Update,
    Media,
    /// When it starts, and its title.
    Next(i64, String),
    Idle,
}

pub struct State {
    pub cfg: Config,
    pub look: os::util::SystemLook,
    pub pal: Palette,
    /// Taken from the wallpaper.
    pub accent: Color,
    /// Local time in seconds.
    pub now: i64,
    pub user: String,

    pub apps: Vec<os::apps::App>,
    pub wins: Vec<os::wins::Win>,
    /// Window → app id.
    pub owner: HashMap<isize, String>,
    pub names: HashMap<String, String>,
    pub active: isize,
    pub attention: HashSet<isize>,
    pub tasks: Vec<Task>,
    pub order: Vec<String>,
    pub taskbar_pins: Vec<String>,
    /// The same pins as Windows keeps them.
    pub shortcuts: Vec<lumo_core::tasks::Shortcut>,
    pub icons: RefCell<HashMap<String, Option<Rc<Bitmap>>>>,
    /// Access sequence counter per cached icon key for true LRU eviction (never wiping active Start/Spaces grids).
    pub icon_lru: RefCell<HashMap<String, u64>>,
    /// Monotonic LRU tick incremented whenever an icon is drawn or inserted.
    pub icon_tick: std::cell::Cell<u64>,
    /// Cached dominant chromatic hue per icon key (zero-cost ambient left-to-right Notification card tinting).
    pub icon_colors: RefCell<HashMap<String, Option<Color>>>,
    /// Active Start/Spaces/Memory keys queued for background decoding.
    pub wanted: RefCell<HashSet<String>>,

    pub track: Option<os::media::Track>,
    pub players: Vec<os::media::Player>,
    pub cover: Option<(Arc<Pixels>, Rc<Bitmap>, Option<Color>)>,
    pub levels: [f32; os::audio::BANDS],
    pub sound: os::audio::Sound,
    pub mixer: bool,
    pub net: os::net::Net,
    pub battery: Option<os::power::Battery>,
    pub screens: Vec<os::power::Screen>,
    pub mode: Option<os::power::Mode>,
    pub plans: Vec<os::power::Plan>,
    pub in_use: os::privacy::InUse,
    /// All simultaneous active calls & parties (e.g. Xbox Party + Discord Call).
    pub live_calls: Vec<LiveCall>,
    /// Key (`activity.key`) of the currently focused call inside `live_calls`.
    pub active_call_key: Option<String>,
    /// Compatibility mirror pointing to the currently focused call.
    pub live_call: Option<LiveCall>,
    pub live_recording: Option<LiveCall>,
    /// Real-time `You` (mic) and `Others` (call render session) peaks; polled ONLY while Call panel is open.
    pub call_levels: os::audio::CallLevels,

    pub stats: os::stats::Stats,
    pub cpu: VecDeque<f32>,
    pub traffic: VecDeque<(f32, f32)>,
    pub top: Vec<os::stats::Process>,
    /// Full scrollable per-app memory breakdown (up to 40 apps, loaded on demand in Memory panel).
    pub memory_apps: Vec<os::stats::MemoryApp>,
    /// Native Windows Startup Apps with live `StartupApproved` toggle state (loaded on demand & cached).
    pub startup_apps: Vec<os::startup::StartupApp>,
    /// When `startup_apps` was last refreshed so 1-second stats ticks never trigger redundant disk scans.
    pub startup_loaded_at: Option<Instant>,
    /// Safe storage breakdown & cleanup state (`What::Disk`).
    pub disk_summary: Option<os::disk::DiskSummary>,
    pub disk_loading: bool,
    pub disk_selected: HashSet<os::disk::CleanupKind>,
    pub disk_cleaning: bool,
    pub disk_report: Option<os::disk::CleanupReport>,
    /// Fast `C:\` storage category breakdown for the glowing Dot-Matrix Storage Division Bar.
    pub disk_breakdown: Option<os::disk::DiskBreakdown>,
    /// Complete 9-target safe disk cleanup inventory (Old Installers unchecked by default).
    pub disk_targets: Vec<os::disk::CleanupTarget>,
    /// Selected cleanup target IDs (`"user-temp"`, `"browser-cache"`, etc.).
    pub disk_target_selected: HashSet<String>,
    /// Live cleanup progress fraction (`0.0..=1.0`) while `disk_cleaning == true`.
    pub disk_clean_progress: f32,
    /// Label of the cleanup target currently being cleaned.
    pub disk_clean_label: String,
    /// Latest complete cleanup report (`freed_bytes`, `files_removed`, etc.).
    pub disk_clean_result: Option<os::disk::CleanupReport>,
    /// Smooth `0.0 -> 1.0` spring animating the dot-matrix sweep when opening `What::Disk`.
    pub disk_reveal: lumo_motion::Animated,
    /// Active Quick vs Deep disk cleanup filter (`What::Disk`).
    pub disk_mode: DiskMode,
    /// Native Coda / VoxMix Voice Mixer runtime state (`engine` is `None` while disabled!).
    pub voice: VoiceState,
    /// Magnetic grid snap preview while dragging the solo floating Live Activity pill (`Side::Live`).
    pub live_snap_preview: Option<lumo_core::config::LiveFloatPos>,
    /// True while listening for a keyboard or mouse side-button (`X1`/`X2`/`Middle`) to bind Push-to-Talk.
    pub voice_ptt_capturing: bool,
    /// Live Push-to-Talk transmit active flag (glows emerald while held / in release tail).
    pub voice_ptt_active: bool,
    /// True when the `•••` quick-options drawer is open inside `What::Weather`.
    pub weather_menu: bool,
    /// Continuous animation clock (seconds) while `What::Weather` is open (0% idle CPU when closed).
    pub weather_anim_t: f32,
    /// Smooth upward bar-reveal spring (`0.0 -> 1.0`) when `What::Weather` opens.
    pub weather_reveal: lumo_motion::Animated,
    /// Built-in lazy native Task Manager UI & cached snapshot state.
    pub tasks_mgr: TaskMgrState,
    /// Preserved owning island for in-place same-island subpanel navigation (`Vault`, `Accounts`, `Shelf`, `Voice`).
    pub panel_anchor: Option<Island>,
    /// In-place back-navigation history stack within the currently open island (cleared on close).
    pub panel_back: Vec<What>,
    /// Active customizable shortcut currently listening for a 2-key/3-key capture in Settings -> Shortcuts.
    pub capturing_shortcut: Option<ShortcutCmd>,
    /// Live Windows Night Light toggle state (refreshed when Quick/Power opens).
    pub night_light: bool,

    pub notes: Vec<os::notify::Note>,
    pub notes_denied: bool,
    pub toast: Option<Toast>,
    /// Queued notifications waiting to morph smoothly onto the same toast card.
    pub toast_queue: VecDeque<Toast>,
    /// Expanded stacked notification group keys inside `What::Notifications`.
    pub expanded_note_groups: HashSet<String>,
    /// Active on-demand Uninstaller & Force Uninstaller state (`What::Uninstall`).
    pub uninstall: Option<UninstallState>,
    /// The threads of T3 Code, once they are known.
    pub agents: Option<Vec<Agent>>,
    pub code: Option<Code>,
    pub shot: Option<Shot>,
    pub volume_until: Option<Instant>,
    /// Active per-app scroll-to-volume OSD (`[App Icon] [Smooth Capsule Bar] [Volume %]`, 1.4s).
    pub app_vol_osd: Option<AppVolOsd>,
    /// Last `Sound.app_osd.seq` applied so scrolling at 0% or 100% still refreshes the 1.4s OSD.
    pub last_app_osd_seq: u64,
    /// Active brightness OSD popup: `(level 0.0..=1.0, expires_at)`.
    pub brightness_osd: Option<(f32, Instant)>,
    /// User-pinned live activity focus (reset automatically when that activity ends).
    pub activity_focus: ActivityFocus,
    /// Set by `layout::islands` when horizontal bar room is tight or Start/panel is open so
    /// `Island::Activity` renders in sleek compact `~76 DIP` art+wave mode without hiding `Apps`.
    pub compact_activity: std::cell::Cell<bool>,
    /// Synced line-by-line lyrics state inside `What::Music`.
    pub lyrics_open: bool,
    pub lyrics_gen: u64,
    pub lyrics_key: String,
    pub lyrics_loading: bool,
    pub lyrics: Option<os::lyrics::Lyrics>,
    pub lyrics_line: Option<usize>,
    /// True once the user dismissed the center-bar update prompt for `update.newer()`.
    pub update_dismissed: bool,
    /// Version + cached release notes displayed inside `What::Changelog` (shown once after updating).
    pub changelog_version: Version,
    pub changelog_notes: Vec<lumo_core::release::Note>,
    pub tray: Vec<os::tray::Icon>,
    /// Background tray metadata (app name, PID, memory) populated for the `^` In background panel.
    pub background: Vec<os::tray::BackgroundItem>,
    pub mail: MailState,
    /// Which island owns the currently open Mail view (`Clock` from Notifications, or `Pill` from Home).
    pub mail_owner: Island,

    pub weather: Option<Weather>,
    /// Rich current weather summary (`temp_c`, `condition`, `sky`, `day`) for Home header & Bar idle pill.
    pub current_weather: Option<os::weather::CurrentWeather>,
    pub towns: Vec<Town>,
    pub events: Vec<Event>,
    pub own: Vec<OwnEvent>,
    pub todos: Vec<Todo>,
    pub quick_notes: Vec<QuickNote>,
    pub habits: Vec<Habit>,
    pub active_note: Option<u64>,
    pub stash: Stash,
    /// Active Drag-and-Drop File Shelf items (session-scoped; 0 KB idle RAM when empty).
    pub shelf: Vec<ShelfItem>,
    pub shelf_next_id: u64,
    /// True while an external Windows drag hovers over Lumo's bar / File Shelf drop target.
    pub drag_over_shelf: bool,
    /// Lazy on-demand shell icon cache for File Shelf items (cleared & trimmed when shelf empties).
    pub shelf_icons: RefCell<HashMap<String, Option<Rc<Bitmap>>>>,
    /// Active Shelf Quick Action job label (`Some("Compressing...")`) driving `WavyBar` inside `What::Shelf`.
    pub shelf_busy: Option<String>,
    /// Brief emerald result pill inside `What::Shelf` (e.g. `"Saved 68% · 412 KB"`, auto-clears after 3.5s).
    pub shelf_result: Option<(String, Instant)>,
    /// Local Wi-Fi Phone Drop (Android ↔ PC AirDrop) UI state.
    pub drop: DropState,
    /// Monotonic counter incremented when a file or text arrives over Phone Drop to fire the 3-ring GPU shockwave.
    pub drop_shockwave_seq: u64,
    /// Active received-content preview morphed out of `Island::Pill` (`What::DropPreview`).
    pub drop_preview: Option<DropPreview>,
    /// Native post-screenshot annotation editor state (`What::ShotEditor`).
    pub editor: EditorState,
    /// Active native Lumo hardware screen recording state (when recording).
    pub native_recording: Option<NativeRecordingState>,
    /// Live browser downloads and Explorer file copies (`TransferWatcher` — 0% idle CPU).
    pub transfers: Vec<os::downloads::LiveTransfer>,
    /// Recently completed transfer shown on the center pill for 6 seconds with Open/Reveal actions.
    pub completed_transfer: Option<(os::downloads::LiveTransfer, Instant)>,
    /// Connected Bluetooth device battery snapshot (`BtBatteryTracker`).
    pub bt_batteries: Vec<os::bt_battery::BtBatteryInfo>,
    /// Caffeine (Keep Awake) runtime state.
    pub caffeine: CaffeineState,
    /// Connected removable USB drives (refreshed on `WM_DEVICECHANGE` & when Disk/Quick opens).
    pub usb_drives: Vec<os::usb::RemovableDrive>,
    /// Removable drive letter currently being safely ejected on a background thread.
    pub usb_ejecting: Option<char>,
    /// Last blocked USB eject result `(drive_letter, locking_apps)` for 1-click `End task`.
    pub usb_locked: Option<(char, Vec<os::usb::LockingApp>)>,
    /// Recorded `Island::Apps`-local DIP icon rectangles for each `BarGroup` (`group_id -> rect`)
    /// so `What::BarGroup` morphs with liquid-gooey stretch directly out of & back into its exact icon!
    pub group_icon_rects: RefCell<HashMap<String, Rect>>,
    /// Active 4.5-second delete Undo state (`Ctrl+Z` / `Pill::Undo`).
    pub undo: Option<UndoToast>,
    pub screen: ScreenTime,
    pub accounts: Vec<Plan>,
    /// Aggregated live local AI agent status & usage limits (Antigravity, Claude, Codex, T3 Code).
    pub ai_status: os::agents::AiStatus,
    /// Multi-account AI connection statuses (from `lumo_platform::ai_accounts::poll_all_accounts`).
    pub ai_accounts_status: Vec<os::ai_accounts::AccountStatus>,
    /// True whenever any connected AI account or local agent is actively generating/working.
    pub ai_any_working: bool,
    /// Active GitHub Copilot OAuth Device Flow state while waiting for user authorization.
    pub ai_device_flow: Option<DeviceFlowState>,
    /// Active inline Add AI Account form draft (`What::Ai` / `What::Accounts`).
    pub ai_connect: Option<AiConnectDraft>,
    /// Active tab in the unified Connected Accounts hub (`What::Accounts`).
    pub accounts_tab: AccountsTab,
    /// Live in-memory native Bitwarden & Proton Pass Password Vault state (`What::Vault`).
    pub vault: VaultState,
    pub found: crate::jobs::Found,
    pub github: Vec<(Date, u8, u32)>,
    pub update: Update,
    pub wallpaper: Option<Rc<Bitmap>>,
    pub wallpapers: Vec<String>,
    pub recent: Vec<(String, String)>,
    pub timer: Option<Timer>,

    // The interface itself.
    pub tab: Tab,
    pub home_drawer: Option<Tab>,
    /// Whether the Focus Timer card in Home has expanded quick preset buttons (`5m`, `15m`, `25m`, `50m`) to its right.
    pub timer_expanded: bool,
    /// Explicit click-toggled / stabilized preset state (synced with `timer_expanded` to prevent flicker).
    pub timer_presets_open: bool,
    /// Which half of Home's Timer / To-do row is currently elastically focused.
    pub home_focus: HomeFocus,
    /// Smoothly animated width share (`0.39..=0.61`, neutral `0.50`) for Home's Timer vs To-do split.
    pub home_split: lumo_motion::Animated,
    /// Whether Start menu is temporarily expanded to show the All Apps directory.
    pub start_all_apps: bool,
    /// Whether Start menu `"Edit apps"` organization mode is active.
    pub start_editing: bool,
    /// ID of the currently expanded Start menu app group/folder (`None` = top-level grid).
    pub open_group: Option<String>,
    /// Hovered target app/group ID on `Island::Apps` while dragging a taskbar app (`Grab::App`).
    pub group_drop_target: Option<String>,
    /// Currently expanded taskbar app group when `cfg.bar.group_open == GroupOpen::Inline`.
    pub expanded_bar_group: Option<String>,
    /// Currently editing (`"Pick what goes in"`) taskbar app group ID.
    pub editing_bar_group: Option<String>,
    /// Background tray app key currently being dragged inside `What::Background`.
    pub tray_drag_key: Option<String>,
    /// True while dragging a background tray app over the Hidden drop zone.
    pub tray_drag_over_hidden: bool,
    /// Recorded local DIP rect of the "Hidden apps" drop zone inside `What::Background`.
    pub tray_hidden_rect: RefCell<Option<Rect>>,
    /// Active mode inside unified `What::Calc` (`Calc` vs `Convert`).
    pub calc_mode: CalcMode,
    /// True when Proton Mail Bridge (`127.0.0.1:1143`) was detected locally during Mail setup.
    pub proton_bridge_detected: bool,
    /// Per-app launch debounce timestamps (`2.2 s`) so repeated clicks never spawn duplicate copies.
    pub last_launch: HashMap<String, Instant>,
    /// Active drag-to-reorder / drag-to-stack state inside `What::Start`.
    pub start_drag: Option<StartDrag>,
    /// Active Start group/tile merge/open pop confirmation (`(group_or_app_id, expires_at)`).
    pub group_pop: Option<(String, Instant)>,
    /// Monotonic sequence bumped whenever `group_pop` fires so `Drawn::GroupTile` triggers `play::group_merge_pop`.
    pub group_pop_seq: u32,
    /// Active Quick Settings paginated tile grid page (`0` or `1`).
    pub quick_page: u8,
    /// Active Start menu paginated app grid page (`0..N`).
    pub start_page: usize,
    /// Active selected result index inside the Spotlight 2-column Start search split (kept synced with `selected`).
    pub search_selected: usize,
    /// Direction of the last horizontal page swipe (`-1` prev from left, `+1` next from right, `0` idle).
    pub page_swipe_dir: i8,
    /// Recorded local DIP tile rects from the latest `views::start` paint: `(item_id, is_group, rect)`.
    pub start_tile_rects: RefCell<Vec<(String, bool, Rect)>>,
    /// Recorded local DIP container rect of the open Start group card (for pull-out-of-group detection).
    pub start_group_rect: RefCell<Option<Rect>>,
    /// Recorded local DIP rects of the Home Timer & To-do cards so hovering ANYWHERE inside the card expands it.
    pub home_timer_rect: RefCell<Option<Rect>>,
    pub home_todo_rect: RefCell<Option<Rect>>,
    /// Draft Space being created or edited inside `What::EditSpace`.
    pub space_draft: Option<Space>,
    /// `true` when `space_draft` has not yet been saved into `cfg.spaces.items`.
    pub space_draft_is_new: bool,
    /// Currently selected Space index inside `What::Spaces` (for quick run/edit/delete actions).
    pub selected_space: Option<usize>,
    /// ID of the currently active Space (tracks Space-activated DND).
    pub active_space: Option<String>,
    /// Number of visible user apps currently open on screen (shown in Spaces `"Keep what's open"`).
    pub open_apps_count: usize,
    /// Which part of the UI the Theme Studio is currently targeting.
    pub theme_target: ThemePart,
    /// Which panel key (`"settings"`, `"wifi"`, `"sound"`, `"day"`, `"music"`, etc.) is selected in `Settings -> Panels`.
    pub settings_panel_pick: String,
    /// Whether a backup of the user's pre-Smooth desktop wallpaper is available (`"Put it back"`).
    pub has_wallpaper_backup: bool,
    /// Vertical scroll offset for Settings tab rail (smoothly glides toward `settings_tab_scroll_target`).
    pub settings_tab_scroll: f32,
    pub settings_tab_scroll_target: f32,
    /// Cached last-known non-minimized desktop bounds of live windows (for native `MinimizeStart`).
    pub win_rects: HashMap<isize, Rect>,
    /// Brief cooldown after leaving a call/party so its dying process does not flash the live pill back.
    pub call_cooldown: Option<(String, u32, Instant)>,
    pub calc_expr: String,
    pub calc_result: String,
    pub convert_preset: lumo_core::convert::Preset,
    pub convert_cat: lumo_core::convert::Category,
    pub convert_from: lumo_core::convert::Unit,
    pub convert_to: lumo_core::convert::Unit,
    pub day: Date,
    /// Active selected day on the Home 7-day calendar strip (kept synced with `day`).
    pub selected_day: Date,
    pub month: bool,
    pub drafts: BTreeMap<Field, TextBox>,
    pub field: Option<Field>,
    pub results: Vec<Hit>,
    /// What the list of copied things shows, and which part of them.
    pub clips: Vec<u64>,
    pub sort: Sort,
    /// Multi-select checkbox mode & selected stash IDs inside `What::Clips`.
    pub clips_selecting: bool,
    pub clips_selected: HashSet<u64>,
    /// Which of them, in search, in that list and in the switcher.
    pub selected: usize,
    pub screen_day: i64,
    pub wifi_ask: Option<String>,
    /// Direction of the last Look carousel step (-1 left, +1 right) for directional spring slides.
    pub look_dir: i8,
    /// Direction of the last Alt+Tab CoverFlow step (-1 left, +1 right).
    pub switch_dir: i8,
    pub switch: Vec<isize>,
    pub monitor: isize,
    /// The main one of the screens with a bar.
    pub main: isize,
    pub claude_ready: bool,
    pub autostart: bool,
}

impl State {
    pub fn new(cfg: Config, look: os::util::SystemLook) -> State {
        let pack = cfg.look.panel_look.pack();
        let dark = match cfg.look.theme {
            lumo_core::config::Theme::Dark => true,
            lumo_core::config::Theme::Light => false,
            lumo_core::config::Theme::Auto => look.dark,
        };
        let custom_accent = match cfg.look.accent.as_str() {
            "" => None,
            "windows" => look.accent.map(lumo_core::color::rgb),
            "wallpaper" => None,
            hex => Color::parse(hex),
        };
        let pal = Palette::for_theme_with_accent(dark, cfg.look.color_theme, custom_accent, cfg.look.tint, pack, cfg.look.outline);
        let accent = pal.accent;
        let now = os::util::local_now();
        State {
            pal,
            cfg,
            look,
            accent,
            now,
            user: String::new(),
            apps: vec![],
            wins: vec![],
            owner: Default::default(),
            names: Default::default(),
            active: 0,
            attention: Default::default(),
            agents: None,
            tasks: vec![],
            order: vec![],
            taskbar_pins: vec![],
            shortcuts: vec![],
            icons: Default::default(),
            icon_lru: Default::default(),
            icon_tick: std::cell::Cell::new(0),
            icon_colors: Default::default(),
            wanted: Default::default(),
            track: None,
            players: vec![],
            cover: None,
            levels: Default::default(),
            sound: Default::default(),
            mixer: false,
            net: Default::default(),
            battery: None,
            screens: vec![],
            mode: None,
            plans: vec![],
            in_use: Default::default(),
            live_calls: vec![],
            active_call_key: None,
            live_call: None,
            live_recording: None,
            call_levels: Default::default(),
            stats: Default::default(),
            cpu: Default::default(),
            traffic: Default::default(),
            top: vec![],
            memory_apps: vec![],
            startup_apps: vec![],
            startup_loaded_at: None,
            disk_summary: None,
            disk_loading: false,
            disk_selected: os::disk::CleanupKind::ALL.into_iter().filter(|k| k.default_checked()).collect(),
            disk_cleaning: false,
            disk_report: None,
            disk_breakdown: None,
            disk_targets: Vec::new(),
            disk_target_selected: os::disk::CleanupKind::ALL
                .into_iter()
                .filter(|k| k.default_checked())
                .map(|k| k.id().to_string())
                .collect(),
            disk_clean_progress: 0.0,
            disk_clean_label: String::new(),
            disk_clean_result: None,
            disk_reveal: lumo_motion::Animated::new(1.0),
            disk_mode: DiskMode::Quick,
            voice: VoiceState::default(),
            live_snap_preview: None,
            voice_ptt_capturing: false,
            voice_ptt_active: false,
            weather_menu: false,
            weather_anim_t: 0.0,
            weather_reveal: lumo_motion::Animated::new(1.0),
            tasks_mgr: TaskMgrState::default(),
            panel_anchor: None,
            panel_back: Vec::new(),
            capturing_shortcut: None,
            night_light: false,
            notes: vec![],
            notes_denied: false,
            toast: None,
            toast_queue: VecDeque::new(),
            expanded_note_groups: HashSet::new(),
            uninstall: None,
            code: None,
            shot: None,
            volume_until: None,
            app_vol_osd: None,
            last_app_osd_seq: 0,
            brightness_osd: None,
            activity_focus: ActivityFocus::Auto,
            compact_activity: std::cell::Cell::new(false),
            lyrics_open: false,
            lyrics_gen: 0,
            lyrics_key: String::new(),
            lyrics_loading: false,
            lyrics: None,
            lyrics_line: None,
            update_dismissed: false,
            changelog_version: Version::own(),
            changelog_notes: Vec::new(),
            tray: vec![],
            background: vec![],
            mail: MailState::default(),
            mail_owner: Island::Clock,
            weather: None,
            current_weather: None,
            towns: vec![],
            events: vec![],
            own: vec![],
            todos: vec![],
            quick_notes: vec![],
            habits: vec![],
            active_note: None,
            stash: Default::default(),
            shelf: Vec::new(),
            shelf_next_id: 1,
            drag_over_shelf: false,
            shelf_icons: RefCell::new(HashMap::new()),
            shelf_busy: None,
            shelf_result: None,
            drop: DropState::default(),
            drop_shockwave_seq: 0,
            drop_preview: None,
            editor: EditorState::default(),
            native_recording: None,
            transfers: Vec::new(),
            completed_transfer: None,
            bt_batteries: Vec::new(),
            caffeine: CaffeineState::default(),
            usb_drives: Vec::new(),
            usb_ejecting: None,
            usb_locked: None,
            group_icon_rects: RefCell::new(HashMap::new()),
            undo: None,
            screen: Default::default(),
            accounts: vec![],
            ai_status: os::agents::AiStatus::default(),
            ai_accounts_status: Vec::new(),
            ai_any_working: false,
            ai_device_flow: None,
            ai_connect: None,
            accounts_tab: AccountsTab::Ai,
            vault: VaultState::default(),
            found: Default::default(),
            github: vec![],
            update: Update::default(),
            wallpaper: None,
            wallpapers: vec![],
            recent: vec![],
            timer: None,
            tab: Tab::Stash,
            home_drawer: None,
            timer_expanded: false,
            timer_presets_open: false,
            home_focus: HomeFocus::None,
            home_split: lumo_motion::Animated::new(0.50),
            start_all_apps: false,
            start_editing: false,
            open_group: None,
            group_drop_target: None,
            expanded_bar_group: None,
            editing_bar_group: None,
            tray_drag_key: None,
            tray_drag_over_hidden: false,
            tray_hidden_rect: RefCell::new(None),
            calc_mode: CalcMode::Calc,
            proton_bridge_detected: false,
            last_launch: HashMap::new(),
            start_drag: None,
            group_pop: None,
            group_pop_seq: 0,
            quick_page: 0,
            start_page: 0,
            search_selected: 0,
            page_swipe_dir: 0,
            start_tile_rects: RefCell::new(Vec::new()),
            start_group_rect: RefCell::new(None),
            home_timer_rect: RefCell::new(None),
            home_todo_rect: RefCell::new(None),
            space_draft: None,
            space_draft_is_new: false,
            selected_space: None,
            active_space: None,
            open_apps_count: 0,
            theme_target: ThemePart::Everywhere,
            settings_panel_pick: "settings".into(),
            has_wallpaper_backup: os::wallpaper::has_original_wallpaper(),
            settings_tab_scroll: 0.0,
            settings_tab_scroll_target: 0.0,
            win_rects: HashMap::new(),
            call_cooldown: None,
            calc_expr: String::new(),
            calc_result: String::new(),
            convert_preset: lumo_core::convert::Preset::default(),
            convert_cat: lumo_core::convert::Category::Length,
            convert_from: lumo_core::convert::Unit::Km,
            convert_to: lumo_core::convert::Unit::Mi,
            day: Date::of(now),
            selected_day: Date::of(now),
            month: false,
            drafts: Default::default(),
            field: None,
            results: vec![],
            clips: vec![],
            sort: Sort::All,
            clips_selecting: false,
            clips_selected: HashSet::new(),
            selected: 0,
            screen_day: 0,
            wifi_ask: None,
            look_dir: 0,
            switch_dir: 0,
            switch: vec![],
            monitor: 0,
            main: 0,
            claude_ready: false,
            autostart: false,
        }
    }
    pub fn today(&self) -> Date {
        Date::of(self.now)
    }
    /// Current animated horizontal share (`0.32..=0.68`, neutral `0.50`) of Home's Timer card.
    #[allow(dead_code)]
    pub fn home_timer_share(&self) -> f32 {
        self.home_split.value(Instant::now()).clamp(0.32, 0.68)
    }
    /// Current `0.0..=1.0` reveal progress for the glowing Dot-Matrix Storage Division Bar.
    #[allow(dead_code)]
    pub fn disk_reveal_value(&self) -> f32 {
        self.disk_reveal.value(Instant::now()).clamp(0.0, 1.0)
    }
    /// True when the active panel has an in-place back destination (`Act::PanelBack`).
    #[allow(dead_code)]
    pub fn can_go_back(&self) -> bool {
        !self.panel_back.is_empty()
    }
    pub fn h24(&self) -> bool {
        use lumo_core::config::Clock;
        match self.cfg.general.clock {
            Clock::Auto => self.look.h24,
            Clock::H24 => true,
            Clock::H12 => false,
        }
    }
    pub fn clock(&self, minutes: i64) -> String {
        lumo_core::date::clock(minutes, self.h24())
    }
    pub fn draft(&self, f: Field) -> &str {
        self.drafts.get(&f).map_or("", |t| t.text.as_str())
    }
    /// Which of the listed clips to begin with: the one copied last. Those kept for good stand above
    /// it. In a search the best is always the first.
    pub fn newest(&self) -> usize {
        let kept = |id: &u64| self.stash.get(*id).is_some_and(|i| i.pinned);
        self.clips.iter().position(|id| !kept(id)).filter(|_| self.draft(Field::Clips).trim().is_empty()).unwrap_or(0)
    }
    /// The picture for an app or file, or nothing yet; a missing one is asked for.
    /// Marks LRU access time so active Start/Spaces grids are NEVER evicted mid-scroll.
    pub fn icon(&self, key: &str) -> Option<Rc<Bitmap>> {
        if let Some(idx_s) = key.strip_prefix("tray:") {
            if let Some(Some(bmp)) = self.icons.borrow().get(key) {
                let t = self.icon_tick.get().wrapping_add(1);
                self.icon_tick.set(t);
                self.icon_lru.borrow_mut().insert(key.to_string(), t);
                return Some(bmp.clone());
            }
            // Self-heal synchronously from live tray snapshots or owning exe so tray icons
            // can never get stuck as `None` (no `'T'` placeholder!).
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(t) = self.tray.get(idx) {
                    if let Some(p) = &t.image {
                        let bmp = Bitmap::new(p.w, p.h, p.bgra.clone());
                        let tick = self.icon_tick.get().wrapping_add(1);
                        self.icon_tick.set(tick);
                        self.icon_lru.borrow_mut().insert(key.to_string(), tick);
                        self.icons.borrow_mut().insert(key.to_string(), Some(bmp.clone()));
                        return Some(bmp);
                    }
                }
                if let Some(exe) = self.background.iter().find(|b| b.tray_index == idx).map(|b| b.exe.clone()).filter(|e| !e.is_empty()) {
                    if let Some(bmp) = self.icon(&exe) {
                        self.icons.borrow_mut().insert(key.to_string(), Some(bmp.clone()));
                        return Some(bmp);
                    }
                }
            }
            return None;
        }
        if let Some(cached) = self.icons.borrow().get(key) {
            let t = self.icon_tick.get().wrapping_add(1);
            self.icon_tick.set(t);
            self.icon_lru.borrow_mut().insert(key.to_string(), t);
            return cached.clone();
        }
        // Render pure-Rust mail provider brand badges synchronously on Frame 0 (< 0.35 ms)
        // so incoming Gmail/Outlook/Proton toasts never flash blank or repaint mid-pop-in!
        if let Some(slug) = key.strip_prefix(crate::icons::MAIL_BRAND) {
            let px = crate::icons::render_mail_brand(slug);
            let bmp = Bitmap::new(px.w, px.h, px.bgra);
            let t = self.icon_tick.get().wrapping_add(1);
            self.icon_tick.set(t);
            self.icon_lru.borrow_mut().insert(key.to_string(), t);
            self.icons.borrow_mut().insert(key.to_string(), Some(bmp.clone()));
            return Some(bmp);
        }
        self.wanted.borrow_mut().insert(key.to_string());
        None
    }
    /// Dominant chromatic hue of a cached icon (for ambient left-to-right Notification card tints).
    pub fn icon_color(&self, key: &str) -> Option<Color> {
        if key.is_empty() {
            return None;
        }
        if let Some(c) = self.icon_colors.borrow().get(key) {
            return *c;
        }
        let bmp = self.icons.borrow().get(key).and_then(|o| o.clone())?;
        let col = bmp.dominant_color();
        self.icon_colors.borrow_mut().insert(key.to_string(), col);
        col
    }
    /// Dominant chromatic hue of an installed/pinned app's icon (respecting custom icon overrides).
    pub fn icon_color_for_app(&self, id: &str) -> Option<Color> {
        let key = self.cfg.bar.icons.get(id).map_or(id, |s| s.as_str());
        self.icon_color(key)
    }
    /// Returns the active merge/open pop sequence for a Start group/tile if a pop just fired, else `0`.
    pub fn group_pop_seq_for(&self, key: &str) -> u32 {
        match &self.group_pop {
            Some((k, until)) if k == key && *until > Instant::now() => self.group_pop_seq.max(1),
            _ => 0,
        }
    }
    /// Resolve a Space app target (especially placeholder `"MSEdge"` or UWP defaults) against the
    /// user's real installed apps & default browser so Space cards always display 100% crisp icons.
    pub fn resolve_space_app(&self, app: &lumo_core::config::SpaceApp) -> lumo_core::config::SpaceApp {
        if app.target.starts_with("http://") || app.target.starts_with("https://") || self.apps.is_empty() {
            return app.clone();
        }
        let is_browser_placeholder = app.target.eq_ignore_ascii_case("MSEdge") || app.name.eq_ignore_ascii_case("Browser");
        if is_browser_placeholder {
            if let Some(bid) = os::apps::default_browser_id(&self.apps) {
                return lumo_core::config::SpaceApp {
                    name: self.app_name(&bid),
                    target: bid,
                    bounds: app.bounds,
                };
            }
        }
        if self.apps.iter().any(|a| a.id.eq_ignore_ascii_case(&app.target)) {
            return app.clone();
        }
        let fam = app.target.split('!').next().unwrap_or("");
        if let Some(found) = self.apps.iter().find(|a| {
            (!fam.is_empty() && fam.contains('_') && a.id.split('!').next().is_some_and(|af| af.eq_ignore_ascii_case(fam)))
                || (!app.name.is_empty() && a.name.eq_ignore_ascii_case(&app.name))
        }) {
            return lumo_core::config::SpaceApp {
                target: found.id.clone(),
                name: found.name.clone(),
                bounds: app.bounds,
            };
        }
        app.clone()
    }
    /// Starter Space templates not already present in `cfg.spaces.items`, resolved to real installed
    /// apps (default browser, VS Code / Terminal, Paint, etc.) so names & icons are 100% authentic.
    pub fn resolved_space_templates(&self) -> Vec<(usize, Space)> {
        Space::templates()
            .into_iter()
            .enumerate()
            .filter(|(_, tpl)| !self.cfg.spaces.items.iter().any(|s| s.name.eq_ignore_ascii_case(&tpl.name)))
            .map(|(idx, mut tpl)| {
                if !self.apps.is_empty() {
                    if tpl.id == "tpl-code" {
                        if let Some(code) = self.apps.iter().find(|a| {
                            let n = a.name.to_ascii_lowercase();
                            n.contains("visual studio code") || n == "cursor" || n == "windsurf"
                        }) {
                            if !tpl.apps.iter().any(|a| a.target.eq_ignore_ascii_case(&code.id)) {
                                tpl.apps.insert(0, lumo_core::config::SpaceApp { target: code.id.clone(), name: code.name.clone(), bounds: None });
                            }
                        }
                    }
                    tpl.apps = tpl.apps.iter().map(|a| self.resolve_space_app(a)).collect();
                }
                (idx, tpl)
            })
            .collect()
    }
    /// Dominant chromatic hue for a notification's sender app icon (or avatar face if present).
    pub fn sender_color(&self, n: &os::notify::Note) -> Option<Color> {
        let sender_key = self.sender(n);
        if !sender_key.is_empty() {
            if let Some(col) = self.icon_color(&sender_key) {
                return Some(col);
            }
        }
        if let Some(face) = &n.face {
            let fk = format!("{}{}", crate::icons::FACE, face.path);
            if let Some(col) = self.icon_color(&fk) {
                return Some(col);
            }
        }
        None
    }
    /// Lazily rendered procedural wallpaper preview thumbnail (`"horizon"`, `"dunes"`, etc.)
    /// parameterized by the current wallpaper accent color (or active theme accent when Auto).
    pub fn wall_preset_thumb(&self, preset_id: &str) -> Option<Rc<Bitmap>> {
        let accent_hex = self
            .cfg
            .look
            .wallpaper
            .color
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.pal.accent.hex());
        let key = format!("{}{preset_id}:{accent_hex}", crate::icons::WALL_PRESET);
        self.icon(&key)
    }
    /// Look up a decoded inline (`"cid:<id>"`) or lazy remote image bitmap for the currently open email.
    pub fn mail_image(&self, key: &str) -> Option<Rc<Bitmap>> {
        self.mail.images.get(key).cloned()
    }
    /// Active brightness OSD level (`0.0..=1.0`) if currently showing.
    pub fn brightness_level(&self) -> Option<f32> {
        let now = Instant::now();
        self.brightness_osd.filter(|(_, until)| *until > now).map(|(lvl, _)| lvl)
    }
    /// Map any surface `What` to the configurable `ThemePart` that styles it.
    pub fn part_of(w: &What) -> ThemePart {
        match w {
            What::Island(_) | What::BarGroup(_) => ThemePart::Bar,
            What::Start => ThemePart::Start,
            What::Quick(_) | What::Background => ThemePart::Quick,
            What::Home | What::Music | What::Tools | What::Calc | What::Convert | What::Disk | What::Spaces | What::EditSpace | What::Habits | What::Notes | What::Call | What::Mail | What::Weather | What::Widget(_) | What::Clips | What::Shelf | What::Ai | What::Vault | What::Voice | What::Shot | What::DropPreview | What::ShotEditor | What::Code => ThemePart::Home,
            What::Toast | What::Notifications => ThemePart::Notifications,
            What::Settings(_) | What::Accounts | What::Welcome(_) | What::Update | What::Changelog | What::Uninstall | What::Tasks | What::Menu(_) | What::Windows(_) | What::Switcher | What::Carried(_) | What::Tip(_) => ThemePart::Settings,
        }
    }
    /// Map a surface `What` to its optional per-panel style key (`Settings -> Panels`).
    pub fn panel_key_of(w: &What) -> Option<&'static str> {
        match w {
            What::Quick(Quick::Main) => Some("settings"),
            What::Quick(Quick::Wifi) => Some("wifi"),
            What::Quick(Quick::Sound) => Some("sound"),
            What::Quick(Quick::Power) => Some("energy"),
            What::Home => Some("day"),
            What::Code => Some("code"),
            What::Music => Some("music"),
            What::Start => Some("start"),
            What::Notifications => Some("clock"),
            What::Notes => Some("notes"),
            What::Call => Some("call"),
            What::Spaces | What::EditSpace => Some("spaces"),
            _ => None,
        }
    }
    /// Resolve the effective `Palette` for one specific UI part (respecting custom accent & per-part overrides).
    pub fn palette_for_part(&self, part: ThemePart) -> Palette {
        let theme = self.cfg.look.theme_for(part);
        if theme == self.pal.color_theme {
            return self.pal;
        }
        let custom_accent = match self.cfg.look.accent.as_str() {
            "" => None,
            "windows" => self.look.accent.map(lumo_core::color::rgb),
            "wallpaper" => Some(self.accent),
            hex => Color::parse(hex),
        };
        Palette::for_theme_with_accent(self.pal.dark, theme, custom_accent, self.cfg.look.tint, self.cfg.look.panel_look.pack(), self.cfg.look.outline)
    }
    /// Resolve the effective `Palette` for surface `what` (including per-panel style pack overrides).
    pub fn palette_for(&self, what: &What) -> Palette {
        let base = self.palette_for_part(Self::part_of(what));
        if let Some(pk) = Self::panel_key_of(what) {
            if let Some(&ps) = self.cfg.look.panel_styles.get(pk) {
                let pack = ps.pack();
                if pack != base.pack {
                    let custom_accent = match self.cfg.look.accent.as_str() {
                        "" => None,
                        "windows" => self.look.accent.map(lumo_core::color::rgb),
                        "wallpaper" => Some(self.accent),
                        hex => Color::parse(hex),
                    };
                    return Palette::for_theme_with_accent(base.dark, base.color_theme, custom_accent, self.cfg.look.tint, pack, self.cfg.look.outline);
                }
            }
        }
        base
    }
    /// The app behind a notification. Matches exact AUMID, prefix, MSIX package family, display
    /// name, executable stem, or live window so notifications always render the app's TRUE icon.
    pub fn sender(&self, n: &os::notify::Note) -> String {
        let (id, name) = (n.aumid.trim(), n.app.trim());
        let id_low = id.to_ascii_lowercase();
        if let Some(rest) = id_low.strip_prefix("lumo:mail:") {
            let mut parts = rest.split(':');
            let first = parts.next().unwrap_or("");
            let slug = match first {
                "gmail" | "outlook" | "proton" | "yahoo" | "icloud" | "fastmail" | "imap" => first,
                _ => {
                    let prov = lumo_platform::mail::Provider::infer(first);
                    match prov {
                        lumo_platform::mail::Provider::Gmail => "gmail",
                        lumo_platform::mail::Provider::Outlook => "outlook",
                        lumo_platform::mail::Provider::Proton => "proton",
                        lumo_platform::mail::Provider::Yahoo => "yahoo",
                        lumo_platform::mail::Provider::ICloud => "icloud",
                        lumo_platform::mail::Provider::Fastmail => "fastmail",
                        lumo_platform::mail::Provider::Custom => "imap",
                    }
                }
            };
            return format!("{}{slug}", crate::icons::MAIL_BRAND);
        }
        let fam = id_low.split('!').next().unwrap_or("");
        let name_low = name.to_ascii_lowercase();
        let under = |a: &str| {
            let al = a.to_ascii_lowercase();
            id_low.strip_prefix(&al).is_some_and(|r| r.starts_with('.'))
        };
        let app = self
            .apps
            .iter()
            .find(|a| !id_low.is_empty() && a.id.eq_ignore_ascii_case(id))
            .or_else(|| self.apps.iter().filter(|a| !a.id.is_empty() && under(&a.id)).max_by_key(|a| a.id.len()))
            .or_else(|| {
                (!fam.is_empty() && fam.contains('_'))
                    .then(|| self.apps.iter().find(|a| a.id.split('!').next().is_some_and(|af| af.eq_ignore_ascii_case(fam))))
                    .flatten()
            })
            .or_else(|| (!name_low.is_empty()).then(|| self.apps.iter().find(|a| a.name.eq_ignore_ascii_case(name))).flatten())
            .or_else(|| {
                (!id_low.is_empty() || !name_low.is_empty())
                    .then(|| {
                        let needle = if !name_low.is_empty() { name_low.as_str() } else { id_low.rsplit(['.', '\\', '!']).next().unwrap_or(&id_low) };
                        (needle.len() >= 3)
                            .then(|| {
                                self.apps.iter().find(|a| {
                                    let stem = os::util::file_stem(&a.target).to_ascii_lowercase();
                                    stem == needle || a.name.to_ascii_lowercase().starts_with(needle)
                                })
                            })
                            .flatten()
                    })
                    .flatten()
            });
        if let Some(a) = app {
            return a.id.clone();
        }
        // Check running windows (catches portable / Squirrel / Electron apps like Discord/Telegram).
        if let Some(w) = self.wins.iter().find(|w| {
            (!id_low.is_empty() && w.aumid.eq_ignore_ascii_case(id))
                || (!fam.is_empty() && fam.contains('_') && w.aumid.split('!').next().is_some_and(|wf| wf.eq_ignore_ascii_case(fam)))
                || (!name_low.is_empty() && os::util::file_stem(&w.exe).eq_ignore_ascii_case(name))
        }) {
            if let Some(owner_id) = self.owner.get(&w.hwnd) {
                return owner_id.clone();
            }
            if !w.exe.is_empty() {
                return w.exe.clone();
            }
        }
        id.to_string()
    }
    pub fn app_name(&self, id: &str) -> String {
        if let Some(idx_s) = id.strip_prefix("tray:") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                if let Some(bg) = self.background.iter().find(|b| b.tray_index == idx) {
                    if !bg.name.trim().is_empty() {
                        return bg.name.clone();
                    }
                }
                if let Some(t) = self.tray.get(idx) {
                    let first = t.tip.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
                    let clean = first.split(" - ").next().unwrap_or(first).trim();
                    if !clean.is_empty() {
                        return clean.to_string();
                    }
                }
            }
            return "App".to_string();
        }
        // 1. Exact or case-insensitive match in installed apps.
        if let Some(a) = self.apps.iter().find(|a| a.id.eq_ignore_ascii_case(id)) {
            if !a.name.trim().is_empty() {
                return a.name.clone();
            }
        }
        // 2. Match in installed apps by normalized exe stem (handles full paths & Office AUMIDs).
        let want_stem = normalized_exe_stem(id);
        if let Some(ref stem) = want_stem {
            if let Some(a) = self.apps.iter().find(|a| {
                !a.name.trim().is_empty()
                    && (normalized_exe_stem(&a.target).as_deref() == Some(stem.as_str())
                        || normalized_exe_stem(&a.id).as_deref() == Some(stem.as_str()))
            }) {
                return a.name.clone();
            }
        }
        // 3. Resolved display name cache (`st.names`), ignoring empty placeholders or raw IDs.
        if let Some(n) = self.names.get(id) {
            let clean = n.trim();
            if !clean.is_empty() && !is_raw_app_id(clean) {
                return clean.to_string();
            }
        }
        // 4. Match in background tray apps by exe stem.
        if let Some(ref stem) = want_stem {
            if let Some(bg) = self
                .background
                .iter()
                .find(|b| !b.name.trim().is_empty() && !is_raw_app_id(&b.name) && normalized_exe_stem(&b.exe).as_deref() == Some(stem.as_str()))
            {
                return bg.name.clone();
            }
        }
        // 5. Pure prettified fallback (strips internal prefixes, UWP hashes, `.exe`, reverse-DNS).
        prettify_app_id(id)
    }
    pub fn app(&self, id: &str) -> Option<&os::apps::App> {
        self.apps.iter().find(|a| a.id == id)
    }
    /// Installed apps visible in Start browse grids (excludes driver/TAP/DCO/uninstaller clutter).
    pub fn visible_apps(&self) -> Vec<&os::apps::App> {
        self.apps.iter().filter(|a| !a.hidden_by_default).collect()
    }
    pub fn active_space_ref(&self) -> Option<&Space> {
        let id = self.active_space.as_deref()?;
        self.cfg.spaces.items.iter().find(|s| s.id == id)
    }
    pub fn group_by_id(&self, id: &str) -> Option<&AppGroup> {
        self.cfg.bar.start_groups.iter().find(|g| g.id == id)
    }
    /// Stable key for a background tray icon (`tray::tray_app_key`, falling back to `pin_key`)
    /// used to persist hidden background apps in `cfg.bar.hidden_tray`.
    pub fn tray_key_for(&self, idx: usize) -> String {
        let Some(icon) = self.tray.get(idx) else { return String::new() };
        let exe = self
            .background
            .iter()
            .find(|b| b.tray_index == idx)
            .map(|b| b.exe.as_str())
            .unwrap_or("");
        let key = os::tray::tray_app_key(&icon.tip, exe);
        if !key.is_empty() {
            key
        } else {
            icon.pin_key.clone()
        }
    }
    pub fn pins(&self) -> &[String] {
        self.cfg.bar.pins.as_deref().unwrap_or(&self.taskbar_pins)
    }
    /// Whether the bar of a screen leaves out what is on the others.
    fn own_only(&self, monitor: isize) -> bool {
        let b = &self.cfg.bar;
        b.all_screens && (b.apps_on == AppsOn::Own || b.apps_on == AppsOn::MainAndOwn && monitor != self.main)
    }
    /// The app buttons of one screen.
    pub fn tasks_on(&self, monitor: isize) -> Vec<Task> {
        if !self.own_only(monitor) {
            return self.tasks.clone();
        }
        lumo_core::tasks::only(&self.tasks, monitor == self.main, |h| self.wins.iter().any(|w| w.hwnd == h && w.monitor == monitor))
    }
    /// The windows an app button of that screen stands for, front to back. If they are all elsewhere, those.
    pub fn windows_on(&self, id: &str, monitor: isize) -> Vec<&os::wins::Win> {
        let all: Vec<_> = self.wins.iter().filter(|w| self.owner.get(&w.hwnd).is_some_and(|o| o == id)).collect();
        let own: Vec<_> = all.iter().copied().filter(|w| w.monitor == monitor).collect();
        if own.is_empty() || !self.own_only(monitor) {
            all
        } else {
            own
        }
    }
    /// All currently active (non-dismissed, live) calls & parties.
    pub fn active_calls(&self) -> Vec<&LiveCall> {
        if !self.cfg.alerts.live_calls {
            return Vec::new();
        }
        let now = Instant::now();
        if !self.live_calls.is_empty() {
            self.live_calls.iter().filter(|c| c.active(now)).collect()
        } else {
            self.live_call.as_ref().filter(|c| c.active(now)).into_iter().collect()
        }
    }
    /// Currently focused active call/party (respects `active_call_key`, else first active call).
    pub fn active_call(&self) -> Option<&LiveCall> {
        if !self.cfg.alerts.live_calls {
            return None;
        }
        let now = Instant::now();
        if !self.live_calls.is_empty() {
            if let Some(ref key) = self.active_call_key {
                if let Some(c) = self.live_calls.iter().find(|c| c.active(now) && c.activity.key.eq_ignore_ascii_case(key)) {
                    return Some(c);
                }
            }
            self.live_calls.iter().find(|c| c.active(now))
        } else {
            self.live_call.as_ref().filter(|c| c.active(now))
        }
    }
    /// Keep `active_call_key` and the `live_call` compatibility mirror aligned with `live_calls`.
    pub fn sync_focused_call(&mut self) {
        let now = Instant::now();
        if self.live_calls.is_empty() {
            self.active_call_key = None;
            self.live_call = None;
            return;
        }
        let focused = self
            .active_call_key
            .as_deref()
            .and_then(|k| self.live_calls.iter().find(|c| c.active(now) && c.activity.key.eq_ignore_ascii_case(k)))
            .or_else(|| self.live_calls.iter().find(|c| c.active(now)))
            .or_else(|| self.live_calls.first());
        if let Some(c) = focused {
            self.active_call_key = Some(c.activity.key.clone());
            self.live_call = Some(c.clone());
        } else {
            self.active_call_key = None;
            self.live_call = None;
        }
    }
    pub fn active_recording(&self) -> Option<&LiveCall> {
        if self.native_recording.is_none() && !self.cfg.alerts.live_calls {
            return None;
        }
        let now = Instant::now();
        self.live_recording.as_ref().filter(|c| c.active(now))
    }
    /// Currently focused live session (respects `activity_pill()` so Recording shows when focused).
    pub fn active_live(&self) -> Option<&LiveCall> {
        if self.activity_pill() == Some(ActivityPill::Recording) {
            self.active_recording().or_else(|| self.active_call())
        } else {
            self.active_call().or_else(|| self.active_recording())
        }
    }
    /// Active non-expired toast, regardless of placement anchor.
    pub fn active_toast(&self) -> Option<&Toast> {
        let now = Instant::now();
        self.toast.as_ref().filter(|t| t.active(now))
    }
    /// Active toast rendered on its own screen-edge surface.
    /// Screenshots (`shot_id.is_some()`) ALWAYS render as a normal toast card and never hijack Pill 2.
    pub fn standalone_toast(&self) -> Option<&Toast> {
        self.active_toast().filter(|t| t.shot_id.is_some() || self.cfg.alerts.anchor != NotifyAnchor::InPill)
    }
    /// How many additional notifications are queued to morph onto the same toast card.
    pub fn toast_more(&self) -> usize {
        self.toast_queue.len()
    }
    /// Active per-app scroll-to-volume OSD if not expired (`1.4s`).
    #[allow(dead_code)]
    pub fn active_app_vol_osd(&self) -> Option<&AppVolOsd> {
        let now = Instant::now();
        self.app_vol_osd.as_ref().filter(|o| o.until > now)
    }
    /// Unified ordered list of all active live activities (every active Call/Party, Recording,
    /// and every SMTC media session) so horizontal/vertical scroll & indicator dots cycle cleanly.
    pub fn live_activities(&self) -> Vec<LiveActivityEntry> {
        let mut out = Vec::new();
        let pill = self.activity_pill();
        let selected_key = self.active_call().map(|c| c.activity.key.as_str());
        for call in self.active_calls() {
            let is_cur = pill == Some(ActivityPill::Call)
                && selected_key.is_some_and(|k| k.eq_ignore_ascii_case(&call.activity.key));
            out.push(LiveActivityEntry {
                pick: ActivityPick::Call(call.activity.key.clone()),
                label: call.info.app.clone(),
                sub: call.info.detail.clone(),
                icon_key: call.activity.icon_key.clone(),
                active: is_cur,
            });
        }
        if let Some(rec) = self.active_recording() {
            out.push(LiveActivityEntry {
                pick: ActivityPick::Recording,
                label: rec.info.app.clone(),
                sub: rec.info.detail.clone(),
                icon_key: rec.activity.icon_key.clone(),
                active: pill == Some(ActivityPill::Recording),
            });
        }
        if let Some(t) = &self.track {
            if t.source_list.is_empty() {
                out.push(LiveActivityEntry {
                    pick: ActivityPick::Media(t.app.clone()),
                    label: os::media::source_label(&t.app),
                    sub: t.title.clone(),
                    icon_key: t.app.clone(),
                    active: pill == Some(ActivityPill::Media),
                });
            } else {
                for src in &t.source_list {
                    let is_cur = pill == Some(ActivityPill::Media) && src.id.eq_ignore_ascii_case(&t.app);
                    out.push(LiveActivityEntry {
                        pick: ActivityPick::Media(src.id.clone()),
                        label: src.label.clone(),
                        sub: if src.title.is_empty() { src.artist.clone() } else { src.title.clone() },
                        icon_key: src.id.clone(),
                        active: is_cur,
                    });
                }
            }
        }
        if !out.is_empty() && !out.iter().any(|e| e.active) {
            out[0].active = true;
        }
        out
    }
    /// Zero-based index of the currently focused entry inside `live_activities()`.
    #[allow(dead_code)]
    pub fn active_activity_index(&self) -> usize {
        self.live_activities().iter().position(|e| e.active).unwrap_or(0)
    }
    /// Active app identifier for the currently displayed `Island::Activity` (for vertical scroll volume).
    pub fn activity_audio_app(&self) -> Option<String> {
        match self.activity_pill()? {
            ActivityPill::Call => self.active_call().map(|c| {
                if !c.activity.exe.is_empty() {
                    c.activity.exe.clone()
                } else if !c.activity.aumid.is_empty() {
                    c.activity.aumid.clone()
                } else {
                    c.activity.key.clone()
                }
            }),
            ActivityPill::Recording => self.active_recording().map(|r| {
                if !r.activity.exe.is_empty() {
                    r.activity.exe.clone()
                } else {
                    r.activity.key.clone()
                }
            }),
            ActivityPill::Media => self.track.as_ref().map(|t| t.app.clone()),
        }
    }
    /// What the dedicated Live Activity pill (`Island::Activity`, right of Pill 2) displays.
    pub fn activity_pill(&self) -> Option<ActivityPill> {
        let has_call = self.active_call().is_some();
        let has_rec = self.active_recording().is_some();
        let has_media = self.track.is_some();
        match self.activity_focus {
            ActivityFocus::Call if has_call => return Some(ActivityPill::Call),
            ActivityFocus::Recording if has_rec => return Some(ActivityPill::Recording),
            ActivityFocus::Media if has_media => return Some(ActivityPill::Media),
            _ => {}
        }
        if has_call {
            Some(ActivityPill::Call)
        } else if has_rec {
            Some(ActivityPill::Recording)
        } else if has_media {
            Some(ActivityPill::Media)
        } else {
            None
        }
    }
    pub fn has_activity_pill(&self) -> bool {
        self.activity_pill().is_some()
    }
    /// Whether the dedicated animated AI Island should appear on the floating bar.
    pub fn has_ai_island(&self) -> bool {
        self.cfg.ai.show_island
            && (!self.ai_accounts_status.is_empty()
                || !self.accounts.is_empty()
                || self.ai_any_working
                || !self.cfg.ai.connections.is_empty())
    }
    /// Convert persisted non-secret mail account config (`cfg.mail.accounts` with legacy `cfg.feeds.mail`
    /// fallback) into platform `os::mail::Account` structs for multi-account IMAP/SMTP sync.
    pub fn mail_accounts(&self) -> Vec<os::mail::Account> {
        let to_provider = |s: &str| match s {
            "gmail" => Some(os::mail::Provider::Gmail),
            "outlook" => Some(os::mail::Provider::Outlook),
            "icloud" => Some(os::mail::Provider::ICloud),
            "yahoo" => Some(os::mail::Provider::Yahoo),
            "fastmail" => Some(os::mail::Provider::Fastmail),
            "proton" => Some(os::mail::Provider::Proton),
            "custom" => Some(os::mail::Provider::Custom),
            _ => None,
        };
        if !self.cfg.mail.accounts.is_empty() {
            return self
                .cfg
                .mail
                .accounts
                .iter()
                .filter(|a| a.enabled && !a.email.trim().is_empty())
                .map(|a| os::mail::Account {
                    email: a.email.clone(),
                    host: a.imap_host.clone(),
                    port: a.imap_port,
                    provider: to_provider(&a.provider),
                })
                .collect();
        }
        self.cfg
            .feeds
            .mail
            .iter()
            .filter(|a| !a.email.trim().is_empty())
            .map(|a| os::mail::Account {
                email: a.email.clone(),
                host: a.host.clone(),
                port: a.port,
                provider: to_provider(&a.provider),
            })
            .collect()
    }
    /// Display label for a Mail account email (uses user's custom label from `cfg.mail.accounts` if set).
    #[allow(dead_code)]
    pub fn mail_account_label(&self, email: &str) -> String {
        if let Some(m) = self.cfg.mail.accounts.iter().find(|a| a.email.eq_ignore_ascii_case(email)) {
            if !m.label.trim().is_empty() {
                return m.label.clone();
            }
        }
        email.split('@').next().unwrap_or(email).to_string()
    }
    /// Returns the live transfer to display in `Pill::Transfer` (active download/copy first, else recent completion within 6s).
    pub fn active_transfer(&self) -> Option<&os::downloads::LiveTransfer> {
        if let Some(t) = self.transfers.first() {
            return Some(t);
        }
        let now = Instant::now();
        self.completed_transfer.as_ref().filter(|(_, until)| *until > now).map(|(t, _)| t)
    }
    /// Returns the active Shelf Quick Action confirmation message if still within its 3.5s display window.
    #[allow(dead_code)]
    pub fn active_shelf_result(&self) -> Option<&str> {
        let now = Instant::now();
        self.shelf_result.as_ref().filter(|(_, until)| *until > now).map(|(s, _)| s.as_str())
    }
    /// What Pill 2 (the center Date pill) shows at rest.
    /// Live calls, screen recordings, and music live in the dedicated adjacent `Island::Activity` pill,
    /// and screenshots + non-`InPill` notifications ALWAYS live in their own screen-anchored `What::Toast` card.
    pub fn pill(&self) -> Pill {
        let now = Instant::now();
        let in_pill = self.cfg.alerts.anchor == NotifyAnchor::InPill;
        let toast = if in_pill {
            self.toast.as_ref().filter(|t| t.shot_id.is_none() && t.active(now)).map(|t| t.until)
        } else {
            None
        };
        if self.drag_over_shelf {
            Pill::Shelf
        } else if self.app_vol_osd.as_ref().is_some_and(|o| o.until > now) {
            Pill::AppVolume
        } else if self.volume_until.is_some_and(|t| t > now) {
            Pill::Volume
        } else if self.brightness_osd.is_some_and(|(_, t)| t > now) {
            Pill::Brightness
        } else if self.undo.as_ref().is_some_and(|u| u.active(now)) {
            Pill::Undo
        } else if toast.is_some() {
            Pill::Toast
        } else if self.code.as_ref().is_some_and(|c| c.until > now) {
            Pill::Code
        } else if self.cfg.alerts.live_transfers && self.active_transfer().is_some() {
            Pill::Transfer
        } else if self.timer.is_some() {
            Pill::Timer
        } else if !self.shelf.is_empty()
            || self.drop.incoming.is_some()
            || self.drop.last_received.as_ref().is_some_and(|(_, t)| *t > now)
        {
            Pill::Shelf
        } else if matches!(self.update.stage, Stage::Fetching(_) | Stage::Ready) || (self.update.newer().is_some() && !self.update_dismissed) {
            Pill::Update
        } else if let Some((start, title)) = self.next_event() {
            Pill::Next(start, title.into())
        } else if !self.busy_agents().is_empty() {
            Pill::Agents
        } else {
            Pill::Idle
        }
    }
    /// Active non-expired 4.5s delete Undo toast, if any.
    pub fn active_undo(&self) -> Option<&UndoToast> {
        let now = Instant::now();
        self.undo.as_ref().filter(|u| u.active(now))
    }
    /// Lazy icon lookup for a File Shelf path (stored in `shelf_icons` so clearing the shelf
    /// immediately releases 100% of shelf icon memory).
    #[allow(dead_code)]
    pub fn shelf_icon(&self, path: &str) -> Option<Rc<Bitmap>> {
        if path.is_empty() {
            return None;
        }
        if let Some(cached) = self.shelf_icons.borrow().get(path) {
            return cached.clone();
        }
        let preview_key = format!("preview:{path}");
        if let Some(bmp) = self.icon(&preview_key) {
            self.shelf_icons.borrow_mut().insert(path.to_string(), Some(bmp.clone()));
            return Some(bmp);
        }
        None
    }
    /// Add dropped file paths into `self.shelf` with deduplication and `SHELF_CAP` (32).
    /// Returns the number of newly added items.
    pub fn shelf_add_paths(&mut self, paths: Vec<PathBuf>, now: Instant) -> usize {
        let mut added = 0;
        for path in paths {
            let candidate = ShelfItem::from_path(self.shelf_next_id, path, now);
            let key = candidate.dedup_key();
            if key.is_empty() {
                continue;
            }
            if let Some(pos) = self.shelf.iter().position(|it| it.dedup_key() == key) {
                let mut existing = self.shelf.remove(pos);
                existing.added_at = now;
                self.shelf.insert(0, existing);
                continue;
            }
            self.shelf_next_id = self.shelf_next_id.wrapping_add(1).max(1);
            self.shelf.insert(0, candidate);
            added += 1;
        }
        if self.shelf.len() > SHELF_CAP {
            self.shelf.truncate(SHELF_CAP);
        }
        added
    }
    /// Add a dropped URL or text snippet into `self.shelf` with deduplication and `SHELF_CAP`.
    pub fn shelf_add_text(&mut self, text: String, now: Instant) -> usize {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return 0;
        }
        let candidate = ShelfItem::from_text(self.shelf_next_id, trimmed.to_string(), now);
        let key = candidate.dedup_key();
        if let Some(pos) = self.shelf.iter().position(|it| it.dedup_key() == key) {
            let mut existing = self.shelf.remove(pos);
            existing.added_at = now;
            self.shelf.insert(0, existing);
            return 0;
        }
        self.shelf_next_id = self.shelf_next_id.wrapping_add(1).max(1);
        self.shelf.insert(0, candidate);
        if self.shelf.len() > SHELF_CAP {
            self.shelf.truncate(SHELF_CAP);
        }
        1
    }
    /// Clear shelf icon cache & release backing memory whenever the File Shelf is empty.
    pub fn release_shelf_icons_if_empty(&mut self) {
        if self.shelf.is_empty() {
            let mut icons = self.shelf_icons.borrow_mut();
            for bmp in icons.values().flatten() {
                bmp.evict_gpu();
            }
            icons.clear();
            icons.shrink_to_fit();
        }
    }
    /// T3 Code, if it is installed.
    pub fn t3(&self) -> Option<&os::apps::App> {
        self.apps.iter().find(|a| a.name.starts_with("T3 Code"))
    }
    /// The agents that wait for the user, or else those at work, if that is of interest.
    pub fn busy_agents(&self) -> Vec<&Agent> {
        let all = || self.agents.iter().flatten();
        let waiting: Vec<_> = all().filter(|a| a.phase.waits()).collect();
        if waiting.is_empty() && self.cfg.alerts.agents == Agents::All {
            all().filter(|a| a.phase == Phase::Working).collect()
        } else {
            waiting
        }
    }
    /// Does a program want the user?
    pub fn alert(&self, t: &Task) -> bool {
        t.windows.iter().any(|w| self.attention.contains(w)) || !t.windows.is_empty() && self.t3().is_some_and(|a| a.id == t.id) && self.agents.iter().flatten().any(|a| a.phase.waits())
    }
    /// The first event starting within the hour, own ones included.
    fn next_event(&self) -> Option<(i64, &str)> {
        let events = self.events.iter().filter(|e| !e.all_day).map(|e| (e.start, e.title.as_str()));
        // Without a time they are kept at midnight.
        let own = self.own.iter().filter(|e| minutes(e.start) != 0).map(|e| (e.start, e.title.as_str()));
        events.chain(own).filter(|e| (self.now - 300..=self.now + 3600).contains(&e.0)).min_by_key(|e| e.0)
    }
    /// Events of one day, own ones included, in order: start, end, title, place, index of an own event.
    pub fn agenda(&self, day: Date) -> Vec<(i64, i64, String, String, Option<usize>)> {
        let (a, b) = (day.at(0), day.add(1).at(0));
        let mut v: Vec<_> = self
            .events
            .iter()
            .filter(|e| e.start < b && e.end.max(e.start + 1) > a)
            .map(|e| (if e.all_day { a } else { e.start }, if e.all_day { b } else { e.end }, e.title.clone(), e.place.clone(), None))
            .collect();
        v.extend(self.own.iter().enumerate().filter(|(_, e)| e.start >= a && e.start < b).map(|(i, e)| (e.start, e.start, e.title.clone(), String::new(), Some(i))));
        v.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
        v
    }
    /// Returns `true` when a notification has real visible content (not an empty/ghost shell entry).
    pub fn is_visible_note(n: &os::notify::Note) -> bool {
        !n.title.trim().is_empty() || !n.body.trim().is_empty()
    }
    /// Single source of truth for visible notifications displayed in `What::Notifications` and counted
    /// by the taskbar badge — filters out empty ghost notifications and any suppressed/dismissed IDs.
    pub fn visible_notifs(&self) -> Vec<&os::notify::Note> {
        self.notes.iter().filter(|n| Self::is_visible_note(n)).collect()
    }
    /// Single source of truth for the taskbar notification badge count (guaranteed `0` whenever the
    /// Notifications panel displays no notifications — never inflated by phantom/ghost entries or
    /// unviewed historical Mail inbox unread totals!).
    pub fn visible_notif_count(&self) -> usize {
        self.visible_notifs().len()
    }
    #[allow(dead_code)]
    pub fn unread(&self) -> usize {
        self.visible_notif_count()
    }
    /// Canonical grouping key for Notification Center app stacks (`aumid` / `app` lowercase).
    pub fn note_group_key(n: &os::notify::Note) -> String {
        if !n.aumid.trim().is_empty() {
            n.aumid.trim().to_ascii_lowercase()
        } else {
            n.app.trim().to_ascii_lowercase()
        }
    }
}

/// Returns `true` if `name` still looks like a raw executable path, AUMID, or reverse-DNS ID.
pub(crate) fn is_raw_app_id(name: &str) -> bool {
    let s = name.trim();
    if s.is_empty() || s.contains(":\\") || s.starts_with("\\\\") || s.contains('!') {
        return true;
    }
    let low = s.to_ascii_lowercase();
    if low.ends_with(".exe") || low.ends_with(".lnk") || low.ends_with(".url") {
        return true;
    }
    if s.contains('.') && !s.contains(' ') {
        let segs: Vec<&str> = s.split('.').collect();
        if segs.len() >= 2 && segs.iter().all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')) {
            return true;
        }
    }
    false
}

fn strip_internal_prefix(raw: &str) -> &str {
    for prefix in [
        crate::icons::FACE,
        "preview:",
        crate::icons::BIG,
        crate::icons::BRAND,
        crate::icons::MAIL_BRAND,
        "wall:",
        crate::icons::WALL_PRESET,
    ] {
        if let Some(rest) = raw.strip_prefix(prefix) {
            return rest;
        }
    }
    raw
}

fn strip_uwp_and_exe_noise(raw: &str) -> String {
    let mut s = strip_internal_prefix(raw.trim());
    if s.contains('\\') || s.contains('/') {
        s = s.rsplit(['\\', '/']).next().unwrap_or(s);
    }
    if let Some((head, _)) = s.split_once('!') {
        s = head;
    }
    // Strip UWP package family hash suffix (`_<13-char-alnum>`).
    if let Some((head, tail)) = s.rsplit_once('_') {
        if tail.len() == 13 && tail.bytes().all(|b| b.is_ascii_alphanumeric()) {
            s = head;
        }
    }
    let mut cur = s.trim().to_string();
    loop {
        let low = cur.to_ascii_lowercase();
        let stripped_ext = low
            .strip_suffix(".exe")
            .or_else(|| low.strip_suffix(".lnk"))
            .or_else(|| low.strip_suffix(".url"))
            .map(|r| r.len());
        if let Some(len) = stripped_ext {
            cur.truncate(len);
            continue;
        }
        if let Some((head, tail)) = cur.rsplit_once('.') {
            if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
                cur = head.to_string();
                continue;
            }
        }
        break;
    }
    cur
}

fn normalized_exe_stem(id: &str) -> Option<String> {
    let clean = strip_uwp_and_exe_noise(id);
    let leaf = clean.rsplit('.').next().unwrap_or(&clean).trim().to_ascii_lowercase();
    (leaf.len() >= 2 && leaf.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then_some(leaf)
}

fn known_app_display_name(key: &str) -> Option<&'static str> {
    match key.to_ascii_lowercase().as_str() {
        "powerpnt" => Some("PowerPoint"),
        "winword" => Some("Word"),
        "excel" => Some("Excel"),
        "outlook" | "olk" => Some("Outlook"),
        "onenote" => Some("OneNote"),
        "msaccess" => Some("Access"),
        "mspub" => Some("Publisher"),
        "visio" => Some("Visio"),
        "msteams" | "ms-teams" => Some("Microsoft Teams"),
        "msedge" => Some("Microsoft Edge"),
        "windowsterminal" | "wt" => Some("Terminal"),
        "explorer" => Some("File Explorer"),
        "code" => Some("Visual Studio Code"),
        _ => None,
    }
}

/// Pure fallback turning raw AUMIDs, reverse-DNS IDs, and `.exe` stems into clean user-facing app names.
pub fn prettify_app_id(id: &str) -> String {
    let clean = strip_uwp_and_exe_noise(id);
    if clean.is_empty() {
        return "App".to_string();
    }
    let last_seg = clean.rsplit('.').next().unwrap_or(&clean).trim();
    if let Some(known) = known_app_display_name(&clean).or_else(|| known_app_display_name(last_seg)) {
        return known.to_string();
    }
    let base = if clean.contains('.') { last_seg } else { clean.as_str() };
    let spaced_raw: String = base
        .chars()
        .map(|c| if c == '_' || c == '-' { ' ' } else { c })
        .collect();
    // Split CamelCase boundaries (`WindowsCalculator` -> `Windows Calculator`).
    let chars: Vec<char> = spaced_raw.chars().collect();
    let mut split = String::with_capacity(chars.len() + 4);
    for (i, &ch) in chars.iter().enumerate() {
        if i > 0 && ch.is_ascii_uppercase() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if prev.is_ascii_lowercase() || (prev.is_ascii_uppercase() && next_lower) {
                split.push(' ');
            }
        }
        split.push(ch);
    }
    let words: Vec<&str> = split.split_whitespace().collect();
    if words.is_empty() {
        return "App".to_string();
    }
    let out: Vec<String> = words
        .into_iter()
        .map(|w| {
            let has_upper = w.chars().any(|c| c.is_uppercase());
            let has_lower = w.chars().any(|c| c.is_lowercase());
            if !has_upper && has_lower {
                let mut cs = w.chars();
                match cs.next() {
                    Some(first) => first.to_uppercase().chain(cs).collect(),
                    None => String::new(),
                }
            } else if has_upper && !has_lower && w.len() >= 4 {
                let mut cs = w.chars();
                match cs.next() {
                    Some(first) => first.to_uppercase().chain(cs.flat_map(|c| c.to_lowercase())).collect(),
                    None => String::new(),
                }
            } else {
                w.to_string()
            }
        })
        .collect();
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_second_screen_shows_what_is_on_it() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        st.main = 1;
        for (hwnd, id, monitor) in [(10, "a", 1), (11, "a", 2), (12, "b", 1)] {
            st.wins.push(os::wins::Win { hwnd, title: "x".into(), aumid: id.into(), exe: String::new(), pid: 1, minimized: false, monitor });
            st.owner.insert(hwnd, id.into());
        }
        let task = |id: &str, windows: &[isize], pinned| Task { id: id.into(), windows: windows.to_vec(), pinned };
        st.tasks = vec![task("pin", &[], true), task("a", &[10, 11], false), task("b", &[12], false)];
        let shown = |st: &State, m| st.tasks_on(m).iter().map(|t| format!("{}{}", t.id, t.windows.len())).collect::<Vec<_>>().join(" ");
        let windows = |st: &State, id, m| st.windows_on(id, m).iter().map(|w| w.hwnd).collect::<Vec<_>>();
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a2 b1".into(), "pin0 a2 b1".into()));
        st.cfg.bar.apps_on = AppsOn::MainAndOwn;
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a2 b1".into(), "a1".into()));
        assert_eq!((windows(&st, "a", 1), windows(&st, "a", 2)), (vec![10, 11], vec![11]));
        assert_eq!(windows(&st, "b", 2), [12], "better the one elsewhere than a second one");
        st.cfg.bar.apps_on = AppsOn::Own;
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a1 b1".into(), "a1".into()));
        // With a single bar nothing may go missing.
        st.cfg.bar.all_screens = false;
        assert_eq!(shown(&st, 1), "pin0 a2 b1");
    }

    #[test]
    fn phantom_and_empty_notifications_never_inflate_badge_count() {
        let mut st = State::new(
            Config::default(),
            os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None },
        );
        // Empty ghost notifications (blank title + blank body) MUST yield visible count 0.
        st.notes.push(os::notify::Note {
            id: 1,
            app: "Windows".into(),
            aumid: "System".into(),
            title: "   ".into(),
            body: "\t\n".into(),
            at: 100,
            face: None,
            link: None,
        });
        assert_eq!(st.visible_notif_count(), 0);
        assert_eq!(st.unread(), 0);

        // Historical unread Mail messages in cache do NOT inflate `visible_notif_count()` when `st.notes` is empty.
        st.mail.messages.push(os::mail::Message {
            uid: 42,
            account: "ada@example.com".into(),
            folder: os::mail::MailFolder::Inbox,
            from_name: "Ada".into(),
            from_email: "ada@example.com".into(),
            subject: "Old mail".into(),
            snippet: "History".into(),
            at: 50,
            unread: true,
            starred: false,
        });
        assert_eq!(st.visible_notif_count(), 0);
        assert_eq!(st.unread(), 0);

        // Real notification increments count to 1, and clearing removes it cleanly to 0.
        st.notes.push(os::notify::Note {
            id: 2,
            app: "Mail".into(),
            aumid: "lumo:mail:ada@example.com:99".into(),
            title: "Ada".into(),
            body: "New message".into(),
            at: 200,
            face: None,
            link: None,
        });
        assert_eq!(st.visible_notif_count(), 1);
        assert_eq!(st.unread(), 1);
        st.notes.retain(|n| n.id != 2);
        assert_eq!(st.visible_notif_count(), 0);
        assert_eq!(st.unread(), 0);
    }
    #[test]
    fn a_holiday_lasts_all_day() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let d = Date::new(2026, 12, 24);
        st.events = vec![Event { title: "Holiday".into(), place: String::new(), start: d.at(0), end: d.add(2).at(0), all_day: true }];
        for day in [d, d.add(1)] {
            let v = st.agenda(day);
            assert_eq!((v.len(), v[0].0, v[0].1), (1, day.at(0), day.add(1).at(0)));
        }
        assert!(st.agenda(d.add(2)).is_empty());
    }
    #[test]
    fn the_pill_shows_events_of_your_own() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let d = Date::new(2026, 12, 24);
        let own = |title: &str, start| OwnEvent { title: title.into(), start };
        st.now = d.at(14 * 60 + 30);
        st.own = vec![own("Later", d.at(16 * 60)), own("Dentist", d.at(15 * 60))];
        assert_eq!(st.pill(), Pill::Next(d.at(15 * 60), "Dentist".into()));
        st.events = vec![Event { title: "Call".into(), place: String::new(), start: d.at(14 * 60 + 45), end: d.at(15 * 60), all_day: false }];
        assert_eq!(st.pill(), Pill::Next(d.at(14 * 60 + 45), "Call".into()));
        // Live calls & parties now occupy the dedicated adjacent Activity pill; Pill 2 stays Date/Events/InPill toast.
        let demo_activity = os::privacy::Activity {
            key: "xbox".into(),
            icon_key: "xbox".into(),
            pid: 0,
            exe: String::new(),
            aumid: String::new(),
            name: "Xbox Party".into(),
            kind: os::privacy::ActivityKind::Party,
            camera: false,
            screen: false,
        };
        st.live_call = Some(LiveCall {
            info: lumo_core::live::CallInfo {
                key: "xbox".into(),
                app: "Xbox Party".into(),
                detail: "In party".into(),
                kind: lumo_core::live::CallKind::Party,
                color: lumo_core::color::rgb(0x2ed573),
                camera: false,
            },
            activity: demo_activity,
            started: Instant::now(),
            dismissed: false,
            demo_until: None,
        });
        assert_eq!(st.activity_pill(), Some(ActivityPill::Call));
        st.cfg.alerts.live_calls = false;
        assert_eq!(st.activity_pill(), None);
        st.cfg.alerts.live_calls = true;
        st.live_call.as_mut().unwrap().dismissed = true;
        assert_eq!(st.activity_pill(), None);
        st.live_call.as_mut().unwrap().dismissed = false;
        let note = os::notify::Note { id: 1, app: "Xbox".into(), aumid: "Xbox".into(), title: "Party".into(), body: "Joined".into(), at: 1, face: None, link: None };
        st.toast = Some(Toast::new(note, Duration::from_secs(5), To::Sender));
        // Default anchor is BottomRight -> standalone toast, Pill 2 keeps upcoming event.
        assert!(st.standalone_toast().is_some());
        st.cfg.alerts.anchor = NotifyAnchor::InPill;
        assert!(st.standalone_toast().is_none());
        assert_eq!(st.pill(), Pill::Toast);
        st.toast = None;
        st.live_call = None;
        // One without a time is kept at midnight, and does not start then.
        st.now = d.at(23 * 60 + 30);
        st.own = vec![own("Birthday", d.add(1).at(0))];
        assert_eq!(st.next_event(), None);
    }
    #[test]
    fn simultaneous_calls_stay_independent_and_switch_cleanly() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let now = Instant::now();
        let mk = |key: &str, name: &str, kind: os::privacy::ActivityKind, ckind: lumo_core::live::CallKind, secs: u64| LiveCall {
            info: lumo_core::live::CallInfo {
                key: key.into(),
                app: name.into(),
                detail: "Connected".into(),
                kind: ckind,
                color: lumo_core::color::rgb(0x2ed573),
                camera: false,
            },
            activity: os::privacy::Activity {
                key: key.into(),
                icon_key: key.into(),
                pid: 0,
                exe: String::new(),
                aumid: String::new(),
                name: name.into(),
                kind,
                camera: false,
                screen: false,
            },
            started: now - Duration::from_secs(secs),
            dismissed: false,
            demo_until: None,
        };
        st.live_calls = vec![
            mk("xbox-party", "Xbox Party", os::privacy::ActivityKind::Party, lumo_core::live::CallKind::Party, 125),
            mk("discord-call", "Discord", os::privacy::ActivityKind::VoiceCall, lumo_core::live::CallKind::VoiceCall, 42),
        ];
        st.sync_focused_call();
        assert_eq!(st.active_calls().len(), 2);
        let acts = st.live_activities();
        assert_eq!(acts.len(), 2);
        assert_eq!(acts[0].pick, ActivityPick::Call("xbox-party".into()));
        assert_eq!(acts[1].pick, ActivityPick::Call("discord-call".into()));
        assert!(acts[0].active && !acts[1].active);
        assert_eq!(st.active_call().unwrap().activity.key, "xbox-party");

        // Switch focus to Discord without disturbing Xbox Party's independent timer.
        st.active_call_key = Some("discord-call".into());
        st.sync_focused_call();
        let acts = st.live_activities();
        assert!(!acts[0].active && acts[1].active);
        assert_eq!(st.active_call().unwrap().activity.key, "discord-call");
        assert!(st.active_calls()[0].elapsed_secs(now) >= 120);
        assert!(st.active_calls()[1].elapsed_secs(now) < 60);
    }

    #[test]
    fn toast_remaining_clamps_cleanly() {
        let note = os::notify::Note { id: 1, app: "Mail".into(), aumid: "Mail".into(), title: "Hi".into(), body: "Body".into(), at: 1, face: None, link: None };
        let t = Toast::new(note.clone(), Duration::from_secs(10), To::Sender);
        let (frac_now, left_now) = t.remaining(t.until - Duration::from_secs(5));
        assert!((frac_now - 0.5).abs() < 0.01 && left_now == Duration::from_secs(5));
        let (frac_end, left_end) = t.remaining(t.until + Duration::from_secs(2));
        assert_eq!(frac_end, 0.0);
        assert_eq!(left_end, Duration::ZERO);
        let zero = Toast::new(note.clone(), Duration::ZERO, To::Sender);
        assert_eq!(zero.remaining(Instant::now()).0, 0.0);

        // Hover-pause freezes remaining time and keeps the toast active until resumed.
        let mut h = Toast::new(note, Duration::from_secs(10), To::Sender);
        let mid = h.until - Duration::from_secs(4);
        assert!(h.pause(mid));
        assert!(!h.pause(mid));
        assert!(h.is_paused());
        let later = mid + Duration::from_secs(30);
        assert!(h.active(later));
        assert_eq!(h.remaining(later).1, Duration::from_secs(4));
        assert!(h.resume(later));
        assert!(!h.is_paused());
        assert_eq!(h.until, later + Duration::from_secs(4));
        assert!(!h.active(later + Duration::from_secs(5)));
    }

    #[test]
    fn screenshot_always_routes_to_standalone_toast_never_pill() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let n = os::notify::Note { id: 0, app: "Screenshot".into(), aumid: String::new(), title: "Screenshot".into(), body: "Copied".into(), at: 1, face: None, link: None };
        st.toast = Some(Toast::shot(42, n, Duration::from_secs(6)));
        // Even if the user selected `InPill`, screenshots stay in standalone `Slot::Toast` and never hijack Pill 2!
        for anchor in [NotifyAnchor::BottomRight, NotifyAnchor::InPill] {
            st.cfg.alerts.anchor = anchor;
            assert!(st.standalone_toast().is_some());
            assert_eq!(st.pill(), Pill::Idle);
        }
    }

    #[test]
    fn mail_delete_tombstones_block_inflight_sync_and_cross_folder_resurrection() {
        let mk = |uid: u32, folder: os::mail::MailFolder| os::mail::Message {
            account: "Me@Gmail.com".into(),
            uid,
            from_name: "Alice".into(),
            from_email: "alice@example.com".into(),
            subject: format!("Mail #{uid}"),
            snippet: "Hello".into(),
            at: 1_767_000_000 + uid as i64,
            unread: true,
            starred: uid == 10,
            folder,
        };
        let mut mail = MailState::default();
        mail.set_folder_messages(os::mail::MailFolder::Inbox, vec![mk(10, os::mail::MailFolder::Inbox), mk(11, os::mail::MailFolder::Inbox)]);
        mail.set_folder_messages(os::mail::MailFolder::Starred, vec![mk(10, os::mail::MailFolder::Starred)]);
        mail.set_folder_messages(os::mail::MailFolder::Sent, vec![mk(10, os::mail::MailFolder::Sent)]);
        let t0 = Instant::now();

        // Deleting UID 10 in Inbox immediately removes it from Inbox & Starred without touching Sent's UID space.
        mail.mark_deleted("me@gmail.com", os::mail::MailFolder::Inbox, &[10], t0);
        assert_eq!(mail.messages.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![11]);
        assert!(mail.messages_by_folder[&os::mail::MailFolder::Starred].is_empty());
        assert_eq!(mail.messages_by_folder[&os::mail::MailFolder::Sent].len(), 1);

        // An in-flight pre-delete Synced / FolderSynced or disk-cache reload MUST NOT resurrect UID 10!
        let stale_inbox = vec![mk(10, os::mail::MailFolder::Inbox), mk(11, os::mail::MailFolder::Inbox)];
        let kept_now = mail.filter_deleted_at(os::mail::MailFolder::Inbox, stale_inbox.clone(), t0 + Duration::from_secs(15));
        assert_eq!(kept_now.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![11]);
        let kept_starred = mail.filter_deleted_at(os::mail::MailFolder::Starred, vec![mk(10, os::mail::MailFolder::Starred)], t0 + Duration::from_secs(15));
        assert!(kept_starred.is_empty());
        // Calling `set_folder_messages` while tombstoned keeps UID 10 out of Inbox.
        mail.set_folder_messages(os::mail::MailFolder::Inbox, stale_inbox.clone());
        assert_eq!(mail.messages.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![11]);

        // Clearing tombstone on explicit IMAP failure lets subsequent sync recover truthfully.
        mail.clear_deleted("me@gmail.com", os::mail::MailFolder::Inbox, &[10]);
        let recovered = mail.filter_deleted_at(os::mail::MailFolder::Inbox, stale_inbox, t0 + Duration::from_secs(20));
        assert_eq!(recovered.len(), 2);
    }

    #[test]
    fn monochrome_default_and_per_part_palette_resolution() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        assert_eq!(st.pal.color_theme, ColorTheme::PureBlack);
        assert_eq!(st.palette_for(&What::Island(Island::Apps)).color_theme, ColorTheme::PureBlack);
        assert_eq!(st.palette_for(&What::Start).color_theme, ColorTheme::PureBlack);
        assert_eq!(st.palette_for(&What::Toast).color_theme, ColorTheme::PureBlack);

        // Apply Monochrome ONLY to Start, Ocean ONLY to Notifications.
        st.cfg.look.set_theme(ThemePart::Start, ColorTheme::Monochrome);
        st.cfg.look.set_theme(ThemePart::Notifications, ColorTheme::Ocean);
        assert_eq!(st.palette_for(&What::Start).color_theme, ColorTheme::Monochrome);
        assert_eq!(st.palette_for(&What::Start).accent, Color::WHITE);
        assert_eq!(st.palette_for(&What::Toast).color_theme, ColorTheme::Ocean);
        assert_eq!(st.palette_for(&What::Notifications).color_theme, ColorTheme::Ocean);
        assert_eq!(st.palette_for(&What::Island(Island::Apps)).color_theme, ColorTheme::PureBlack);
        assert_eq!(st.palette_for(&What::Quick(Quick::Main)).color_theme, ColorTheme::PureBlack);
    }

    #[test]
    fn shelf_deduplicates_caps_at_32_and_releases_icons_when_empty() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let t0 = Instant::now();
        // Adding duplicate paths (case-insensitive) promotes without duplicating.
        assert_eq!(
            st.shelf_add_paths(
                vec![
                    PathBuf::from(r"C:\Demo\Notes.txt"),
                    PathBuf::from(r"c:\demo\notes.txt"),
                    PathBuf::from(r"C:\Demo\Slide.pdf"),
                ],
                t0,
            ),
            2
        );
        assert_eq!(st.shelf.len(), 2);
        assert_eq!(st.pill(), Pill::Shelf);
        assert_eq!(st.shelf_add_text("https://example.com/a".into(), t0), 1);
        assert_eq!(st.shelf_add_text("https://example.com/a".into(), t0), 0);
        assert_eq!(st.shelf.len(), 3);

        // Enforces SHELF_CAP = 32 cleanly.
        let extra: Vec<PathBuf> = (0..40).map(|i| PathBuf::from(format!(r"C:\Demo\file_{i}.txt"))).collect();
        st.shelf_add_paths(extra, t0);
        assert_eq!(st.shelf.len(), SHELF_CAP);

        // Clearing shelf drops cached shelf icons cleanly.
        st.shelf_icons.borrow_mut().insert(r"C:\Demo\file_0.txt".into(), None);
        st.shelf.clear();
        st.release_shelf_icons_if_empty();
        assert!(st.shelf_icons.borrow().is_empty());
        assert_eq!(st.pill(), Pill::Idle);

        // Dragging over shelf highlights Pill::Shelf even when shelf is empty.
        st.drag_over_shelf = true;
        assert_eq!(st.pill(), Pill::Shelf);
        st.drag_over_shelf = false;

        // Active 4.5s Undo toast takes precedence over Idle & Shelf.
        st.undo = Some(UndoToast::new(UndoKind::Todos(vec![]), "Task deleted", t0));
        assert_eq!(st.pill(), Pill::Undo);
    }

    #[test]
    fn ai_island_visibility_vault_lock_and_multi_account_mail_filtering() {
        use lumo_core::config::{AiAccount, MailAccount, VaultAccount};
        use lumo_platform::mail::{MailFolder, Message};
        use lumo_platform::vault::VaultItem;

        let mut cfg = Config::default();
        cfg.ai.show_island = true;
        cfg.ai.connections.push(AiAccount {
            id: "copilot-1".into(),
            provider: AiProvider::Copilot,
            label: "GitHub Copilot".into(),
            handle: "@octocat".into(),
            auth: AiAuthKind::GitHubDevice,
            endpoint: String::new(),
            enabled: true,
        });
        cfg.mail.accounts.push(MailAccount {
            id: "work".into(),
            label: "Work".into(),
            email: "work@example.com".into(),
            provider: "imap".into(),
            imap_host: "imap.example.com".into(),
            imap_port: 993,
            smtp_host: String::new(),
            smtp_port: 587,
            enabled: true,
        });
        cfg.mail.accounts.push(MailAccount {
            id: "personal".into(),
            label: "Personal".into(),
            email: "me@example.com".into(),
            provider: "gmail".into(),
            imap_host: "imap.gmail.com".into(),
            imap_port: 993,
            smtp_host: String::new(),
            smtp_port: 587,
            enabled: true,
        });
        cfg.vault.accounts.push(VaultAccount {
            id: "bw-1".into(),
            provider: VaultProvider::Bitwarden,
            label: "Bitwarden".into(),
            email: "me@example.com".into(),
            server_url: String::new(),
            auth: VaultAuthKind::BitwardenPassword,
            enabled: true,
        });

        let mut st = State::new(cfg, os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        // AI island appears when show_island == true and an enabled connection exists.
        assert!(st.has_ai_island());
        st.cfg.ai.show_island = false;
        assert!(!st.has_ai_island());

        // Vault filtering & lock zeroization.
        st.vault.unlocked = true;
        st.vault.revealed_id = Some("i1".into());
        st.vault.items = vec![
            VaultItem {
                id: "i1".into(),
                account_id: "bw-1".into(),
                provider: os::vault::VaultProvider::Bitwarden,
                name: "GitHub".into(),
                username: "octocat".into(),
                password: "super-secret-password".into(),
                totp_secret: None,
                uris: vec!["https://github.com".into()],
                notes: String::new(),
                favorite: true,
            },
            VaultItem {
                id: "i2".into(),
                account_id: "pp-1".into(),
                provider: os::vault::VaultProvider::ProtonPass,
                name: "Proton".into(),
                username: "me@proton.me".into(),
                password: "proton-secret".into(),
                totp_secret: None,
                uris: vec!["https://proton.me".into()],
                notes: String::new(),
                favorite: false,
            },
        ];
        assert_eq!(st.vault.visible_items("").len(), 2);
        st.vault.active_account = Some("bw-1".into());
        assert_eq!(st.vault.visible_items("git").len(), 1);
        assert_eq!(st.vault.visible_items("proton").len(), 0);
        st.vault.lock();
        assert!(!st.vault.unlocked);
        assert!(st.vault.items.is_empty());
        assert!(st.vault.revealed_id.is_none());

        // Multi-account Mail filtering & label resolution.
        assert_eq!(st.mail_accounts().len(), 2);
        assert_eq!(st.mail_account_label("work@example.com"), "Work");
        let mk = |uid: u32, acc: &str| Message {
            uid,
            account: acc.into(),
            from_name: "Sender".into(),
            from_email: "s@example.com".into(),
            subject: format!("Sub {uid}"),
            snippet: String::new(),
            at: 100 + uid as i64,
            unread: true,
            starred: false,
            folder: MailFolder::Inbox,
        };
        st.mail.set_folder_messages(MailFolder::Inbox, vec![mk(1, "work@example.com"), mk(2, "me@example.com")]);
        assert_eq!(st.mail.visible_messages().len(), 2);
        st.mail.active_account = Some("work@example.com".into());
        assert_eq!(st.mail.visible_messages().iter().map(|m| m.uid).collect::<Vec<_>>(), vec![1]);
    }

    #[test]
    fn tray_icon_self_heals_and_app_name_never_leaks_prefix() {
        let mut st = State::new(
            Config::default(),
            os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None },
        );
        let px = os::image::Pixels { w: 16, h: 16, bgra: vec![200; 16 * 16 * 4] };
        let mut icon = os::tray::Icon::default();
        icon.tip = "Yapfast - Connected\nOnline".into();
        icon.image = Some(std::sync::Arc::new(px));
        st.tray = vec![icon];

        // Even if the icon cache was completely wiped or poisoned with None, `st.icon("tray:0")` self-heals
        // and NEVER pushes `"tray:0"` into `wanted`.
        st.icons.borrow_mut().insert("tray:0".into(), None);
        assert!(st.icon("tray:0").is_some(), "tray:0 should self-heal from live tray image");
        assert!(st.wanted.borrow().is_empty(), "tray:0 must never be queued for icons::load");

        st.icons.borrow_mut().clear();
        assert!(st.icon("tray:0").is_some(), "tray:0 should self-heal after full cache clear");

        // Fallback names never leak internal prefixes like `"tray:"` (`'T'`).
        assert_eq!(st.app_name("tray:0"), "Yapfast");
        assert_eq!(st.app_name("tray:99"), "App");
        assert_eq!(st.app_name("brand:claude"), "Claude");
    }

    #[test]
    fn prettify_app_id_cleans_office_uwp_reverse_dns_and_exe_paths() {
        let st = State::new(
            Config::default(),
            os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None },
        );
        assert_eq!(st.app_name("Microsoft.Office.POWERPNT.EXE.15"), "PowerPoint");
        assert_eq!(st.app_name("Microsoft.Office.POWERPNT.EXE"), "PowerPoint");
        assert_eq!(st.app_name("Microsoft.Office.WINWORD.EXE.15"), "Word");
        assert_eq!(st.app_name("me.paolino"), "Paolino");
        assert_eq!(st.app_name("yapfast"), "Yapfast");
        assert_eq!(st.app_name("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), "Windows Calculator");
        assert_eq!(st.app_name(r"C:\Program Files\App\yapfast.exe"), "Yapfast");
        assert_eq!(st.app_name("com.vendor.app"), "App");
        assert!(is_raw_app_id("Microsoft.Office.POWERPNT.EXE.15"));
        assert!(is_raw_app_id("me.paolino"));
        assert!(is_raw_app_id("yapfast.exe"));
        assert!(!is_raw_app_id("PowerPoint"));
        assert!(!is_raw_app_id("Visual Studio Code"));
    }
}
