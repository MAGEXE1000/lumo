//! The program: one thread that waits, hears what happened, changes the state and repaints
//! what the change touched. Between events it sleeps.
use crate::icons::FACE;
use crate::jobs::{self, Link, Loader, Msg, StatsAsk};
use crate::overlay::{in_the_middle, Overlay, Panel, Scene, Shown, Side, Slot};
use crate::state::*;
use crate::surface::{Place, Poke, LEAP};
use crate::update::Answer;
use crate::views::topic;
use crate::win::{self, Call, Ev};
use lumo_compose::{Bitmap, Gfx};
use lumo_core::agents::{Agent, Phase};
use lumo_core::color::Palette;
use lumo_core::config::{Agents, Config, DiskShows, Edge, Glass, Hide, Island, MailAccountCfg, MotionSpeed, MotionStyle, NotifyAnchor, Seat, Theme};
use lumo_core::edit::TextBox;
use lumo_core::i18n::tr;
use lumo_core::release::{Memory, News, Version};
use lumo_core::stash::StashKind;
use lumo_core::store::{self, KeptTimer};
use lumo_core::tray_menu::{self, Foreground, MenuFocus};
use lumo_core::usage::{self, Turn};
use lumo_core::{rect, Rect};
use lumo_motion::{Motion, Speed, Style};
use lumo_platform as os;
use lumo_platform::{audio, keys, media, net, notify, power, taskbar, tray, util, wins};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Things that happen at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    Minute,
    Second,
    Stats,
    /// Something the pill shows has run out.
    Pill,
    Windows,
    /// Is anything covering a screen?
    Look,
    Cover,
    Tip,
    /// The pointer left a preview.
    Unhover,
    /// Nothing has come of what was started.
    Passing,
    /// Put what was chosen where the user was writing.
    Paste,
    /// The picture of a screenshot reaches the pill.
    Land,
    /// What is being dragged hangs straight again.
    Level,
    Reveal,
    /// Is the window on the pointer still wanted there?
    Haul,
    /// Icons of what is being started hop again.
    Hop,
    Switcher,
    Apps,
    Files,
    Towns,
    Rescan,
    Weather,
    Calendars,
    Github,
    Limits,
    Agents,
    /// Is there a new version?
    Update,
    /// What an update has left behind can go.
    Clean,
    Save,
    Restyle,
    Display,
    Trim,
    /// Grace window after closing a panel/menu before auto-hide may retract the bar.
    Aside,
    /// Deferred window activation right as open-from-icon flight reaches target bounds.
    Activate,
    /// The second click of a double click on a tray icon did not come.
    TrayClick,
    /// Give a tray app time to take focus or finish exiting.
    TrayMenu,
    /// Leave hysteresis for Home Timer/To-do elastic hover so cursor movement never flickers.
    HomeLeave,
    /// Lightweight 16ms frame tick ONLY while Home's Timer/To-do `home_split` spring is moving (0% idle CPU).
    HomeAnim,
    /// Lightweight 14ms frame tick ONLY while Settings left tab rail is smoothly gliding (0% idle CPU).
    SettingsNavScroll,
    /// Live AI agent activity & usage limits poll (2s ONLY when `Island::Ai` is visible or open).
    AiStatus,
    /// Lightweight 120ms synced LRC line tracker ONLY while `What::Music` + `lyrics_open` + `playing` (0% idle CPU).
    Lyrics,
    /// 150 ms debounce before entering fullscreen/game auto-hide so transient switches never snap the bar.
    GameDebounce,
    /// Fires the `island_absorb_pulse` welcome bounce right as a `ClipDrop` copy droplet lands.
    ClipAbsorb,
    /// Polls GitHub Copilot OAuth Device Flow while `st.ai_device_flow` is active (cancelled immediately on finish).
    CopilotDevicePoll,
    /// Periodic idle auto-lock check for unlocked Password Vault (fires ONLY while `st.vault.unlocked`).
    VaultAutoLock,
    /// Clears the brief vault "Copied" confirmation hint and updates live TOTP countdown ONLY while `What::Vault` is open & unlocked.
    VaultTotp,
    /// Polls Coda Voice Mixer atomic meters at 30Hz ONLY while `What::Voice` is open (0% idle CPU).
    VoiceMeters,
    /// Smooth 60Hz dot-matrix storage division sweep ONLY while `What::Disk` is revealing (0% idle CPU).
    DiskReveal,
    /// Scheduled Caffeine (Keep Awake) timer expiration (0% idle CPU).
    Caffeine,
    /// Gentle 60s Bluetooth battery poll ONLY when `cfg.alerts.bt_battery_alerts` is enabled.
    BtBattery,
    /// Periodic background IMAP Mail poll (every 40s when any mail account is configured, even with Mail closed).
    MailPoll,
    /// Lazy Task Manager snapshot refresh ONLY while `What::Tasks` is open (0% idle CPU/RAM).
    Tasks,
    /// Lightweight ~30 FPS atmospheric weather animation tick ONLY while `What::Weather` is open.
    WeatherAnim,
    /// Short 280 ms handoff so the phone's full-screen monochrome ripple launches FIRST before the laptop bar morphs.
    DropArrive,
    /// Auto-dismisses the morphed `What::DropPreview` square back into `Island::Pill` when not hovered.
    DropPreviewClose,
}

struct TrayMenu {
    window: isize,
    pid: u32,
    input: isize,
    focus: MenuFocus,
}

/// After this many failures the taskbar comes back while we keep trying.
const GIVE_BACK: u32 = 3;
/// How long a login code is offered.
const CODE: Duration = Duration::from_secs(45);
/// How often to look for a new version, in milliseconds.
const LOOK: u64 = 6 * 60 * 60_000;

/// What must be written to disk.
#[derive(Default)]
pub struct Unsaved {
    pub config: bool,
    pub todos: bool,
    pub notes: bool,
    pub habits: bool,
    pub own: bool,
    pub stash: bool,
    pub screen: bool,
}

/// Something is being started. Until its window comes, the keyboard stays where it was, and that may be
/// with us. Windows lets the new window have it only sometimes: not after the next key, and that is
/// already the release of Enter; and not if a program hands the work to a copy that is running, as browsers do.
struct Passing {
    /// Who had the keyboard at the start, and who gets it back if nothing comes.
    holder: isize,
    before: isize,
    /// The windows that were open then.
    known: Vec<isize>,
}

pub struct Services {
    pub audio: Sender<audio::Cmd>,
    pub media: Sender<media::Cmd>,
    pub net: Sender<net::Cmd>,
    /// While something needs them.
    pub notes: Option<Sender<notify::Cmd>>,
    /// Lazily started only when Quick Settings / brightness / power schemes are accessed.
    pub light: Option<Sender<power::Cmd>>,
    pub power: Option<Sender<power::Pick>>,
    /// Lazily started only when telemetry widgets / Home / Memory are open.
    pub stats: Option<Sender<StatsAsk>>,
    /// Lazily started on first clipboard update (receives `(origin_x, origin_y)` desktop coords).
    pub clips: Option<Sender<(i32, i32)>>,
    pub loader: Loader,
    pub saver: jobs::Saver,
}
impl Services {
    pub fn notes(&self, c: notify::Cmd) {
        if let Some(to) = &self.notes {
            let _ = to.send(c);
        }
    }
}

/// How it was started.
#[derive(Clone, Copy, Default)]
pub struct Run {
    /// Beside the Windows taskbar: no keys taken, nothing hidden.
    pub trial: bool,
    /// Never take the keyboard; for automatic checks.
    pub hands_off: bool,
    /// Only on these screens: the first is bit 0. None of them means whatever the settings say.
    pub screens: u32,
}

pub struct App {
    pub gfx: Rc<Gfx>,
    pub st: State,
    pub motion: Motion,
    pub run: Run,
    pub link: Link,
    rx: Receiver<Msg>,
    host: isize,
    pub to: Services,
    pub screens: Vec<Overlay>,
    pub shown: Shown,
    pub dirty: u32,
    timers: Vec<(Tick, Instant)>,
    pub unsaved: Unsaved,
    lister: wins::Lister,
    walls: HashMap<isize, Rc<Bitmap>>,
    /// How full each limit was at the last look: account, limit, length.
    used_up: HashMap<(String, String, i64), f32>,
    /// When T3 Code last wrote something.
    agents_at: Option<(u64, std::time::SystemTime)>,
    // The pointer and the keyboard.
    pub hover: Option<(isize, Slot, Option<Place>)>,
    /// Where it is, on which input window.
    pub pointer: Option<(isize, f32, f32)>,
    /// Where the last event had it, on the desktop.
    pub last: (i32, i32),
    /// Cursor position when the switcher opened; hover selection waits until it moves.
    pub switch_cursor: Option<(i32, i32)>,
    /// Parts of a wheel step not used yet.
    pub turned: i32,
    pub turned_at: Option<Instant>,
    pub turned_target: String,
    pub vwheel_at: Option<Instant>,
    /// Horizontal wheel / precision touchpad swipe accumulator & gesture cooldown.
    pub hwheel_acc: i32,
    pub hwheel_at: Option<Instant>,
    pub hwheel_cooldown: Option<Instant>,
    pub grab: crate::input::Grab,
    pub focus_tray: bool,
    pub focus: Option<(isize, Slot, Place)>,
    /// What the place with the focus is called.
    pub focus_name: String,
    /// The last key pressed what has the focus, so the letter it makes is not for the field.
    pub key_used: bool,
    /// The panel was opened by pointing, so it leaves with the pointer and never takes the keyboard.
    pub soft: bool,
    /// Whose keyboard it was before a panel took it.
    pub before: isize,
    active: bool,
    tray_menu: Option<TrayMenu>,
    passing: Option<Passing>,
    // The world outside.
    /// Screens covered by something that is full screen, and those where a window reaches the bar.
    pub covered: Vec<isize>,
    reached: Vec<isize>,
    /// The screen where the pointer called the bar back.
    pub revealed: Option<isize>,
    pub game: bool,
    /// True while a native Windows shell overlay (e.g. native Start) holds foreground over a game.
    native_overlay: bool,
    visible: bool,
    /// The player whose sound moves the bars.
    listening: Option<String>,
    used: (String, i64),
    /// The last notification shown, and when.
    said: (String, Instant),
    /// How many times in a row the screens could not be set up.
    failed: u32,
    pub tray_click: Option<(usize, Instant)>,
    /// Apps being started, how many windows each had before, and how many hops are left.
    starting: Vec<(String, usize, u32)>,
    pub switch_all: Vec<isize>,
    // What was copied; see `clips`.
    pub pasting: Option<crate::clips::Pasting>,
    pub flight: Option<crate::clips::Flight>,
    pub shots: lumo_core::stash::ShotOffers,
    /// What Windows shows the volume in, and whether the pill does it instead.
    bubble: (isize, lumo_core::bubble::Bubble),
    /// The last version of a screenshot that is being drawn on.
    pub sketch: Option<u64>,
    /// What is being dragged into another program.
    pub taking: Option<crate::clips::Taking>,
    /// Bring what is selected into view after the next painting.
    pub reveal: bool,
    apps_at: Option<Instant>,
    /// How long to wait before each further look at them, the next one last.
    apps_again: Vec<u64>,
    /// About updates, from one run to the next.
    memory: Memory,
    /// The pins the order of the apps was made for.
    pins_were: Vec<String>,
    /// Post-panel-close grace window keeping the bar visible so closing menus never collapses it instantly.
    grace_until: Option<(isize, Instant)>,
    /// Active call target currently being polled for `You`/`Others` live meters (ONLY while Call panel is open).
    watching_call: Option<audio::CallTarget>,
    /// Last call target sent to the audio service for session mute/deafen tracking.
    call_target: Option<audio::CallTarget>,
    /// Account waiting to be saved to `config.toml` once `mail::connect_and_save_async` succeeds.
    pending_mail: Option<os::mail::Account>,
    /// Counter for cycling sample preview notifications from Settings.
    pub demo_toast_seq: u32,
    /// Pending second startup trim after initial icons and background messages settle.
    startup_trims: u8,
    /// Tiny bounded LRU of minimized window thumbnails (`<= 240px`, max 8 entries) for open-from-icon flight.
    min_shots: Vec<(isize, Rc<Bitmap>)>,
    /// Recent window animation timestamps to avoid double-triggering between bar click and WinEvent hooks.
    anim_dedup: HashMap<isize, Instant>,
    /// Window waiting ~115 ms to be activated right behind its open-from-icon flight visual.
    pub pending_activate: Option<(isize, Instant)>,
    /// Previous Windows `SPI_GETANIMATION` `iMinAnimate` value restored cleanly on exit.
    prev_min_anim: Option<bool>,
    /// Previous Do Not Disturb state before an active Space turned DND on.
    pub space_dnd_prev: Option<bool>,
    /// 150 ms debounce deadline before entering fullscreen/game auto-hide.
    game_debounce: Option<Instant>,
    /// Scheduled receiving-island absorption pulses `(monitor_id, island, fire_at)` for landing `ClipDrop`s.
    pub pending_clip_absorb: Vec<(isize, Island, Instant)>,
    /// Seen Inbox Mail `(account_lowercase, uid)` pairs so startup baseline never spams old emails,
    /// while newly arriving unread emails fire both a Lumo toast and a clickable Notification Center card!
    seen_mail_uids: HashSet<(String, u32)>,
    mail_seeded: bool,
    /// Lazy native Win32 Task Manager sampler (shared with async worker thread; `None` when closed).
    pub(crate) tasks_sampler: std::sync::Arc<std::sync::Mutex<Option<os::taskmgr::TaskMgrSampler>>>,
    /// In-flight guard so async Task Manager snapshots never pile up.
    tasks_sampling: bool,
    /// Monotonic synthetic notification ID generator for Lumo-originated Mail alerts (`0x7E00_0000+`).
    next_mail_note_id: u32,
    /// In-memory Lumo Mail notifications preserved across Windows `UserNotificationListener` snapshots
    /// until the user clicks or dismisses them (`(id, account, uid, Note)`).
    mail_notifs: Vec<(u32, String, u32, notify::Note)>,
    /// Seen Inbox Mail UIDs so initial sync never spams historical OTP emails into `Pill::Code`.
    seen_mail_otp_uids: HashSet<u32>,
    mail_otp_seeded: bool,
    /// Shell-side notification tombstones (30s TTL) so in-flight WinRT polls never boomerang dismissed items.
    pub(crate) note_tombstones: NoteTombstones,
    /// Brief deleted-clip re-capture guard against stray `WM_CLIPBOARDUPDATE` immediately after deletion.
    pub(crate) clip_delete_guard: crate::clips::ClipDeleteGuard,
    /// Event-driven browser download & Explorer copy watcher (`0%` idle CPU; `None` when disabled).
    transfer_watcher: Option<os::downloads::TransferWatcher>,
    /// On-demand local Wi-Fi Phone Drop server (`0%` idle CPU/RAM when off).
    pub(crate) drop_server: Option<os::airdrop::DropServer>,
    /// Shared Bluetooth battery tracker for Connect / LowBattery alerts.
    bt_tracker: std::sync::Arc<std::sync::Mutex<os::bt_battery::BtBatteryTracker>>,
    /// Active DirectComposition GPU Live Wallpaper host `(child_hwnd, LiveWallpaper)` (`< 2.5 MB` RAM, 0% CPU).
    live_wall: Option<(isize, lumo_compose::LiveWallpaper)>,
    /// True while Snipping Tool / Win+Shift+S overlay is active (temporarily drops topmost so Settings stays underneath).
    pub(crate) snipping: bool,
    /// Timestamp when Snipping Tool / Win+Shift+S closed so delayed clipboard copies stay silent (no flying bubbles).
    pub(crate) snipping_ended_at: Option<Instant>,
    /// Timestamp of the last launched `ClipDrop` droplet for 500 ms multi-format burst debouncing.
    pub(crate) last_clip_drop_at: Option<Instant>,
    /// Guards automatic self-update so each version is attempted at most once per session.
    auto_update_tried: Option<Version>,
    /// Short-lived queue staging Phone Drop arrivals behind the phone's ripple launch.
    pending_drop_arrivals: std::collections::VecDeque<PendingDropArrival>,
    /// Active native Lumo hardware screen recorder (`None` when not recording; 0% idle CPU).
    pub(crate) native_recorder: Option<os::recorder::NativeRecorder>,
    quit: bool,
}

enum PendingDropArrival {
    File { path: PathBuf, name: String },
    Text(String),
}

const NOTE_TOMBSTONE_TTL: Duration = Duration::from_secs(30);

type NoteSig = (String, String, String, i64);

fn note_sig(n: &notify::Note) -> NoteSig {
    (
        n.aumid.trim().to_ascii_lowercase(),
        n.title.trim().to_string(),
        n.body.trim().to_string(),
        n.at,
    )
}

#[derive(Default)]
pub(crate) struct NoteTombstones {
    dismissed_notes: HashMap<u32, Instant>,
    dismissed_note_sigs: Vec<(NoteSig, Instant)>,
    /// Set by `Clear all`: `(cleared_unix_secs, deadline)` so stale pre-clear polls never resurrect
    /// notifications while brand-new notifications arriving after Clear still show immediately.
    cleared_notes_until: Option<(i64, Instant)>,
}

impl NoteTombstones {
    pub fn dismiss(&mut self, id: u32, note: Option<&notify::Note>, now: Instant) {
        self.prune(now);
        if id != 0 {
            self.dismissed_notes.insert(id, now);
        }
        if let Some(n) = note {
            if n.id != 0 {
                self.dismissed_notes.insert(n.id, now);
            }
            let sig = note_sig(n);
            if !self.dismissed_note_sigs.iter().any(|(s, _)| *s == sig) {
                self.dismissed_note_sigs.push((sig, now));
            }
        }
    }

    pub fn clear_all(&mut self, existing: &[notify::Note], cleared_unix: i64, now: Instant) {
        self.prune(now);
        for n in existing {
            self.dismiss(n.id, Some(n), now);
        }
        self.cleared_notes_until = Some((cleared_unix, now + NOTE_TOMBSTONE_TTL));
    }

    pub fn is_suppressed(&self, n: &notify::Note, now: Instant) -> bool {
        if n.id != 0 && self.dismissed_notes.get(&n.id).is_some_and(|at| now.saturating_duration_since(*at) < NOTE_TOMBSTONE_TTL) {
            return true;
        }
        let sig = note_sig(n);
        if self.dismissed_note_sigs.iter().any(|(s, at)| *s == sig && now.saturating_duration_since(*at) < NOTE_TOMBSTONE_TTL) {
            return true;
        }
        if let Some((cleared_unix, until)) = self.cleared_notes_until {
            if now < until && n.at <= cleared_unix {
                return true;
            }
        }
        false
    }

    pub fn filter(&mut self, notes: &mut Vec<notify::Note>, new_ids: &mut Vec<u32>, now: Instant) {
        self.prune(now);
        notes.retain(|n| !self.is_suppressed(n, now));
        new_ids.retain(|id| notes.iter().any(|n| n.id == *id));
    }

    fn prune(&mut self, now: Instant) {
        self.dismissed_notes.retain(|_, at| now.saturating_duration_since(*at) < NOTE_TOMBSTONE_TTL);
        self.dismissed_note_sigs.retain(|(_, at)| now.saturating_duration_since(*at) < NOTE_TOMBSTONE_TTL);
        if self.cleared_notes_until.is_some_and(|(_, until)| now >= until) {
            self.cleared_notes_until = None;
        }
    }
}

pub fn file(name: &str) -> PathBuf {
    util::data_dir().join(name)
}

fn power_source_changed(before: Option<power::Battery>, after: Option<power::Battery>) -> bool {
    before.map(|b| (b.plugged, b.saver)) != after.map(|b| (b.plugged, b.saver))
}

impl App {
    pub fn new(run: Run) -> Result<App> {
        let _ = std::fs::create_dir_all(util::data_dir());
        let cfg = Config::load(&file("config.toml"));
        let look = util::system_look();
        win::register()?;
        let host = win::host()?;
        let (link, rx) = Link::new(host);
        let gfx = Gfx::new()?;
        gfx.shared.set_family(&cfg.look.font);
        let mut st = State::new(cfg, look);
        st.user = util::user_name();
        st.todos = store::load(&file("todos.json"));
        for (i, t) in st.todos.iter_mut().enumerate() {
            if t.id == 0 {
                t.id = i as u64 + 1;
            }
        }
        st.quick_notes = store::load(&file("notes.json"));
        st.habits = store::load(&file("habits.json"));
        st.active_note = st.quick_notes.first().map(|n| n.id);
        st.own = store::load(&file("events.json"));
        st.stash = crate::clips::load_stash();
        st.screen = store::load(&file("screen.json"));
        st.battery = power::battery();
        st.claude_ready = crate::install::claude_ready();
        st.autostart = crate::install::autostart();
        let to = Services {
            audio: audio::start(link.post(Msg::Sound)),
            media: media::start(link.post(Msg::Track), link.post(Msg::Players)),
            net: net::start(link.post(Msg::Net)),
            notes: st.cfg.reads_notifications().then(|| notify::start(link.post(Msg::Notes))),
            light: None,
            power: None,
            stats: None,
            clips: None,
            loader: Loader::new(&link),
            saver: jobs::Saver::new(&link),
        };
        let mut a = App {
            gfx,
            st,
            motion: Motion::default(),
            run,
            link,
            rx,
            host,
            to,
            screens: vec![],
            shown: Shown::default(),
            dirty: topic::ALL,
            timers: vec![],
            unsaved: Unsaved::default(),
            lister: wins::Lister::default(),
            walls: HashMap::new(),
            used_up: HashMap::new(),
            agents_at: None,
            hover: None,
            pointer: None,
            last: (0, 0),
            switch_cursor: None,
            key_used: false,
            turned: 0,
            turned_at: None,
            turned_target: String::new(),
            vwheel_at: None,
            hwheel_acc: 0,
            hwheel_at: None,
            hwheel_cooldown: None,
            grab: crate::input::Grab::None,
            focus_tray: false,
            focus: None,
            focus_name: String::new(),
            soft: false,
            before: 0,
            passing: None,
            active: false,
            tray_menu: None,
            covered: vec![],
            reached: vec![],
            revealed: None,
            game: false,
            native_overlay: false,
            visible: true,
            listening: None,
            used: (String::new(), util::now()),
            said: (String::new(), Instant::now()),
            failed: 0,
            tray_click: None,
            starting: vec![],
            switch_all: vec![],
            pasting: None,
            flight: None,
            shots: Default::default(),
            bubble: Default::default(),
            sketch: None,
            taking: None,
            reveal: false,
            apps_at: None,
            apps_again: vec![],
            memory: store::load(&crate::update::memory_file()),
            pins_were: vec![],
            grace_until: None,
            watching_call: None,
            call_target: None,
            pending_mail: None,
            demo_toast_seq: 0,
            startup_trims: 4,
            min_shots: Vec::new(),
            anim_dedup: HashMap::new(),
            pending_activate: None,
            prev_min_anim: None,
            space_dnd_prev: None,
            game_debounce: None,
            pending_clip_absorb: Vec::new(),
            seen_mail_uids: HashSet::new(),
            mail_seeded: false,
            tasks_sampler: std::sync::Arc::new(std::sync::Mutex::new(None)),
            tasks_sampling: false,
            next_mail_note_id: 0x7E00_0001,
            mail_notifs: Vec::new(),
            seen_mail_otp_uids: HashSet::new(),
            mail_otp_seeded: false,
            note_tombstones: NoteTombstones::default(),
            clip_delete_guard: crate::clips::ClipDeleteGuard::default(),
            transfer_watcher: None,
            drop_server: None,
            bt_tracker: std::sync::Arc::new(std::sync::Mutex::new(os::bt_battery::BtBatteryTracker::new())),
            live_wall: None,
            snipping: false,
            snipping_ended_at: None,
            last_clip_drop_at: None,
            auto_update_tried: None,
            pending_drop_arrivals: std::collections::VecDeque::new(),
            native_recorder: None,
            quit: false,
        };
        if !run.trial && !run.hands_off && a.st.cfg.look.window_anim {
            a.prev_min_anim = wins::set_system_minimize_anim(false);
        }
        a.tidy();
        if !run.hands_off && a.st.cfg.voice.enabled {
            a.start_voice_engine();
        }
        if !run.hands_off
            && (a.st.cfg.cursors.style != lumo_core::config::CursorStyle::System || a.st.cfg.cursors.cursor_problem)
        {
            let pack = os::cursors::CursorPack::from_core(a.st.cfg.cursors.style);
            let prob = a.st.cfg.cursors.cursor_problem;
            util::thread("cursors-boot", move || {
                let _ = os::cursors::apply_cursor_pack(pack, prob);
            });
        }
        if a.st.stash.forget_codes() {
            a.unsaved.stash = true;
            a.after(Tick::Save, 1000);
        }
        a.look();
        a.windows();
        a.build()?;
        // take_over reserves space after asking Explorer to hide its bar. Reserving it
        // in build would queue a strip helper per screen ahead of that request.
        a.take_over();
        // Everything else arrives while the bar is already there.
        wins::watch(a.link.post(Msg::Windows));
        os::privacy::watch(a.link.post(Msg::InUse));
        os::apps::watch(a.link.post(|()| Msg::AppsChanged));
        power::watch_brightness(a.link.post(Msg::Brightness));
        // Load only fast taskbar pins at startup; full UWP/Win32 app catalog loads lazily when Start opens!
        jobs::pins(&a.link);
        if !run.hands_off && a.st.cfg.alerts.live_transfers {
            a.start_transfer_watcher();
        }
        if !run.hands_off && a.st.cfg.drop.should_auto_start() {
            a.start_drop_background();
        }
        if !run.hands_off && a.st.cfg.alerts.bt_battery_alerts {
            a.after(Tick::BtBattery, 4_000);
        }
        if !run.hands_off && !a.st.mail_accounts().is_empty() {
            // Establish startup Mail baseline quickly, then poll every 40s in the background!
            a.after(Tick::MailPoll, 5_000);
        }
        if !run.hands_off && a.st.cfg.look.wallpaper.live {
            a.sync_live_wallpaper();
        }
        if a.needs_wallpaper() {
            a.wallpaper();
        }
        a.power();
        let now = Instant::now();
        a.at(Tick::Minute, now);
        a.at(Tick::Look, now);
        if let Some((town, cw)) = os::weather::load_cached(a.st.cfg.weather.town.as_ref()) {
            if a.st.cfg.weather.town.is_none() {
                a.st.cfg.weather.town = Some(town);
            }
            a.st.weather = Some(cw.full.clone());
            a.st.current_weather = Some(cw);
        }
        if a.st.cfg.home.weather
            || a.st.cfg.weather.town.is_some()
            || matches!(a.st.cfg.bar.idle, lumo_core::config::PillIdle::Weather | lumo_core::config::PillIdle::DateWeather)
        {
            a.at(Tick::Weather, now);
        }
        if !a.st.cfg.feeds.calendars.is_empty() {
            a.at(Tick::Calendars, now);
        }
        if !a.st.cfg.feeds.github.is_empty() {
            a.at(Tick::Github, now);
        }
        if a.st.cfg.bar.order.contains(&Island::Ai) {
            a.at(Tick::Limits, now);
            a.at(Tick::AiStatus, now);
        }
        if a.st.cfg.alerts.agents != Agents::Off {
            a.at(Tick::Agents, now);
        }
        // Reclaim startup allocations cleanly (T+0.6s, T+2.6s, T+4.6s, T+6.6s) to stay strictly < 20 MB RAM.
        a.after(Tick::Trim, 600);
        a.arrived();
        if !a.st.cfg.general.welcomed && !run.hands_off {
            a.open(What::Welcome(0), None, None);
        }
        Ok(a)
    }

    // Time.

    /// Do this at `when`; an earlier appointment is kept.
    pub fn at(&mut self, t: Tick, when: Instant) {
        match self.timers.iter_mut().find(|x| x.0 == t) {
            Some(x) => x.1 = x.1.min(when),
            None => self.timers.push((t, when)),
        }
    }
    pub fn after(&mut self, t: Tick, ms: u64) {
        self.at(t, Instant::now() + Duration::from_millis(ms));
    }
    /// Do this `ms` from now, however often it was asked for before.
    pub fn later(&mut self, t: Tick, ms: u64) {
        self.cancel(t);
        self.after(t, ms);
    }
    pub fn cancel(&mut self, t: Tick) {
        self.timers.retain(|x| x.0 != t);
    }
    pub fn waiting(&self, t: Tick) -> bool {
        self.timers.iter().any(|x| x.0 == t)
    }

    pub fn main_loop(&mut self) {
        while !self.quit {
            let next = self.settle();
            // The compositor sends what was changed from inside `GetMessageW`. Waiting in any
            // other way, however similar, leaves its changes lying around until something else happens.
            unsafe {
                let mut m = MSG::default();
                let due = next.is_some_and(|t| t <= Instant::now());
                if !due {
                    let ms = next.map_or(60_000, |t| t.saturating_duration_since(Instant::now()).as_millis().min(60_000) as u32 + 1);
                    SetTimer(Some(util::hwnd(self.host)), 1, ms, None);
                    if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                        self.quit = true;
                    }
                    // Without this the key that wakes us up types nothing.
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_QUIT {
                        self.quit = true;
                    }
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            while let Some(e) = win::next() {
                self.event(e);
            }
            self.link.awake();
            while let Ok(m) = self.rx.try_recv() {
                self.message(m);
            }
            let now = Instant::now();
            let due: Vec<Tick> = self.timers.iter().filter(|t| t.1 <= now).map(|t| t.0).collect();
            for t in due {
                self.cancel(t);
                self.tick(t);
            }
        }
        self.leave();
    }

    /// True while any toast, drag, exit morph, or animation tick is active (suppresses background trims).
    fn is_animating(&self) -> bool {
        !matches!(self.grab, crate::input::Grab::None)
            || self.st.toast.is_some()
            || self.screens.iter().any(|s| s.is_animating())
            || self.timers.iter().any(|(t, _)| matches!(t, Tick::WeatherAnim | Tick::VoiceMeters | Tick::HomeAnim | Tick::DiskReveal | Tick::SettingsNavScroll))
    }

    /// Repaint what changed and find out when something happens next.
    fn settle(&mut self) -> Option<Instant> {
        if self.dirty != 0 {
            let pure_panel_tick = self.shown.panel.is_some()
                && (self.dirty & !(topic::WEATHER | topic::SOUND | topic::STATS | topic::EDIT)) == 0;
            if !pure_panel_tick {
                self.aside();
            }
            let dirty = std::mem::take(&mut self.dirty);
            self.refresh(dirty);
        }
        let now = Instant::now();
        let mut next = None::<Instant>;
        for s in &mut self.screens {
            if let Some(t) = s.tick(now) {
                next = Some(next.map_or(t, |n| n.min(t)));
            }
        }
        self.timers.iter().map(|t| t.1).chain(next).min()
    }

    pub(crate) fn sync_drop_shelf(&self) {
        let Some(ref srv) = self.drop_server else { return };
        let files = self
            .st
            .shelf
            .iter()
            .filter_map(|it| {
                let p = it.path.as_ref()?;
                if it.is_dir || !p.is_file() {
                    return None;
                }
                Some(os::airdrop::SharedFile {
                    id: it.id,
                    name: it.name.clone(),
                    path: p.clone(),
                    size: it.size,
                })
            })
            .collect();
        srv.sync_shelf(files);
    }

    fn ensure_drop_pc_id(&mut self) -> String {
        let before = self.st.cfg.drop.pc_id.clone();
        let pc_id = self.st.cfg.drop.ensure_pc_id().to_string();
        if before != pc_id {
            self.unsaved.config = true;
            self.after(Tick::Save, 400);
        }
        pc_id
    }

    pub(crate) fn sync_drop_tokens(&self) {
        if let Some(ref srv) = self.drop_server {
            srv.set_paired_tokens(self.st.cfg.drop.paired_tokens());
        }
    }

    pub(crate) fn start_drop_background(&mut self) {
        if self.drop_server.is_some() {
            return;
        }
        let pc_id = self.ensure_drop_pc_id();
        let tokens = self.st.cfg.drop.paired_tokens();
        let link = self.link.clone();
        let cb: std::sync::Arc<dyn Fn(os::airdrop::DropEvent) + Send + Sync> =
            std::sync::Arc::new(move |ev| link.send(Msg::Drop(ev)));
        if let Ok(srv) = os::airdrop::DropServer::start(pc_id, tokens, false, cb) {
            self.st.drop.lan_ip = srv.lan_ip.clone();
            self.st.drop.port = srv.port;
            self.drop_server = Some(srv);
            self.sync_drop_shelf();
        }
    }

    pub(crate) fn stop_drop_if_idle(&mut self) {
        if !self.st.drop.active && !self.st.cfg.drop.should_auto_start() {
            if let Some(mut srv) = self.drop_server.take() {
                srv.stop();
            }
        }
    }

    pub(crate) fn start_drop(&mut self) {
        let pc_id = self.ensure_drop_pc_id();
        if let Some(ref mut srv) = self.drop_server {
            match srv.set_qr_open(true) {
                Ok(()) => {
                    let qr = lumo_core::qr::QrCode::encode(srv.url.as_bytes());
                    self.st.drop.active = true;
                    self.st.drop.url = srv.url.clone();
                    self.st.drop.pin = srv.pin.clone();
                    self.st.drop.lan_ip = srv.lan_ip.clone();
                    self.st.drop.port = srv.port;
                    self.st.drop.error = None;
                    self.st.drop.incoming = None;
                    self.st.drop.batch = None;
                    self.st.drop.qr = qr;
                    self.sync_drop_shelf();
                }
                Err(e) => {
                    self.st.drop.active = false;
                    self.st.drop.error = Some(e);
                }
            }
            self.dirty |= topic::VIEW | topic::PILL;
            return;
        }
        let tokens = self.st.cfg.drop.paired_tokens();
        let link = self.link.clone();
        let cb: std::sync::Arc<dyn Fn(os::airdrop::DropEvent) + Send + Sync> =
            std::sync::Arc::new(move |ev| link.send(Msg::Drop(ev)));
        match os::airdrop::DropServer::start(pc_id, tokens, true, cb) {
            Ok(srv) => {
                let qr = lumo_core::qr::QrCode::encode(srv.url.as_bytes());
                self.st.drop.active = true;
                self.st.drop.url = srv.url.clone();
                self.st.drop.pin = srv.pin.clone();
                self.st.drop.lan_ip = srv.lan_ip.clone();
                self.st.drop.port = srv.port;
                self.st.drop.error = None;
                self.st.drop.incoming = None;
                self.st.drop.batch = None;
                self.st.drop.qr = qr;
                self.drop_server = Some(srv);
                self.sync_drop_shelf();
            }
            Err(e) => {
                self.st.drop.active = false;
                self.st.drop.error = Some(e);
            }
        }
        self.dirty |= topic::VIEW | topic::PILL;
    }

    pub(crate) fn toggle_drop(&mut self) {
        if self.st.drop.active {
            self.st.drop.active = false;
            self.st.drop.incoming = None;
            self.st.drop.batch = None;
            self.st.drop.error = None;
            self.st.drop.qr = None;
            if self.st.cfg.drop.should_auto_start() {
                if let Some(ref mut srv) = self.drop_server {
                    let _ = srv.set_qr_open(false);
                }
            } else if let Some(mut srv) = self.drop_server.take() {
                srv.stop();
            }
            self.dirty |= topic::VIEW | topic::PILL;
        } else {
            self.start_drop();
        }
    }

    fn refresh(&mut self, dirty: u32) {
        let mut failed = false;
        let mut painted = false;
        for s in &mut self.screens {
            match s.refresh(&self.st, self.motion, &self.shown, dirty) {
                Ok(p) => painted |= p,
                Err(_) => failed = true,
            }
        }
        // Clear stale `What::Widget(Island::Apps)` if its overflow list emptied after layout settled
        // (e.g. clicking `...` while a Live Activity panel was open collapsed that panel and reclaimed room).
        if let Some(p) = self.shown.panel.as_ref().filter(|p| p.what == What::Widget(Island::Apps)) {
            if let Some(s) = self.screens.iter().find(|s| s.m.id == p.monitor) {
                if crate::views::bar::partition_app_entries(&self.st, s.ctx.monitor, s.ctx.apps).1.is_empty() {
                    self.shown.panel = None;
                }
            }
        }
        self.st.look_dir = 0;
        self.st.switch_dir = 0;
        self.st.page_swipe_dir = 0;
        // The graphics device can be taken away at any time: a driver update, a crash, sleep.
        if failed && self.gfx.recover() {
            for s in &mut self.screens {
                s.recover_thumbs();
            }
            self.restyle();
            for s in &mut self.screens {
                if let Ok(p) = s.refresh(&self.st, self.motion, &self.shown, topic::ALL) {
                    painted |= p;
                }
            }
        }
        // Defer ALL memory/GPU scratch trimming until animations settle so notification pop-ins,
        // panel opens, and live animations never incur synchronous Direct2D/heap stalls on Frame 0!
        if painted && !self.is_animating() {
            self.after(Tick::Trim, 2200);
        }
        let wanted: Vec<String> = self.st.wanted.borrow_mut().drain().collect();
        self.take_off();
        if std::mem::take(&mut self.reveal) {
            if let Some((n, slot)) = self.front() {
                let _ = self.screens[n].with(&self.st, self.motion, slot, |cx, s| {
                    let what = s.what.clone();
                    s.page.reveal(cx, &what)
                });
            }
        }
        if !wanted.is_empty() {
            self.thin_out();
        }
        for k in wanted {
            if k.starts_with("tray:") {
                continue;
            }
            // Remember that it is on its way, or it would be asked for with every repaint.
            if self.st.icons.borrow_mut().insert(k.clone(), None).is_none() {
                let window = self.st.tasks.iter().find(|t| t.id == k).and_then(|t| t.windows.first().copied());
                self.to.loader.load(k, window);
            }
        }
        self.check_focus();
        self.demand();
        crate::uia::publish(self);
    }

    /// Start and stop whatever costs something, depending on what is on show.
    fn demand(&mut self) {
        let bar = self.visible && !self.game && self.screens.iter().any(|s| s.side == Side::Here);
        let widget = match self.shown.panel.as_ref().map(|p| &p.what) {
            Some(What::Widget(i)) => Some(*i),
            _ => None,
        };
        let measured = |i: &Island| matches!(i, Island::Memory | Island::Cpu | Island::Disk | Island::Network);
        let home_open = self.shown.panel.as_ref().is_some_and(|p| p.what == What::Home);
        let stats = home_open || widget.is_some_and(|i| measured(&i)) || bar && self.st.cfg.bar.order.iter().any(measured);
        if stats && !self.waiting(Tick::Stats) {
            // Real numbers as soon as possible: the processor's load needs two looks.
            self.after(
                Tick::Stats,
                if self.st.cpu.len() < 2 {
                    250
                } else if widget.is_some() {
                    1000
                } else {
                    2000
                },
            );
        } else if !stats {
            self.cancel(Tick::Stats);
        }
        let want_ai_status = widget == Some(Island::Ai) || (bar && self.st.cfg.bar.order.contains(&Island::Ai));
        if want_ai_status && !self.waiting(Tick::AiStatus) {
            self.after(Tick::AiStatus, 2000);
        } else if !want_ai_status {
            self.cancel(Tick::AiStatus);
        }
        // The second hand: a running timer, a visible live call/recording, or a song that is being looked at.
        let music_view = self.shown.panel.as_ref().is_some_and(|p| matches!(p.what, What::Home | What::Music));
        let playing = self.st.track.as_ref().is_some_and(|t| t.playing);
        let running = self.st.timer.as_ref().filter(|t| t.paused.is_none()).map(|t| t.left());
        let keep_live = self.st.cfg.alerts.keep_live_visible;
        let live_shown = self.st.active_live().is_some()
            && (matches!(self.panel(), Some(What::Call | What::Home)) || self.screens.iter().any(|s| s.side.shows(Island::Activity, keep_live)));
        if let Some(left) = running {
            let ms = left.subsec_millis() as u64 + 2;
            self.after(Tick::Second, if ms > 990 || left.is_zero() { 1 } else { ms });
        } else if (live_shown && self.visible && !self.game) || (music_view && playing) {
            // Only arm when not already waiting so hover / 30Hz CallLevels never starve the 1s tick!
            if !self.waiting(Tick::Second) {
                let wait_ms = self.st.active_live().map_or(1000, |l| {
                    let rem = 1000 - (Instant::now().saturating_duration_since(l.started).subsec_millis() as u64);
                    rem.clamp(15, 1000)
                });
                self.after(Tick::Second, wait_ms);
            }
        } else {
            self.cancel(Tick::Second);
        }
        // Real-time `You` / `Others` peak meters run ONLY while the Call panel is open (zero idle polling).
        let want_call_watch = (self.panel() == Some(&What::Call))
            .then(|| self.st.active_call())
            .flatten()
            .filter(|c| c.demo_until.is_none())
            .map(|c| c.activity.call_target());
        if want_call_watch != self.watching_call {
            self.watching_call = want_call_watch.clone();
            match want_call_watch {
                Some(target) => audio::watch_call_levels(target, self.link.post(Msg::CallLevels)),
                None => {
                    audio::stop_call_levels();
                    if self.st.active_call().is_none_or(|c| c.demo_until.is_none()) {
                        self.st.call_levels = Default::default();
                    }
                }
            }
        }
        let want_lyrics_tick = self.panel() == Some(&What::Music)
            && self.st.lyrics_open
            && playing
            && self.st.lyrics.as_ref().is_some_and(os::lyrics::Lyrics::is_synced);
        if want_lyrics_tick && !self.waiting(Tick::Lyrics) {
            self.after(Tick::Lyrics, 100);
        } else if !want_lyrics_tick {
            self.cancel(Tick::Lyrics);
        }
        // When does what the pill or toast shows run out, or when does a copied code card collapse to compact?
        let now = Instant::now();
        let code_collapse = self.st.code.as_ref().and_then(|c| (!c.compact).then_some(c.copied_at? + Duration::from_millis(750)));
        let toast_end = self.st.toast.as_ref().filter(|t| !t.is_paused()).map(|t| t.until);
        let undo_end = self.st.undo.as_ref().map(|u| u.until);
        let demo_call_end = self
            .st
            .live_calls
            .iter()
            .filter_map(|c| c.demo_until)
            .min()
            .or_else(|| self.st.live_call.as_ref().and_then(|c| c.demo_until));
        let demo_rec_end = self.st.live_recording.as_ref().and_then(|c| c.demo_until);
        let bright_end = self.st.brightness_osd.map(|(_, t)| t);
        let app_vol_end = self.st.app_vol_osd.as_ref().map(|o| o.until);
        let transfer_end = self.st.completed_transfer.as_ref().map(|(_, t)| *t);
        let shelf_res_end = self.st.shelf_result.as_ref().map(|(_, t)| *t);
        let drop_res_end = self.st.drop.last_received.as_ref().map(|(_, t)| *t);
        let ends = [self.st.volume_until, app_vol_end, bright_end, undo_end, toast_end, self.st.code.as_ref().map(|c| c.until), code_collapse, self.st.shot.map(|s| s.until), demo_call_end, demo_rec_end, transfer_end, shelf_res_end, drop_res_end];
        if let Some(t) = ends.into_iter().flatten().filter(|t| *t > now).min() {
            self.cancel(Tick::Pill);
            self.at(Tick::Pill, t);
        }
        let keep_live = self.st.cfg.alerts.keep_live_visible;
        let has_wave = self.screens.iter().any(|s| s.has_wave(keep_live));
        let dance = self.visible && !self.game && playing && !self.motion.reduced && has_wave;
        let player = self.st.track.as_ref().filter(|_| dance).map(|t| t.app.clone());
        if player != self.listening {
            self.listening = player.clone();
            if let Some(app) = player {
                audio::listen(app, self.link.post(Msg::Levels));
            } else {
                audio::stop_listening();
                self.st.levels = [0.0; os::audio::BANDS];
                let time = if self.motion.reduced { Duration::from_millis(1) } else { Duration::from_millis(250) };
                for s in &self.screens {
                    s.levels(&[0.0; 5], time);
                }
            }
        }
    }

    fn tick(&mut self, t: Tick) {
        match t {
            Tick::Minute => {
                self.st.now = util::local_now();
                self.dirty |= topic::CLOCK | topic::AGENDA;
                self.power();
                self.screen_time();
                self.after(Tick::Minute, (60 - self.st.now.rem_euclid(60)) as u64 * 1000 + 20);
            }
            Tick::Second => {
                if self.st.timer.as_ref().is_some_and(|t| t.paused.is_none() && t.left().is_zero()) {
                    self.timer_done();
                }
                // `topic::TIMER` already refreshes Pill, Activity, Call, Home, and Tools without
                // needlessly re-rasterizing `Island::Status` every second.
                self.dirty |= topic::TIMER
                    | if self.shown.panel.as_ref().is_some_and(|p| matches!(p.what, What::Home | What::Music)) { topic::MEDIA } else { 0 };
            }
            Tick::Stats => {
                let widget = match self.shown.panel.as_ref().map(|p| &p.what) {
                    Some(What::Widget(i)) => Some(*i),
                    _ => None,
                };
                let home_open = self.shown.panel.as_ref().is_some_and(|p| p.what == What::Home);
                let bar = self.visible && !self.game && self.screens.iter().any(|s| s.side == Side::Here);
                let disk_bar = bar && self.st.cfg.bar.order.contains(&Island::Disk);
                let ask = StatsAsk {
                    disks: home_open || widget == Some(Island::Disk) || disk_bar,
                    disk_activity: widget == Some(Island::Disk) || disk_bar && self.st.cfg.bar.disk == DiskShows::Activity,
                    top: match widget {
                        Some(Island::Memory) => Some(true),
                        Some(Island::Cpu) => Some(false),
                        _ => None,
                    },
                };
                let tx = self.to.stats.get_or_insert_with(|| jobs::stats(&self.link));
                let _ = tx.send(ask);
            }
            Tick::Pill => {
                let now = Instant::now();
                if self.st.app_vol_osd.as_ref().is_some_and(|o| o.until <= now) {
                    self.st.app_vol_osd = None;
                }
                if self.st.brightness_osd.is_some_and(|(_, t)| t <= now) {
                    self.st.brightness_osd = None;
                }
                if self.st.undo.as_ref().is_some_and(|u| u.until <= now) {
                    self.expire_undo();
                }
                if self.st.completed_transfer.as_ref().is_some_and(|(_, t)| *t <= now) {
                    self.st.completed_transfer = None;
                }
                if self.st.shelf_result.as_ref().is_some_and(|(_, t)| *t <= now) {
                    self.st.shelf_result = None;
                    self.dirty |= topic::VIEW;
                }
                if self.st.drop.last_received.as_ref().is_some_and(|(_, t)| *t <= now) {
                    self.st.drop.last_received = None;
                    self.dirty |= topic::VIEW | topic::PILL;
                }
                if self.st.toast.as_ref().is_some_and(|t| !t.is_paused() && t.until <= now) {
                    self.advance_toast();
                }
                if let Some(c) = &mut self.st.code {
                    if c.until <= now {
                        self.st.code = None;
                        if self.soft && self.panel() == Some(&What::Code) {
                            self.close(false);
                        }
                    } else if c.copied && !c.compact && c.copied_at.is_some_and(|t| now >= t + Duration::from_millis(750)) {
                        c.compact = true;
                    }
                }
                let before_calls = self.st.live_calls.len();
                self.st.live_calls.retain(|c| !c.demo_until.is_some_and(|t| t <= now));
                if self.st.live_calls.len() != before_calls {
                    self.st.sync_focused_call();
                    if self.st.active_call().is_none() {
                        self.st.call_levels = Default::default();
                        if self.panel() == Some(&What::Call) && self.st.active_recording().is_none() {
                            self.close(false);
                        }
                    }
                } else if self.st.live_call.as_ref().is_some_and(|c| c.demo_until.is_some_and(|t| t <= now)) {
                    self.st.live_call = None;
                    self.st.call_levels = Default::default();
                    if self.panel() == Some(&What::Call) && self.st.active_recording().is_none() {
                        self.close(false);
                    }
                }
                if self.st.live_recording.as_ref().is_some_and(|c| c.demo_until.is_some_and(|t| t <= now)) {
                    self.st.live_recording = None;
                    if self.panel() == Some(&What::Call) && self.st.active_call().is_none() {
                        self.close(false);
                    }
                }
                self.shot_expires();
                self.dirty |= topic::PILL | topic::NOTES | topic::PRIVACY;
            }
            Tick::Paste => self.go_on_pasting(),
            Tick::Land => self.land(),
            Tick::Level => self.level(),
            Tick::Windows => {
                self.windows();
                self.look_around();
            }
            Tick::Passing => {
                if let Some(p) = self.passing.take() {
                    let ours = self.screens.iter().any(|s| s.input == p.holder);
                    if ours && wins::foreground() == p.holder && self.shown.panel.is_none() && wins::exists(p.before) {
                        wins::activate(p.before);
                    }
                }
            }
            Tick::Haul => self.haul(),
            Tick::Look => {
                if !self.visible {
                    self.after(Tick::Look, 4000);
                    return;
                }
                self.look_around();
                self.after(Tick::Look, 2000);
            }
            Tick::Cover => taskbar::cover_again(),
            Tick::Tip => self.show_tip(),
            Tick::Unhover => {
                if self.soft {
                    self.close(false);
                }
            }
            Tick::Reveal => {
                if let Some(s) = self.screens.iter().find(|s| s.side != Side::Here && !self.covered.contains(&s.m.id) && self.at_edge(s)) {
                    self.revealed = Some(s.m.id);
                    self.look_around();
                }
            }
            Tick::Hop => self.hop(),
            Tick::Switcher => self.open_switcher(),
            Tick::Apps => {
                self.apps_at = None;
                self.refresh_apps();
                if let Some(ms) = self.apps_again.pop() {
                    self.after(Tick::Apps, ms);
                }
            }
            Tick::Files => {
                let q = self.st.draft(Field::Search).trim().to_string();
                if self.st.cfg.search.files && q.chars().count() >= 2 {
                    jobs::files(&self.link, q);
                }
            }
            Tick::Towns => {
                let q = self.st.draft(Field::Town).trim().to_string();
                if q.chars().count() >= 2 {
                    jobs::towns(&self.link, &q);
                }
            }
            Tick::Rescan => {
                let cmd = match self.panel() {
                    Some(What::Quick(Quick::Wifi)) => net::Cmd::Scan,
                    Some(What::Quick(Quick::Bluetooth)) => net::Cmd::Devices,
                    _ => return,
                };
                let _ = self.to.net.send(cmd);
                self.after(Tick::Rescan, 10_000);
            }
            Tick::Weather => {
                jobs::weather(&self.link, self.st.cfg.weather.town.as_ref());
                self.after(Tick::Weather, 30 * 60_000);
            }
            Tick::Calendars => {
                let urls = self.st.cfg.feeds.calendars.clone();
                if !urls.is_empty() {
                    jobs::calendars(&self.link, urls);
                    self.after(Tick::Calendars, 30 * 60_000);
                }
            }
            Tick::Github => {
                if !self.st.cfg.feeds.github.is_empty() {
                    jobs::github(&self.link, &self.st.cfg.feeds.github);
                    self.after(Tick::Github, 60 * 60_000);
                }
            }
            Tick::Limits => {
                jobs::limits(&self.link, &self.st.cfg.ai);
                self.after(Tick::Limits, if self.st.cfg.bar.order.contains(&Island::Ai) { 60_000 } else { 600_000 });
            }
            Tick::Agents if self.st.cfg.alerts.agents != Agents::Off => {
                let now = lumo_platform::agents::root().and_then(|r| lumo_platform::agents::stamp(&r));
                if now != self.agents_at {
                    self.agents_at = now;
                    jobs::agents(&self.link);
                }
                self.after(Tick::Agents, 2000);
            }
            Tick::Agents => {
                (self.agents_at, self.st.agents) = (None, None);
                self.dirty |= topic::APPS | topic::PILL;
            }
            Tick::Update => {
                if self.st.cfg.general.updates && !self.st.update.busy() {
                    crate::update::look(&self.link);
                    self.after(Tick::Update, LOOK);
                }
            }
            Tick::Clean if self.st.update.busy() => {}
            Tick::Clean => crate::update::clean(),
            Tick::Save => self.save(),
            Tick::Restyle => self.restyle(),
            Tick::Display => {
                self.rebuild();
                if self.st.cfg.look.wallpaper.live {
                    self.sync_live_wallpaper();
                }
            }
            Tick::Trim => {
                if self.is_animating() {
                    self.after(Tick::Trim, 2000);
                } else if self.startup_trims > 0 {
                    self.reclaim_memory();
                    self.startup_trims -= 1;
                    self.after(Tick::Trim, 3000);
                } else {
                    let open = self.shown.panel.is_some() || self.shown.menu.is_some();
                    let (ws, priv_bytes) = util::process_memory();
                    let high = if !open && (ws > 16 * 1024 * 1024 || priv_bytes > 24 * 1024 * 1024) {
                        self.reclaim_memory();
                        true
                    } else if open && (ws > 18 * 1024 * 1024 || priv_bytes > 28 * 1024 * 1024) {
                        self.trim_while_open();
                        true
                    } else {
                        false
                    };
                    self.after(Tick::Trim, if open || high { 4500 } else { 15_000 });
                }
            }
            Tick::Aside => {
                let now = Instant::now();
                if let Some((m, until)) = self.grace_until {
                    if until <= now {
                        self.grace_until = None;
                        // If the pointer is still near/over the bar when grace ends, keep it up smoothly via `revealed`.
                        if self.screens.iter().any(|s| s.m.id == m && (self.near(s) || self.hover.is_some_and(|h| h.0 == s.input))) {
                            self.revealed = Some(m);
                            self.after(Tick::Look, 400);
                        }
                        self.aside();
                    }
                }
            }
            Tick::Activate => {
                if let Some((h, _)) = self.pending_activate.take() {
                    if wins::exists(h) {
                        self.anim_dedup.insert(h, Instant::now());
                        wins::activate(h);
                    }
                }
            }
            Tick::TrayClick => {
                self.tray_click = None;
                let ours = self.screens.iter().any(|s| s.input == wins::foreground());
                if !ours && !self.soft && self.tray_menu.is_none() && self.panel().is_some_and(|p| matches!(p, What::Quick(_))) {
                    self.close(false);
                }
            }
            Tick::TrayMenu => self.tray_foreground(true),
            Tick::HomeLeave => {
                if self.panel() == Some(&What::Home)
                    && !self.st.timer_presets_open
                    && self.st.field != Some(Field::Todo)
                    && (self.st.home_focus != HomeFocus::None || self.st.timer_expanded)
                {
                    self.st.home_focus = HomeFocus::None;
                    self.st.timer_expanded = false;
                    self.set_home_split(0.50);
                    self.dirty |= topic::VIEW | topic::TIMER;
                }
            }
            Tick::HomeAnim => {
                if self.panel() == Some(&What::Home) {
                    self.dirty |= topic::VIEW | topic::TIMER;
                    if !self.st.home_split.settled(Instant::now()) {
                        self.later(Tick::HomeAnim, 16);
                    }
                }
            }
            Tick::SettingsNavScroll => {
                if matches!(self.panel(), Some(What::Settings(_))) {
                    let diff = self.st.settings_tab_scroll_target - self.st.settings_tab_scroll;
                    if diff.abs() <= 0.45 {
                        self.st.settings_tab_scroll = self.st.settings_tab_scroll_target;
                    } else {
                        self.st.settings_tab_scroll += diff * 0.28;
                        self.later(Tick::SettingsNavScroll, 14);
                    }
                    self.dirty |= topic::VIEW;
                } else {
                    self.st.settings_tab_scroll_target = self.st.settings_tab_scroll;
                }
            }
            Tick::AiStatus => {
                let want = matches!(self.panel(), Some(What::Ai | What::Accounts | What::Widget(Island::Ai)))
                    || (self.visible && !self.game && (self.st.cfg.bar.order.contains(&Island::Ai) || self.st.cfg.ai.show_island));
                if want {
                    jobs::ai_status(&self.link);
                    let conns = self.st.cfg.ai.effective_connections();
                    if !conns.is_empty() {
                        jobs::poll_ai_accounts(&self.link, conns, false);
                    }
                    self.after(Tick::AiStatus, if self.st.ai_any_working { 2000 } else { 5000 });
                }
            }
            Tick::Lyrics => {
                if self.panel() == Some(&What::Music) && self.st.lyrics_open {
                    if let (Some(t), Some(l)) = (&self.st.track, &self.st.lyrics) {
                        let next_line = l.active_line(t.now());
                        if next_line != self.st.lyrics_line {
                            self.st.lyrics_line = next_line;
                            self.dirty |= topic::MEDIA;
                        }
                        if t.playing && l.is_synced() {
                            self.later(Tick::Lyrics, 100);
                        }
                    }
                }
            }
            Tick::GameDebounce => self.look_around(),
            Tick::ClipAbsorb => {
                let now = Instant::now();
                let mut due = Vec::new();
                self.pending_clip_absorb.retain(|&(mon, island, at)| {
                    if now >= at {
                        due.push((mon, island));
                        false
                    } else {
                        true
                    }
                });
                for (mon, island) in due {
                    if let Some(screen) = self.screens.iter().find(|s| s.m.id == mon) {
                        screen.absorb_pulse(island, self.motion);
                    }
                }
                if let Some(next) = self.pending_clip_absorb.iter().map(|x| x.2).min() {
                    self.at(Tick::ClipAbsorb, next);
                }
            }
            Tick::CopilotDevicePoll => {
                if let Some(df) = self.st.ai_device_flow.clone() {
                    jobs::copilot_device_poll(&self.link, df.account_id, df.label, df.device_code);
                }
            }
            Tick::VaultAutoLock => {
                if self.st.vault.unlocked {
                    let limit = Duration::from_secs(self.st.cfg.vault.lock_minutes.max(1) as u64 * 60);
                    if self.st.vault.last_activity.elapsed() >= limit {
                        self.lock_vault();
                    } else {
                        let left = limit.saturating_sub(self.st.vault.last_activity.elapsed());
                        self.after(Tick::VaultAutoLock, left.as_millis().clamp(1000, 60_000) as u64);
                    }
                }
            }
            Tick::VaultTotp => {
                let now = Instant::now();
                if self.st.vault.copied_hint.as_ref().is_some_and(|(_, t)| *t <= now) {
                    self.st.vault.copied_hint = None;
                }
                if self.panel() == Some(&What::Vault) && self.st.vault.unlocked {
                    self.dirty |= topic::VIEW;
                    self.later(Tick::VaultTotp, 1000);
                }
            }
            Tick::VoiceMeters => {
                if self.panel() == Some(&What::Voice) {
                    let meters = self
                        .st
                        .voice
                        .engine
                        .as_ref()
                        .map_or_else(os::voice::VoiceMeters::default, |e| e.meters());
                    self.st.voice_ptt_active = meters.ptt_active;
                    self.st.voice.meters = meters;
                    self.dirty |= topic::SOUND | topic::VIEW;
                    self.later(Tick::VoiceMeters, 33);
                } else {
                    self.st.voice_ptt_active = false;
                }
            }
            Tick::DiskReveal => {
                if self.panel() == Some(&What::Disk) {
                    let now = Instant::now();
                    let val = self.st.disk_reveal.value(now);
                    if val >= 0.998 || self.st.disk_reveal.settled(now) {
                        self.st.disk_reveal.set(1.0);
                    } else {
                        self.later(Tick::DiskReveal, 16);
                    }
                    self.dirty |= topic::VIEW;
                }
            }
            Tick::Caffeine => {
                if self.st.caffeine.active && self.st.caffeine.until.is_some_and(|t| t <= Instant::now()) {
                    self.set_caffeine(None);
                }
            }
            Tick::BtBattery => {
                if self.st.cfg.alerts.bt_battery_alerts && !self.run.hands_off {
                    jobs::bt_battery_poll(&self.link, std::sync::Arc::clone(&self.bt_tracker));
                    self.after(Tick::BtBattery, 60_000);
                }
            }
            Tick::MailPoll => {
                if !self.run.hands_off && !self.st.mail_accounts().is_empty() {
                    self.poll_mail_background();
                    self.after(Tick::MailPoll, 40_000);
                }
            }
            Tick::Tasks => {
                if matches!(self.panel(), Some(What::Tasks)) {
                    let ms = if self.st.tasks_mgr.snapshot.is_none() {
                        450
                    } else {
                        match self.st.tasks_mgr.tab {
                            TaskTab::Performance => 1500,
                            TaskTab::Processes | TaskTab::Details => 2500,
                            TaskTab::Services => 5000,
                            TaskTab::Startup => return,
                        }
                    };
                    self.refresh_tasks_snapshot();
                    self.after(Tick::Tasks, ms);
                }
            }
            Tick::WeatherAnim => {
                if matches!(self.panel(), Some(What::Weather)) && !self.motion.reduced {
                    let revealing = !self.st.weather_reveal.settled(Instant::now());
                    let dt_ms = if revealing { 16 } else { 40 };
                    self.st.weather_anim_t = (self.st.weather_anim_t + dt_ms as f32 * 0.001) % 600.0;
                    self.dirty |= topic::WEATHER;
                    self.later(Tick::WeatherAnim, dt_ms);
                }
            }
            Tick::DropArrive => {
                if let Some(arr) = self.pending_drop_arrivals.pop_front() {
                    let now = Instant::now();
                    let until = now + Duration::from_millis(4500);
                    let (msg, preview) = match arr {
                        PendingDropArrival::File { path, name } => {
                            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                            let path_str = path.to_string_lossy().to_string();
                            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
                            let is_img = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "avif" | "heic");
                            let msg = format!("{} {name}", tr("Received"));
                            self.st.drop.received_count += 1;
                            self.st.shelf_add_paths(vec![path], now);
                            let shelf_id = self.st.shelf.first().map(|it| it.id);
                            self.sync_drop_shelf();
                            if is_img {
                                self.st.wanted.borrow_mut().insert(format!("{}{}", crate::icons::BIG, path_str));
                                self.st.wanted.borrow_mut().insert(format!("preview:{path_str}"));
                            }
                            let kind = if is_img {
                                DropPreviewKind::Image(path_str)
                            } else {
                                DropPreviewKind::File { path: path_str, count: 1 }
                            };
                            (msg, DropPreview { name, size, kind, shelf_id, shown_at: now })
                        }
                        PendingDropArrival::Text(text) => {
                            let size = text.len() as u64;
                            let _ = os::clipboard::write(0, &os::clipboard::Clip::Text(text.clone()));
                            let msg = tr("Text copied from phone").to_string();
                            let preview = DropPreview {
                                name: msg.clone(),
                                size,
                                kind: DropPreviewKind::Text(text),
                                shelf_id: None,
                                shown_at: now,
                            };
                            (msg, preview)
                        }
                    };
                    if self.pending_drop_arrivals.is_empty() {
                        self.st.drop.incoming = None;
                        self.st.drop.batch = None;
                    } else {
                        self.after(Tick::DropArrive, 280);
                    }
                    self.st.drop_preview = Some(preview);
                    self.st.drop.last_received = Some((msg.clone(), until));
                    self.st.shelf_result = Some((msg.clone(), until));
                    self.revealed = Some(self.st.main);
                    if !self.game && (self.shown.panel.is_none() || self.panel() == Some(&What::DropPreview)) {
                        let from = self
                            .screens
                            .iter()
                            .find(|s| s.m.id == self.st.main)
                            .and_then(|s| s.island(Island::Pill))
                            .unwrap_or(rect(0.0, 0.0, 1.0, 1.0));
                        self.open_soft(What::DropPreview, self.st.main, from);
                        self.after(Tick::DropPreviewClose, 4200);
                    } else {
                        self.say("Drop", &msg);
                    }
                    self.dirty |= topic::VIEW | topic::PILL | topic::ICONS;
                }
            }
            Tick::DropPreviewClose => {
                if self.panel() == Some(&What::DropPreview) {
                    if matches!(self.hover, Some((_, Slot::Pop, _))) {
                        self.after(Tick::DropPreviewClose, 900);
                    } else {
                        // Keep `st.drop_preview` intact while collapsing so the preview stays crisp during the morph back!
                        self.close(false);
                    }
                }
            }
        }
    }

    // What the system says.

    fn event(&mut self, e: Ev) {
        match e {
            Ev::Active(h, on) => {
                if !self.screens.iter().any(|s| s.input == h) {
                    return;
                }
                self.active = on;
                if self.tray_menu.is_some() {
                    self.tray_foreground(false);
                    return;
                }
                // The first click on an icon may bring its program forward; the second one still needs the icon.
                if !on && self.tray_click.is_some() {
                    return;
                }
                // Win+Shift+S / Snipping Tool overlay takes focus transiently; drop topmost so Settings stays underneath!
                let fg = wins::foreground();
                self.sync_snipping(fg);
                if !on && wins::screenshot_overlay(fg) {
                    return;
                }
                // Clicking anywhere else closes what is open. If it is on another screen, the keyboard has only gone there.
                let here = |p: &Option<Panel>| p.as_ref().is_some_and(|p| self.screen(p.monitor).is_none_or(|s| s.input == h));
                // Click outside or switch to another app: close Settings, Welcome, Uninstall, and unpinned Task Manager cleanly.
                let keep_tasks = matches!(self.panel(), Some(What::Tasks)) && self.st.tasks_mgr.always_on_top;
                if !on && !self.soft && here(&self.shown.panel) && !keep_tasks {
                    self.close(false);
                } else if !on {
                    if here(&self.shown.menu) {
                        self.close_menu();
                    }
                    if keep_tasks {
                        // What is typed now goes elsewhere.
                        self.set_field(None);
                    }
                }
            }
            Ev::Shell(code, h) => self.shell(code, h),
            Ev::Clipboard => {
                if self.st.cfg.feeds.clipboard {
                    let origin = os::clipboard::copy_origin();
                    let tx = self.to.clips.get_or_insert_with(|| jobs::clips(&self.link));
                    let _ = tx.send(origin);
                }
            }
            Ev::Settings(what) => {
                // SPI_SETDESKWALLPAPER
                if what == 0x14 && self.needs_wallpaper() {
                    self.wallpaper();
                }
                let look = util::system_look();
                if look != self.st.look {
                    self.st.look = look;
                    self.look();
                    self.restyle();
                    if self.needs_wallpaper() {
                        self.wallpaper();
                    }
                }
                self.after(Tick::Display, 400);
            }
            Ev::Display => self.after(Tick::Display, 400),
            Ev::Resumed => {
                self.after(Tick::Display, 800);
                self.after(Tick::Minute, 0);
                for t in [Tick::Weather, Tick::Calendars, Tick::Github] {
                    self.later(t, 8000);
                }
                let _ = self.to.net.send(net::Cmd::Refresh);
                self.power();
                self.refresh_power();
            }
            Ev::Visible(on) => {
                self.screen_time();
                self.visible = on;
                self.update_live_wallpaper_pause();
                self.dirty |= topic::CLOCK;
            }
            Ev::Power => {
                if self.power() {
                    self.refresh_power();
                }
            }
            Ev::DeviceChange => {
                if self.st.cfg.alerts.bt_battery_alerts && !self.run.hands_off {
                    jobs::bt_battery_poll(&self.link, std::sync::Arc::clone(&self.bt_tracker));
                }
                if matches!(self.panel(), Some(What::Disk | What::Quick(_))) || !self.st.usb_drives.is_empty() {
                    jobs::usb_list(&self.link);
                }
            }
            Ev::Explorer => {
                // A new taskbar knows nothing about the old one, nor about our strips.
                if !self.run.trial {
                    taskbar::cover_again();
                }
                for s in &mut self.screens {
                    s.forget_strip();
                }
                if !self.game && !wins::game_running() {
                    self.reserve();
                }
                self.after(Tick::Cover, 1500);
            }
            Ev::Strip => {
                // Never fire ABM_SETPOS / SPI_SETWORKAREA during fullscreen games or covered screens.
                if !self.covered.is_empty() || self.game || wins::game_running() {
                    return;
                }
                for s in &mut self.screens {
                    s.check_strip(&self.st);
                }
            }
            Ev::Ending => {
                self.screen_time();
                self.save_sync();
            }
            Ev::Call(Call::Quit) => self.quit(),
            Ev::Call(Call::Show) => self.open(What::Settings(Page::General), None, None),
            Ev::Drop(h, files, text) => self.dropped(h, files, text),
            Ev::Drag(h, at) => self.dragged(h, at),
            Ev::Ask(h, n, a) => self.asked(h, n, a),
            e => self.input(e),
        }
    }

    fn shell(&mut self, code: u32, h: isize) {
        const ACTIVATED: [u32; 2] = [4, 0x8004];
        const FLASH: u32 = 0x8006;
        if code == FLASH && self.pass_to(h) {
            return;
        }
        if code == FLASH {
            if h != self.st.active && self.st.attention.insert(h) {
                self.dirty |= topic::APPS;
                if let Some(id) = self.st.owner.get(&h).cloned() {
                    self.poke(&id, Poke::Hop(LEAP));
                }
            }
            return;
        }
        if ACTIVATED.contains(&code) {
            self.sync_snipping(h);
            self.activated();
            let game_active = self.game || wins::game_running();
            let fs_mon = wins::fullscreen(h);
            for s in &self.screens {
                // NEVER fight HWND_TOPMOST against an active/fullscreen game, covered monitor,
                // or screenshot overlay, and let a tray app's own popup appear over Quick settings.
                if !game_active
                    && !self.snipping
                    && !self.covered.contains(&s.m.id)
                    && fs_mon != Some(s.m.id)
                    && !wins::screenshot_overlay(h)
                    && !self.tray_menu.as_ref().is_some_and(|menu| menu.input == s.input)
                {
                    s.raise();
                }
            }
        }
        self.after(Tick::Windows, 40);
    }
    /// Something is about to be started: its window is to have the keyboard.
    pub fn expect(&mut self) {
        let known = self.st.wins.iter().filter(|w| !w.minimized).map(|w| w.hwnd).collect();
        let holder = wins::foreground();
        self.passing = Some(Passing { holder, before: self.before, known });
        // Started from the bar, the keyboard is with another program, where somebody may go on typing.
        let ours = self.screens.iter().any(|s| s.input == holder);
        self.later(Tick::Passing, if ours { 15_000 } else { 5000 });
        wins::let_forward();
    }
    /// This is the window that was started, or one that wants to come forward and may not.
    fn pass_to(&mut self, h: isize) -> bool {
        let Some(p) = self.passing.take() else { return false };
        self.cancel(Tick::Passing);
        // Somebody else has the keyboard by now, most likely the right one.
        let still = wins::foreground() == p.holder && h != p.holder;
        if still {
            wins::activate(h);
        }
        still
    }
    /// Let the icon of an app feel something, wherever it can be seen.
    pub fn poke(&mut self, id: &str, p: Poke) {
        for s in self.screens.iter_mut().filter(|s| s.side == Side::Here) {
            let _ = s.with(&self.st, self.motion, Slot::Bar(Island::Apps), |cx, s| s.page.poke(cx, id, p));
        }
    }
    /// The icon hops until the app has a new window, or it takes too long.
    pub fn starts(&mut self, id: &str) {
        let had = self.open_windows(id);
        self.starting.retain(|s| s.0 != id);
        // An app that is open already may only come to the front.
        self.starting.push((id.into(), had, if had > 0 { 2 } else { 8 }));
        self.later(Tick::Hop, 0);
    }
    fn open_windows(&self, id: &str) -> usize {
        self.st.tasks.iter().find(|t| t.id == id).map_or(0, |t| t.windows.len())
    }
    fn hop(&mut self) {
        let mut list = std::mem::take(&mut self.starting);
        list.retain_mut(|(id, had, left)| {
            let on = *left > 0 && self.open_windows(id) <= *had;
            if on {
                *left -= 1;
                self.poke(id, Poke::Hop(LEAP));
            }
            on
        });
        self.starting = list;
        let time = self.motion.hop();
        if !self.starting.is_empty() && !time.is_zero() {
            self.after(Tick::Hop, time.as_millis() as u64 + 40);
        }
    }
    /// Another window came to the front.
    fn activated(&mut self) {
        let h = wins::root_owner(wins::foreground());
        if self.screens.iter().any(|s| s.input == h) || h == 0 {
            return;
        }
        if self.st.active != h {
            self.screen_time();
            self.st.active = h;
            self.st.attention.remove(&h);
            self.dirty |= topic::APPS;
        }
        if let Some(r) = wins::rect_of(h) {
            self.st.win_rects.insert(h, r);
        }
        self.used.0 = self.st.owner.get(&h).cloned().unwrap_or_default();
    }

    pub fn message(&mut self, m: Msg) {
        let st = &mut self.st;
        match m {
            Msg::Key(k) => self.key(k),
            Msg::Players(players) => {
                st.players = players;
                self.dirty |= topic::PLAYERS;
            }
            Msg::Track(t) => {
                let prev_key = st.track.as_ref().map(|x| (x.app.clone(), x.title.clone(), x.artist.clone(), x.kind));
                let next_key = t.as_ref().map(|x| (x.app.clone(), x.title.clone(), x.artist.clone(), x.kind));
                let new = t.as_ref().and_then(|t| t.cover.clone());
                match new {
                    Some(p) => {
                        if !st.cover.as_ref().is_some_and(|c| std::sync::Arc::ptr_eq(&c.0, &p)) {
                            let tint = lumo_core::color::accent(&p.rgba());
                            st.cover = Some((p.clone(), Bitmap::new(p.w, p.h, p.bgra.clone()), tint));
                        }
                    }
                    None => st.cover = None,
                }
                st.track = t;
                let changed = prev_key != next_key;
                if changed {
                    if self.panel() == Some(&What::Music) {
                        if self.st.lyrics_open {
                            self.request_lyrics();
                        }
                    } else if self.st.track.is_none() {
                        self.st.lyrics = None;
                        self.st.lyrics_line = None;
                        self.st.lyrics_key.clear();
                    }
                } else if self.panel() == Some(&What::Music) && self.st.lyrics_open {
                    if let (Some(tr_now), Some(l)) = (&self.st.track, &self.st.lyrics) {
                        self.st.lyrics_line = l.active_line(tr_now.now());
                    }
                }
                self.dirty |= topic::MEDIA;
            }
            Msg::Levels(v) => {
                let playing = st.track.as_ref().is_some_and(|t| t.playing);
                let Some(v) = active_levels(self.listening.is_some(), playing, v) else { return };
                st.levels = v;
                let flat = v == [0.0; os::audio::BANDS];
                let keep_live = st.cfg.alerts.keep_live_visible;
                for s in self.screens.iter().filter(|s| flat || s.has_wave(keep_live)) {
                    s.levels(&v, Duration::from_millis(60));
                }
            }
            Msg::CallLevels(levels) => {
                if self.shown.panel.as_ref().is_some_and(|p| p.what == What::Call) {
                    st.call_levels = levels;
                    st.sound.mic_muted = levels.mic_muted;
                    st.sound.call_muted = levels.call_muted;
                    self.dirty |= topic::PRIVACY;
                }
            }
            Msg::Background(items) => {
                st.background = items;
                self.dirty |= topic::TRAY | topic::VIEW;
            }
            Msg::Mail(ev) => self.on_mail(ev),
            Msg::Sound(s) => {
                // While a slider is being dragged it knows better.
                let mine = matches!(&self.grab, crate::input::Grab::Slide(Slide::Volume | Slide::App(_), ..));
                if let Some(osd) = s.app_osd.clone() {
                    if osd.seq > st.last_app_osd_seq {
                        st.last_app_osd_seq = osd.seq;
                        st.app_vol_osd = Some(AppVolOsd {
                            seq: osd.seq,
                            app: osd.app,
                            exe: osd.exe,
                            level: osd.level,
                            muted: osd.muted,
                            matched_app: osd.matched_app,
                            until: Instant::now() + Duration::from_millis(1400),
                        });
                        self.dirty |= topic::SOUND | topic::PILL;
                    }
                }
                if !mine && st.sound != s {
                    let turned = st.sound.device == s.device && (st.sound.volume, st.sound.muted) != (s.volume, s.muted);
                    st.sound = s;
                    self.dirty |= topic::SOUND;
                    if turned && self.bubble.1.volume(Instant::now()) {
                        self.instead_of_bubble();
                    }
                }
            }
            Msg::Net(n) => {
                if st.net != n {
                    st.net = n;
                    self.dirty |= topic::NET;
                }
            }
            Msg::Screens(v) => {
                if !matches!(&self.grab, crate::input::Grab::Slide(Slide::Brightness(_), ..)) {
                    st.screens = v;
                    self.dirty |= topic::SOUND;
                }
            }
            Msg::Brightness(ch) => {
                if !matches!(&self.grab, crate::input::Grab::Slide(Slide::Brightness(_), ..)) {
                    for s in st.screens.iter_mut().filter(|s| ch.monitor == 0 || s.monitor == ch.monitor) {
                        s.level = ch.level;
                    }
                    self.brightness_shown(ch.level);
                }
            }
            Msg::Schemes((mode, plans)) => {
                if (st.mode, &st.plans) != (mode, &plans) {
                    (st.mode, st.plans) = (mode, plans);
                    self.dirty |= topic::POWER;
                }
            }
            Msg::InUse(v) => {
                if st.in_use != v {
                    st.in_use = v;
                    self.sync_live_call();
                    self.dirty |= topic::PRIVACY | topic::PILL;
                }
            }
            Msg::Notes(e) => self.notes(e),
            Msg::Tray(e) => self.tray(e),
            Msg::Windows(wins::Change::List) => self.after(Tick::Windows, 40),
            Msg::Windows(wins::Change::MinimizeStart(h)) => {
                self.after(Tick::Windows, 40);
                if let Some((id, mon)) = self.owner_and_monitor(h) {
                    if self.animate_app_window(&id, h, mon, false) {
                        self.poke(&id, crate::surface::Poke::Dip);
                    }
                }
            }
            Msg::Windows(wins::Change::MinimizeEnd(h)) => {
                self.after(Tick::Windows, 40);
                if let Some((id, mon)) = self.owner_and_monitor(h) {
                    if self.animate_app_window(&id, h, mon, true) {
                        self.poke(&id, crate::surface::Poke::Hop(crate::surface::STEP));
                    }
                }
            }
            Msg::Windows(wins::Change::Foreground) => {
                self.tray_foreground(false);
                if self.game {
                    self.after(Tick::Windows, 40);
                }
            }
            Msg::Windows(wins::Change::Moved) => {
                let fg = wins::root_owner(wins::foreground());
                if fg != 0 {
                    if let Some(r) = wins::rect_of(fg) {
                        self.st.win_rects.insert(fg, r);
                    }
                }
                self.after(Tick::Look, 60);
            }
            Msg::Windows(wins::Change::Bubble(h)) => {
                self.bubble.0 = h;
                if self.bubble.1.window(Instant::now()) {
                    self.instead_of_bubble();
                }
            }
            Msg::Windows(wins::Change::Taskbar) => {
                if !self.run.trial {
                    taskbar::cover();
                    self.after(Tick::Cover, 300);
                }
            }
            Msg::Stats(s, top, mem_apps) => {
                st.cpu.push_back(s.cpu);
                st.traffic.push_back((s.down as f32, s.up as f32));
                while st.cpu.len() > 60 {
                    st.cpu.pop_front();
                }
                while st.traffic.len() > 60 {
                    st.traffic.pop_front();
                }
                st.stats = s;
                if let Some(t) = top {
                    st.top = t;
                }
                if let Some(m) = mem_apps {
                    st.memory_apps = m;
                }
                self.dirty |= topic::STATS;
            }
            Msg::TasksSnapshot(snap) => {
                self.tasks_sampling = false;
                if matches!(self.panel(), Some(What::Tasks)) {
                    self.st.tasks_mgr.snapshot = Some(snap);
                    self.dirty |= topic::VIEW;
                }
            }
            Msg::StartupApps(v) => {
                // Preload crisp high-res startup icons (`startup::icon`) into the bounded icon cache.
                let to_load: Vec<String> = v.iter().filter(|a| !a.icon_key.is_empty()).map(|a| a.icon_key.clone()).collect();
                st.startup_apps = v;
                st.startup_loaded_at = Some(Instant::now());
                for k in to_load {
                    if !st.icons.borrow().contains_key(&k) {
                        st.wanted.borrow_mut().insert(k);
                    }
                }
                self.dirty |= topic::STATS | topic::VIEW;
            }
            Msg::DiskSummary(summary) => {
                st.disk_summary = Some(summary);
                st.disk_loading = false;
                self.dirty |= topic::STATS | topic::VIEW;
            }
            Msg::DiskCleaned(report) => {
                st.disk_report = Some(report.clone());
                st.disk_clean_result = Some(report);
                st.disk_cleaning = false;
                self.dirty |= topic::STATS | topic::VIEW;
            }
            Msg::DiskBreakdown(breakdown, targets, summary) => {
                let first_targets = st.disk_targets.is_empty();
                st.disk_breakdown = Some(breakdown);
                st.disk_summary = Some(summary);
                if first_targets {
                    st.disk_target_selected = targets
                        .iter()
                        .filter(|t| t.default_checked)
                        .map(|t| t.id.clone())
                        .collect();
                    st.disk_selected = targets
                        .iter()
                        .filter(|t| t.default_checked)
                        .map(|t| t.kind)
                        .collect();
                }
                st.disk_targets = targets;
                st.disk_loading = false;
                if self.shown.panel.as_ref().is_some_and(|p| p.what == What::Disk) {
                    self.animate_disk_reveal();
                }
                self.dirty |= topic::STATS | topic::VIEW;
            }
            Msg::DiskCleanProgress(frac, label) => {
                st.disk_clean_progress = frac.clamp(0.0, 1.0);
                st.disk_clean_label = label;
                self.dirty |= topic::VIEW;
            }
            Msg::DiskCleanFinished(report) => {
                st.disk_clean_result = Some(report.clone());
                st.disk_report = Some(report);
                st.disk_cleaning = false;
                st.disk_clean_progress = 1.0;
                st.disk_clean_label.clear();
                self.dirty |= topic::STATS | topic::VIEW;
            }
            Msg::VoiceDevices(devices, apps) => {
                st.voice.devices = devices;
                st.voice.routable_apps = apps;
                self.dirty |= topic::VIEW;
            }
            Msg::NightLight(on) => {
                if st.night_light != on {
                    st.night_light = on;
                    self.dirty |= topic::POWER | topic::VIEW;
                }
            }
            Msg::OpenAppsCount(n) => {
                if st.open_apps_count != n {
                    st.open_apps_count = n;
                    self.dirty |= topic::VIEW;
                }
            }
            Msg::SettingsProbes { autostart, claude_ready, has_wallpaper_backup } => {
                if st.autostart != autostart || st.claude_ready != claude_ready || st.has_wallpaper_backup != has_wallpaper_backup {
                    st.autostart = autostart;
                    st.claude_ready = claude_ready;
                    st.has_wallpaper_backup = has_wallpaper_backup;
                    self.dirty |= topic::VIEW;
                }
            }
            Msg::Saved(ok) => {
                if !ok {
                    self.later(Tick::Save, 30_000);
                }
            }
            Msg::Copied(c) => self.copied(c),
            Msg::Dragged => self.drag_on(),
            Msg::Taken(yes) => self.taken(yes),
            Msg::Icon(k, p) => {
                let bmp = p.map(|p| Bitmap::new(p.w, p.h, p.bgra));
                let had_bmp = bmp.is_some();
                let dom = bmp.as_ref().and_then(|b| b.dominant_color());
                // Evict oldest non-pinned entries via true LRU only above generous browse cap (260 while
                // Start/Spaces/Memory/Startup is open; 140 otherwise) so Start/Spaces grids NEVER show
                // gray letter fallbacks, while idle RAM stays strictly < 20 MB on `reclaim_memory()`.
                let browsing = matches!(
                    self.shown.panel.as_ref().map(|p| &p.what),
                    Some(What::Start | What::Spaces | What::EditSpace | What::Widget(Island::Memory) | What::Settings(_))
                );
                let limit = if browsing { 260 } else { 140 };
                {
                    let mut icons = st.icons.borrow_mut();
                    let mut lru = st.icon_lru.borrow_mut();
                    let mut cols = st.icon_colors.borrow_mut();
                    if icons.len() >= limit {
                        let mut protected: std::collections::HashSet<String> = st.tasks.iter().map(|t| t.id.clone()).collect();
                        protected.extend(st.taskbar_pins.iter().cloned());
                        protected.extend(st.cfg.bar.icons.values().cloned());
                        let mut victims: Vec<(u64, String)> = icons
                            .iter()
                            .filter(|(key, val)| {
                                // Never evict tray icons, taskbar apps, or still-in-flight `None` slots!
                                !key.starts_with("tray:") && !protected.contains(*key) && val.is_some()
                            })
                            .map(|(key, _)| (lru.get(key).copied().unwrap_or(0), key.clone()))
                            .collect();
                        victims.sort_unstable_by_key(|(t, _)| *t);
                        let drop_n = (icons.len() + 1).saturating_sub(limit).max(16);
                        for (_, old_k) in victims.into_iter().take(drop_n) {
                            icons.remove(&old_k);
                            lru.remove(&old_k);
                            cols.remove(&old_k);
                        }
                    }
                    // Always record the resolved slot (`Some` or `None`) so missing-icon apps never
                    // spin in an infinite reload/repaint loop.
                    let t = st.icon_tick.get().wrapping_add(1);
                    st.icon_tick.set(t);
                    lru.insert(k.clone(), t);
                    cols.insert(k.clone(), dom);
                    icons.insert(k, bmp);
                }
                if had_bmp {
                    self.dirty |= topic::ICONS;
                    if self.shown.panel.is_none() {
                        self.after(Tick::Trim, 400);
                    }
                }
            }
            Msg::Apps(v) => {
                if st.apps == v {
                    return;
                }
                let gone: Vec<String> = st.apps.iter().map(|a| a.id.clone()).filter(|id| !v.iter().any(|a| a.id == *id)).collect();
                {
                    let mut icons = st.icons.borrow_mut();
                    for id in &gone {
                        icons.remove(id);
                    }
                    // Retry previously missing icons once when the full app catalog arrives.
                    icons.retain(|_, v| v.is_some());
                }
                if !gone.is_empty() {
                    self.dirty |= topic::ICONS;
                }
                st.apps = v;
                self.resolve_default_spaces();
                self.mend_pins();
                self.windows();
                self.refresh_search();
                self.dirty |= topic::APPS | topic::SEARCH;
                self.after(Tick::Trim, 500);
            }
            Msg::AppsChanged => {
                if self.apps_at.is_some() || self.shown.panel.as_ref().is_some_and(|p| p.what == What::Start) {
                    self.apps_changed(1200);
                }
            }
            Msg::Uninstalled(_, name, Err(e)) => self.say(&format!("{}: {name}", tr("That did not work")), &e),
            Msg::Uninstalled(id, name, Ok(())) => {
                self.finish_app_uninstall(&id, &name, 0);
            }
            Msg::Uninstall(ev) => {
                match ev {
                    os::uninstall::UninstallEvent::Plan(plan) => {
                        if let Some(u) = self.st.uninstall.as_mut().filter(|u| u.app_id == plan.app_id) {
                            u.app_name = plan.app_name.clone();
                            u.plan = Some(plan);
                            u.inspecting = false;
                            u.detail.clear();
                        }
                    }
                    os::uninstall::UninstallEvent::Progress { app_id, stage, detail } => {
                        if let Some(u) = self.st.uninstall.as_mut().filter(|u| u.app_id == app_id) {
                            u.stage = stage;
                            u.detail = detail;
                        }
                    }
                    os::uninstall::UninstallEvent::Finished(report) => {
                        let app_name = self
                            .st
                            .uninstall
                            .as_ref()
                            .filter(|u| u.app_id == report.app_id)
                            .map(|u| u.app_name.clone())
                            .unwrap_or_else(|| self.st.app_name(&report.app_id));
                        if let Some(u) = self.st.uninstall.as_mut().filter(|u| u.app_id == report.app_id) {
                            u.running = false;
                            u.inspecting = false;
                            u.stage = if report.ok { os::uninstall::UninstallStage::Done } else { os::uninstall::UninstallStage::Failed };
                            u.detail = report.message.clone();
                            u.report = Some(report.clone());
                        }
                        if report.ok {
                            self.finish_app_uninstall(&report.app_id, &app_name, report.freed_bytes);
                        }
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Msg::Pins(v) => {
                st.taskbar_pins = v.iter().map(|p| p.id.clone()).collect();
                st.shortcuts = v;
                self.mend_pins();
                self.windows();
                self.after(Tick::Trim, 500);
            }
            Msg::Name(exe, name) => {
                let clean = name.trim();
                if !clean.is_empty()
                    && !clean.eq_ignore_ascii_case(&exe)
                    && !crate::state::is_raw_app_id(clean)
                {
                    st.names.insert(exe, clean.to_string());
                    self.dirty |= topic::APPS | topic::STATS;
                }
            }
            Msg::Recent(v) => {
                st.recent = v;
                self.dirty |= topic::SEARCH;
            }
            Msg::Files(q, v) => {
                if st.draft(Field::Search).trim() == q {
                    st.results.retain(|h| !matches!(h.icon, IconRef::File(_)));
                    st.results.extend(v.iter().map(crate::search::file_hit));
                    crate::search::sort(&mut st.results);
                    self.dirty |= topic::SEARCH;
                }
            }
            Msg::Weather(w) => match w {
                Some((town, cw)) => {
                    let auto_saved = if st.cfg.weather.town.is_none() {
                        st.cfg.weather.town = Some(town);
                        true
                    } else {
                        false
                    };
                    st.weather = Some(cw.full.clone());
                    st.current_weather = Some(cw);
                    if auto_saved {
                        self.unsaved.config = true;
                        self.after(Tick::Save, 1500);
                    }
                    self.dirty |= topic::WEATHER | topic::PILL | topic::VIEW;
                }
                // Retry swiftly (8s) when no cached weather is shown yet; otherwise every 60s.
                None => {
                    let wait = if st.current_weather.is_none() { 8_000 } else { 60_000 };
                    self.later(Tick::Weather, wait);
                }
            },
            Msg::Towns(v) => {
                st.towns = v;
                self.dirty |= topic::VIEW;
            }
            Msg::Events(v) => {
                st.events = v;
                self.dirty |= topic::AGENDA;
            }
            Msg::Github(v) => {
                st.github = v;
                self.dirty |= topic::GITHUB;
            }
            Msg::Limits(accounts, found) => {
                if st.found.codex_since != found.codex_since {
                    // A new account's lower usage is not a reset of the previous plan.
                    self.used_up.retain(|(id, _, _), _| id != "codex");
                }
                if st.accounts != accounts || st.found != found {
                    (st.accounts, st.found) = (accounts, found);
                    self.dirty |= topic::LIMITS;
                }
                self.limits();
            }
            Msg::Release(a) => self.newest(a),
            Msg::Fetched(v) => {
                if st.update.busy() {
                    st.update.stage = Stage::Fetching(v);
                    self.dirty |= topic::UPDATE | topic::PILL;
                }
            }
            Msg::Updated(Ok(())) => {
                st.update.stage = Stage::Ready;
                self.dirty |= topic::UPDATE | topic::PILL;
                self.keep_timer();
                self.quit();
            }
            Msg::Updated(Err(e)) => {
                if self.panel() != Some(&What::Update) {
                    self.say(tr("That did not work"), &e);
                }
                self.st.update.stage = Stage::Failed(e);
                self.dirty |= topic::UPDATE | topic::PILL;
            }
            Msg::Agents(now) => {
                if now != st.agents {
                    self.agents(now);
                }
            }
            Msg::AiStatus(status) => {
                let cfg = &st.cfg.ai;
                let keep_plan = |id: &str| match id {
                    "antigravity" => cfg.antigravity,
                    "claude" => cfg.claude,
                    "codex" => cfg.codex,
                    "t3code" => cfg.t3,
                    _ => true,
                };
                let incoming_plans: Vec<_> = status.plans.iter().filter(|p| keep_plan(&p.id)).cloned().collect();
                let mut merged = st.accounts.clone();
                if !incoming_plans.is_empty() {
                    merged.extend(incoming_plans);
                    merged = usage::merge(merged);
                    let maker: Vec<String> = merged.iter().map(|p| p.maker.clone()).collect();
                    merged.sort_by_key(|p| match p.id.as_str() {
                        "antigravity" => 0,
                        "claude" => 1,
                        "codex" => 2,
                        _ => 3 + maker.iter().position(|m| *m == p.maker).unwrap_or(0),
                    });
                }
                let plans_changed = merged != st.accounts;
                let status_changed = st.ai_status != status;
                if plans_changed {
                    st.accounts = merged;
                }
                if status_changed {
                    st.ai_status = status;
                }
                if plans_changed || status_changed {
                    self.dirty |= topic::LIMITS | topic::VIEW;
                }
                if plans_changed {
                    self.limits();
                }
            }
            Msg::AiAccountsPolled(statuses, plans, any_working) => {
                self.st.ai_accounts_status = statuses;
                self.st.ai_any_working = any_working || self.st.ai_status.any_working;
                if !plans.is_empty() {
                    let mut merged = self.st.accounts.clone();
                    merged.extend(plans);
                    merged = usage::merge(merged);
                    if merged != self.st.accounts {
                        self.st.accounts = merged;
                        self.limits();
                    }
                }
                self.dirty |= topic::LIMITS | topic::PILL | topic::VIEW;
            }
            Msg::CopilotDeviceStarted { account_id, label, res } => match res {
                Ok(flow) => {
                    let _ = self.copy(&flow.user_code);
                    let uri = flow.verification_uri.clone();
                    let interval = flow.interval_secs.max(5);
                    self.st.ai_device_flow = Some(DeviceFlowState {
                        account_id,
                        label,
                        user_code: flow.user_code.clone(),
                        verification_uri: flow.verification_uri,
                        device_code: flow.device_code,
                        interval_secs: interval,
                        status_msg: tr("Code copied — paste in browser to authorize").into(),
                    });
                    util::thread("copilot-auth-url", move || {
                        let _ = util::open(&uri);
                    });
                    self.later(Tick::CopilotDevicePoll, interval * 1000);
                    self.dirty |= topic::VIEW;
                }
                Err(e) => {
                    if let Some(d) = &mut self.st.ai_connect {
                        d.error = Some(e);
                    }
                    self.st.ai_device_flow = None;
                    self.dirty |= topic::VIEW;
                }
            },
            Msg::CopilotDevicePolled { account_id, label, status } => {
                use os::ai_accounts::DevicePollStatus as S;
                match status {
                    S::Pending => {
                        let secs = self.st.ai_device_flow.as_ref().map_or(5, |d| d.interval_secs).max(5);
                        self.later(Tick::CopilotDevicePoll, secs * 1000);
                    }
                    S::SlowDown(secs) => {
                        let secs = secs.max(10);
                        if let Some(df) = &mut self.st.ai_device_flow {
                            df.interval_secs = secs;
                        }
                        self.later(Tick::CopilotDevicePoll, secs * 1000);
                    }
                    S::Authorized { access_token, handle } => {
                        self.cancel(Tick::CopilotDevicePoll);
                        self.st.ai_device_flow = None;
                        self.st.ai_connect = None;
                        let _ = os::ai_accounts::save_token(&account_id, &label, &access_token);
                        let acct = lumo_core::config::AiAccount {
                            id: account_id.clone(),
                            provider: lumo_core::config::AiProvider::Copilot,
                            label: if label.is_empty() { "GitHub Copilot".into() } else { label },
                            handle,
                            auth: lumo_core::config::AiAuthKind::GitHubDevice,
                            endpoint: String::new(),
                            enabled: true,
                        };
                        self.set(|c| {
                            c.ai.show_island = true;
                            c.ai.connections.retain(|a| a.id != acct.id);
                            c.ai.connections.push(acct);
                        });
                        let conns = self.st.cfg.ai.effective_connections();
                        jobs::poll_ai_accounts(&self.link, conns, true);
                        self.say("GitHub Copilot", tr("Connected"));
                        self.dirty |= topic::LIMITS | topic::VIEW;
                    }
                    S::Expired => {
                        self.cancel(Tick::CopilotDevicePoll);
                        self.st.ai_device_flow = None;
                        if let Some(d) = &mut self.st.ai_connect {
                            d.error = Some(tr("Device code expired — try again").into());
                        }
                        self.dirty |= topic::VIEW;
                    }
                    S::Denied => {
                        self.cancel(Tick::CopilotDevicePoll);
                        self.st.ai_device_flow = None;
                        if let Some(d) = &mut self.st.ai_connect {
                            d.error = Some(tr("Authorization was cancelled").into());
                        }
                        self.dirty |= topic::VIEW;
                    }
                    S::Error(e) => {
                        self.cancel(Tick::CopilotDevicePoll);
                        self.st.ai_device_flow = None;
                        if let Some(d) = &mut self.st.ai_connect {
                            d.error = Some(e);
                        }
                        self.dirty |= topic::VIEW;
                    }
                }
            }
            Msg::ProtonCliDetected(avail) => {
                self.st.vault.proton_cli_available = avail;
                self.dirty |= topic::VIEW;
            }
            Msg::ProtonBridge(avail) => {
                self.st.proton_bridge_detected = avail;
                self.dirty |= topic::MAIL | topic::VIEW;
            }
            Msg::VaultSynced { account_id, res } => {
                self.st.vault.syncing = false;
                self.st.vault.last_activity = Instant::now();
                match res {
                    Ok(items) => {
                        self.st.vault.items.retain(|it| it.account_id != account_id);
                        self.st.vault.items.extend(items);
                        self.st.vault.unlocked = true;
                        self.st.vault.error = None;
                        self.st.vault.two_factor_account = None;
                        self.st.vault.unlock_target = None;
                        self.st.vault.adding = None;
                        self.st.drafts.remove(&Field::VaultPassword);
                        self.st.drafts.remove(&Field::Vault2FA);
                        self.st.drafts.remove(&Field::VaultApiSecret);
                        let mins = self.st.cfg.vault.lock_minutes.max(1) as u64;
                        self.after(Tick::VaultAutoLock, mins * 60_000);
                        if self.panel() == Some(&What::Vault) {
                            self.later(Tick::VaultTotp, 1000);
                        }
                    }
                    Err(os::vault::VaultError::TwoFactorRequired(providers)) => {
                        self.st.vault.two_factor_account = Some((account_id, providers));
                        self.st.vault.error = Some(tr("Enter your two-factor code").into());
                        self.set_field(Some(Field::Vault2FA));
                    }
                    Err(e) => {
                        self.st.vault.error = Some(e.to_string());
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Msg::VaultImported { account_id, label, res } => {
                self.st.vault.syncing = false;
                self.st.vault.last_activity = Instant::now();
                match res {
                    Ok(items) => {
                        let acct = lumo_core::config::VaultAccount {
                            id: account_id.clone(),
                            provider: lumo_core::config::VaultProvider::ProtonPass,
                            label: if label.is_empty() { "Proton Pass".into() } else { label },
                            email: self.st.draft(Field::VaultEmail).trim().to_string(),
                            server_url: String::new(),
                            auth: lumo_core::config::VaultAuthKind::ProtonEncryptedImport,
                            enabled: true,
                        };
                        self.set(|c| {
                            c.vault.accounts.retain(|a| a.id != acct.id);
                            c.vault.accounts.push(acct);
                        });
                        self.st.vault.items.retain(|it| it.account_id != account_id);
                        self.st.vault.items.extend(items);
                        self.st.vault.unlocked = true;
                        self.st.vault.adding = None;
                        self.st.vault.error = None;
                        let mins = self.st.cfg.vault.lock_minutes.max(1) as u64;
                        self.after(Tick::VaultAutoLock, mins * 60_000);
                        self.say("Proton Pass", tr("Imported"));
                    }
                    Err(e) => {
                        self.st.vault.error = Some(e.to_string());
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Msg::Lyrics(res) => {
                if res.gen == st.lyrics_gen && res.key == st.lyrics_key {
                    st.lyrics_loading = false;
                    st.lyrics_line = res.lyrics.as_ref().and_then(|l| st.track.as_ref().and_then(|t| l.active_line(t.now())));
                    st.lyrics = res.lyrics;
                    self.dirty |= topic::MEDIA | topic::VIEW;
                }
            }
            Msg::Wallpaper(small, accent, blurred) => {
                let keep_preview = self.shown.panel.as_ref().is_some_and(|p| p.what == What::Widget(Island::Wallpaper))
                    || st.cfg.bar.order.contains(&Island::Wallpaper);
                st.wallpaper = keep_preview.then(|| Bitmap::new(small.w, small.h, small.bgra));
                let use_wall_glass = st.cfg.look.glass == Glass::Wallpaper || (st.cfg.look.glass == Glass::Live && !util::win11());
                self.walls = if use_wall_glass {
                    blurred.into_iter().map(|(id, p)| (id, Bitmap::new(p.w, p.h, p.bgra))).collect()
                } else {
                    HashMap::new()
                };
                let accent = accent.unwrap_or(lumo_core::color::rgb(0x38bdf8));
                let glass = !self.walls.is_empty();
                let changed = accent != st.accent || glass;
                if changed {
                    st.accent = accent;
                }
                if changed {
                    self.look();
                    self.restyle();
                }
                self.dirty |= topic::WALL;
                self.after(Tick::Trim, 1200);
            }
            Msg::Wallpapers(v) => {
                st.wallpapers = v;
                self.dirty |= topic::WALL;
            }
            Msg::WallpaperRestored(has_backup) => {
                st.has_wallpaper_backup = has_backup;
                if self.needs_wallpaper() {
                    self.wallpaper();
                }
                self.dirty |= topic::WALL | topic::VIEW;
            }
            Msg::Transfers(list) => {
                let now = Instant::now();
                let mut active = Vec::new();
                for t in list {
                    if t.completed {
                        st.completed_transfer = Some((t, now + Duration::from_secs(6)));
                    } else {
                        active.push(t);
                    }
                }
                st.transfers = active;
                self.dirty |= topic::PILL | topic::VIEW;
            }
            Msg::BtBattery(devs, events) => {
                st.bt_batteries = devs;
                if st.cfg.alerts.bt_battery_alerts && !self.quiet() && !self.game {
                    for ev in events {
                        match ev {
                            os::bt_battery::BtBatteryEvent::Connected(dev) => {
                                let body = format!("Connected · {}%", dev.pct);
                                self.say(&dev.name, &body);
                            }
                            os::bt_battery::BtBatteryEvent::LowBattery(dev) => {
                                let body = format!("Low battery · {}%", dev.pct);
                                self.say(&dev.name, &body);
                            }
                        }
                    }
                }
                self.dirty |= topic::NET | topic::VIEW;
            }
            Msg::ShelfOpDone { path, message, ok } => {
                st.shelf_busy = None;
                let now = Instant::now();
                let added = if ok {
                    let has_path = path.is_some();
                    if let Some(p) = path {
                        st.shelf_add_paths(vec![p], now);
                    }
                    st.shelf_result = Some((message, now + Duration::from_millis(3500)));
                    has_path
                } else {
                    self.say(tr("That did not work"), &message);
                    false
                };
                if added {
                    let mon = self.here();
                    if let Some(screen) = self.screens.iter().find(|s| s.m.id == mon) {
                        screen.absorb_pulse(Island::Pill, self.motion);
                    }
                }
                self.dirty |= topic::PILL | topic::LISTS | topic::VIEW;
            }
            Msg::UsbDrives(drives) => {
                st.usb_drives = drives;
                if let Some((letter, _)) = &st.usb_locked {
                    if !st.usb_drives.iter().any(|d| d.letter == *letter) {
                        st.usb_locked = None;
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Msg::UsbEjectDone(letter, res) => {
                st.usb_ejecting = None;
                match res {
                    os::usb::EjectResult::Ejected => {
                        st.usb_locked = None;
                        self.say("Safe to remove", &format!("Drive ({letter}:) can be unplugged"));
                        jobs::usb_list(&self.link);
                    }
                    os::usb::EjectResult::LockedBy(apps) => {
                        st.usb_locked = Some((letter, apps));
                    }
                    os::usb::EjectResult::Failed(err) => {
                        self.say(tr("That did not work"), &err);
                    }
                }
                self.dirty |= topic::VIEW;
            }
            Msg::BundleExported(res) => match res {
                Ok(path) => {
                    let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    self.say("Setup exported", &name);
                }
                Err(e) => self.say(tr("That did not work"), &e),
            },
            Msg::BundleImported(Some(res)) => match res {
                Ok(new_cfg) => {
                    self.set(|c| *c = *new_cfg);
                    self.sync_custom_shortcuts();
                    if self.st.cfg.look.wallpaper.live {
                        self.sync_live_wallpaper();
                    } else {
                        self.destroy_live_wallpaper();
                    }
                    if !self.run.hands_off {
                        let pack = os::cursors::CursorPack::from_core(self.st.cfg.cursors.style);
                        let prob = self.st.cfg.cursors.cursor_problem;
                        util::thread("cursors-import", move || {
                            let _ = os::cursors::apply_cursor_pack(pack, prob);
                        });
                    }
                    self.say("Setup imported", "Your accounts were preserved");
                }
                Err(e) => self.say(tr("That did not work"), &e),
            },
            Msg::BundleImported(None) => {}
            Msg::Drop(ev) => match ev {
                os::airdrop::DropEvent::Incoming { name, done, total, batch } => {
                    self.st.drop.incoming = Some((name, done, total));
                    self.st.drop.batch = batch;
                    self.dirty |= topic::VIEW | topic::PILL;
                }
                os::airdrop::DropEvent::Canceled { name: _ } => {
                    if self.pending_drop_arrivals.is_empty() {
                        self.st.drop.incoming = None;
                        self.st.drop.batch = None;
                    }
                    self.dirty |= topic::VIEW | topic::PILL;
                }
                os::airdrop::DropEvent::Received { path, name, size } => {
                    let total = self.st.drop.incoming.as_ref().map_or(size, |(_, _, t)| (*t).max(size)).max(1);
                    self.st.drop.incoming = Some((name.clone(), total, total));
                    self.pending_drop_arrivals.push_back(PendingDropArrival::File { path, name });
                    if !self.waiting(Tick::DropArrive) {
                        self.after(Tick::DropArrive, 280);
                    }
                    self.dirty |= topic::VIEW | topic::PILL;
                }
                os::airdrop::DropEvent::TextReceived(text) => {
                    self.pending_drop_arrivals.push_back(PendingDropArrival::Text(text));
                    if !self.waiting(Tick::DropArrive) {
                        self.after(Tick::DropArrive, 280);
                    }
                    self.dirty |= topic::VIEW | topic::PILL;
                }
                os::airdrop::DropEvent::Paired(phone) => {
                    let phone_name = phone.name.clone();
                    self.set(move |c| {
                        c.drop.upsert_paired(phone);
                        c.drop.always_ready = true;
                    });
                    self.sync_drop_tokens();
                    // Collapse the QR setup card immediately back into one clean File Shelf while keeping always_ready listening at 0% CPU.
                    self.st.drop.active = false;
                    self.st.drop.qr = None;
                    self.st.drop.incoming = None;
                    self.st.drop.batch = None;
                    self.st.drop.error = None;
                    if let Some(ref mut srv) = self.drop_server {
                        let _ = srv.set_qr_open(false);
                    }
                    self.st.shelf_result = Some((
                        format!("{} {phone_name}", tr("Paired with")),
                        Instant::now() + Duration::from_secs(4),
                    ));
                    self.revealed = Some(self.st.main);
                    self.say(
                        &format!("{} {phone_name}", tr("Paired with")),
                        tr("Ready — tap Share on your phone"),
                    );
                    self.dirty |= topic::VIEW | topic::PILL;
                }
            },
            Msg::ChosenIcon(id, path) => self.set(move |c| {
                c.bar.icons.insert(id.clone(), path.clone());
            }),
            Msg::CaptureDone(res) => self.on_capture_done(res),
            Msg::RecordDone(res) => self.on_record_done(res),
            Msg::Picked(p) => self.picked(p),
        }
    }

    // The desktop around.

    /// Everything about how it looks: language, colours, motion.
    pub fn look(&mut self) {
        let (cfg, sys) = (&self.st.cfg, self.st.look);
        lumo_core::i18n::set_language(lumo_core::i18n::resolve(&cfg.general.language, sys.language));
        lumo_core::i18n::set_typed(&util::typed_languages());
        self.gfx.shared.set_locale(lumo_core::i18n::tag());
        let dark = match cfg.look.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::Auto => sys.dark,
        };
        let pack = cfg.look.panel_look.pack();
        self.motion = Motion {
            style: match cfg.look.style {
                MotionStyle::Fluid => Style::Fluid,
                MotionStyle::Springy => Style::Springy,
                MotionStyle::Calm => Style::Calm,
            },
            speed: match cfg.look.speed {
                MotionSpeed::Relaxed => Speed::Relaxed,
                MotionSpeed::Normal => Speed::Normal,
                MotionSpeed::Snappy => Speed::Snappy,
            },
            reduced: !cfg.look.animations,
        };
        let custom_accent = match cfg.look.accent.as_str() {
            "" => None,
            "windows" => sys.accent.map(lumo_core::color::rgb),
            "wallpaper" => Some(self.st.accent),
            hex => lumo_core::color::Color::parse(hex),
        };
        self.st.pal = Palette::for_theme_with_accent(dark, cfg.look.color_theme, custom_accent, cfg.look.tint, pack, cfg.look.outline);
    }
    /// Without transparency in Windows there is nothing to blur.
    fn solid(&self) -> bool {
        !self.st.look.transparency || self.st.cfg.look.glass == Glass::Solid
    }
    fn wallpaper_glass(&self) -> bool {
        self.st.cfg.look.glass == Glass::Wallpaper || (self.st.cfg.look.glass == Glass::Live && !util::win11())
    }
    pub fn restyle(&mut self) {
        self.restyle_mode(false);
    }
    pub fn restyle_in_place(&mut self) {
        self.restyle_mode(true);
    }
    fn restyle_mode(&mut self, in_place: bool) {
        let solid = self.solid();
        let use_wall = self.wallpaper_glass();
        for s in &mut self.screens {
            let wall = self.walls.get(&s.m.id).filter(|_| use_wall);
            let _ = s.restyle(&self.st, self.motion, solid, wall, in_place);
        }
        self.dirty = topic::ALL;
    }
    /// Keep `st.live_call` and `st.live_recording` tightly synchronized with `@perf-platform`'s
    /// authoritative WASAPI/capture `in_use.activities`. Clears immediately on disconnect/stop and
    /// never triggers on pure music players.
    pub fn sync_live_call(&mut self) {
        let now = Instant::now();
        let make_live = |a: &os::privacy::Activity, started: Instant, dismissed: bool| -> LiveCall {
            let kind = match a.kind {
                os::privacy::ActivityKind::Party => lumo_core::live::CallKind::Party,
                os::privacy::ActivityKind::VoiceCall => lumo_core::live::CallKind::VoiceCall,
                os::privacy::ActivityKind::VideoCall => lumo_core::live::CallKind::VideoCall,
                os::privacy::ActivityKind::Recording => lumo_core::live::CallKind::Recording,
            };
            let color = lumo_core::live::activity_color(&a.key, &a.name, a.is_recording());
            let detail = kind.status_label().to_string();
            let info = lumo_core::live::CallInfo { key: a.icon_key.clone(), app: a.name.clone(), detail, kind, color, camera: a.camera };
            LiveCall { info, activity: a.clone(), started, dismissed, demo_until: None }
        };

        // 1. Real-time Calls & Parties (tracks ALL simultaneous calls/parties independently,
        //    preserving active Settings demo previews & per-call Leave cooldown).
        let mut detected_calls: Vec<os::privacy::Activity> = self.st.in_use.activities.iter().filter(|a| a.is_call()).cloned().collect();
        if let Some((ref cd_key, cd_pid, cd_until)) = self.st.call_cooldown {
            if now >= cd_until || detected_calls.is_empty() {
                self.st.call_cooldown = None;
            } else {
                detected_calls.retain(|act| !act.key.eq_ignore_ascii_case(cd_key) && (cd_pid == 0 || act.pid != cd_pid));
            }
        }
        let mut next_calls: Vec<LiveCall> = self.st.live_calls.iter().filter(|c| c.demo_until.is_some()).cloned().collect();
        let mut joined_banners: Vec<(String, String, String)> = Vec::new();
        for act in &detected_calls {
            if let Some(existing) = self.st.live_calls.iter().find(|c| c.demo_until.is_none() && c.activity.key.eq_ignore_ascii_case(&act.key)) {
                next_calls.push(make_live(act, existing.started, existing.dismissed));
            } else {
                let live = make_live(act, now, false);
                joined_banners.push((live.info.app.clone(), live.info.detail.clone(), live.activity.icon_key.clone()));
                next_calls.push(live);
            }
        }
        let ended_calls: Vec<LiveCall> = self
            .st
            .live_calls
            .iter()
            .filter(|c| c.demo_until.is_none() && !detected_calls.iter().any(|a| a.key.eq_ignore_ascii_case(&c.activity.key)))
            .cloned()
            .collect();
        self.st.live_calls = next_calls;
        self.st.sync_focused_call();
        if self.st.cfg.alerts.live_calls && self.st.cfg.alerts.call_banners && !self.quiet() && !self.game {
            for (banner_title, banner_body, banner_aumid) in joined_banners {
                let n = notify::Note { id: 0, app: banner_title.clone(), aumid: banner_aumid, title: banner_title, body: banner_body, at: util::now(), face: None, link: None };
                self.enqueue_toast(Toast::new(n, Duration::from_millis(4500), To::Sender), false);
            }
            for ended in &ended_calls {
                let secs = ended.elapsed_secs(now);
                if secs >= 3 {
                    let n = notify::Note {
                        id: 0,
                        app: ended.info.app.clone(),
                        aumid: String::new(),
                        title: format!("{} ended", ended.info.app),
                        body: format!("Duration {}", lumo_core::date::countdown(secs)),
                        at: util::now(),
                        face: None,
                        link: None,
                    };
                    self.enqueue_toast(Toast::new(n, Duration::from_secs(3), To::Sender), false);
                }
            }
        }
        if !ended_calls.is_empty() && self.st.active_call().is_none() {
            self.st.call_levels = Default::default();
            if self.panel() == Some(&What::Call) && self.st.active_recording().is_none() {
                self.close(false);
            }
        }

        // 2. Real-time Screen Recordings (OBS, Snipping Tool, Xbox Game Bar capture, NVIDIA Overlay, ShareX).
        if self.st.native_recording.is_none() && !self.st.live_recording.as_ref().is_some_and(|c| c.demo_until.is_some()) {
            let detected_rec = self.st.in_use.activities.iter().find(|a| a.is_recording()).cloned();
            match (self.st.live_recording.as_mut(), detected_rec) {
                (Some(cur), Some(act)) if cur.activity.key.eq_ignore_ascii_case(&act.key) => {
                    let started = cur.started;
                    let dismissed = cur.dismissed;
                    *cur = make_live(&act, started, dismissed);
                }
                (_, Some(act)) => {
                    self.st.live_recording = Some(make_live(&act, now, false));
                }
                (Some(_), None) => {
                    self.st.live_recording = None;
                    if self.panel() == Some(&What::Call) && self.st.active_call().is_none() {
                        self.close(false);
                    }
                }
                (None, None) => {}
            }
        }

        // Keep the audio service tracking the active call's render session so mute/deafen works immediately.
        let target = self.st.active_call().filter(|c| c.demo_until.is_none()).map(|c| c.activity.call_target());
        if target != self.call_target {
            self.call_target = target.clone();
            let _ = self.to.audio.send(audio::Cmd::CallTarget(target));
        }
    }
    fn needs_wallpaper(&self) -> bool {
        self.wallpaper_glass()
            || self.st.cfg.look.accent == "wallpaper"
            || self.st.cfg.bar.order.contains(&Island::Wallpaper)
            || self.shown.panel.as_ref().is_some_and(|p| p.what == What::Widget(Island::Wallpaper))
    }
    pub fn send_light(&mut self, c: power::Cmd) {
        let tx = self.to.light.get_or_insert_with(|| power::brightness(self.link.post(Msg::Screens)));
        let _ = tx.send(c);
    }
    pub fn send_power(&mut self, c: power::Pick) {
        let tx = self.to.power.get_or_insert_with(|| power::schemes(self.link.post(Msg::Schemes)));
        let _ = tx.send(c);
    }
    pub fn wallpaper(&self) {
        let v = if self.wallpaper_glass() { self.screens.iter().map(|s| (s.m.id, s.m.x, s.m.y, s.m.w, s.m.h)).collect() } else { vec![] };
        let main = self.screens.first().map_or((0, 0), |s| (s.m.x + s.m.w / 2, s.m.y + s.m.h / 2));
        jobs::wallpaper(&self.link, main, v);
    }

    fn monitors(&self) -> Vec<util::Monitor> {
        let all = util::monitors();
        match self.run.screens {
            0 if self.st.cfg.bar.all_screens => all,
            0 => all.into_iter().take(1).collect(),
            bits => all.into_iter().enumerate().filter(|(n, _)| bits >> n & 1 == 1).map(|m| m.1).collect(),
        }
    }
    fn build(&mut self) -> Result<()> {
        self.screens.clear();
        for m in self.monitors() {
            self.screens.push(Overlay::new(&self.gfx, &self.st, &m)?);
        }
        for s in &self.screens {
            crate::drop::accept(s.input);
        }
        self.st.monitor = self.screens.first().map_or(0, |s| s.m.id);
        self.st.main = self.st.monitor;
        let px = if self.screens.iter().any(|s| s.scale > 1.55) { 96 } else { 64 };
        if crate::icons::SIZE.swap(px, Relaxed) != px {
            self.st.icons.borrow_mut().retain(|k, _| k.starts_with("tray:"));
        }
        self.restyle();
        Ok(())
    }
    /// Screens came, went or changed size.
    fn rebuild(&mut self) {
        // Never destroy/recreate DirectComposition windows or fire ABM_SETPOS mid-game
        // when a fullscreen title switches display modes; defer cleanly until the game exits.
        if self.game || wins::game_running() {
            self.after(Tick::Display, 1500);
            return;
        }
        let same = {
            let now = self.monitors();
            now.len() == self.screens.len() && now.iter().zip(&self.screens).all(|(a, b)| *a == b.m)
        };
        if same {
            if self.gfx.recover() {
                for s in &mut self.screens {
                    s.recover_thumbs();
                }
                self.restyle();
            } else {
                for s in &mut self.screens {
                    s.check_thumbs();
                }
            }
            if self.covered.is_empty() {
                for s in &mut self.screens {
                    s.check_strip(&self.st);
                }
            }
            return;
        }
        self.start_over();
    }
    pub fn start_over(&mut self) {
        (self.shown, self.hover, self.pointer, self.focus, self.switch_cursor) = (Shown::default(), None, None, None, None);
        self.grab = crate::input::Grab::None;
        self.gfx.recover();
        if self.build().is_ok() {
            if self.failed >= GIVE_BACK {
                self.take_over();
            } else {
                self.reserve();
            }
            self.failed = 0;
        } else {
            self.after(Tick::Display, 2000);
            self.failed += 1;
            if self.failed == GIVE_BACK && !self.run.trial {
                // Nothing to show, so nobody should have to do without the real one.
                keys::stop();
                tray::stop();
                taskbar::give_back(Duration::ZERO);
            }
        }
        if self.needs_wallpaper() {
            self.wallpaper();
        }
        self.look_around();
    }

    /// Something other than the keys has changed the volume, and Windows is about to say so.
    fn instead_of_bubble(&mut self) {
        // Whoever leaves the volume keys to Windows wants its bubble, and in a game nothing of ours is in the way.
        if keys::VOLUME.load(Relaxed) && !self.game {
            wins::hide_bubble(self.bubble.0);
            self.volume_shown();
        }
    }
    pub fn sync_custom_shortcuts(&self) {
        let bindings = self.st.cfg.keys.commands.to_platform_bindings();
        keys::set_custom_bindings(&bindings);
        self.take_keys();
    }
    fn take_keys(&self) {
        let g = &self.st.cfg.general;
        let bindings = self.st.cfg.keys.commands.to_platform_bindings();
        keys::set_custom_bindings(&bindings);
        let on = !self.run.trial && !self.game;
        let win_only = !self.run.trial && self.game && !self.native_overlay && g.win_key;
        keys::WIN_ONLY.store(win_only, Relaxed);
        keys::WIN.store(on && g.win_key, Relaxed);
        let alt_tab = !self.run.trial && g.alt_tab;
        keys::ALT_TAB.store(alt_tab, Relaxed);
        keys::VOLUME.store(on && g.media_keys, Relaxed);
        // The list of Windows does the job when ours has nothing to show.
        let clips = g.clips_key && self.st.cfg.feeds.clipboard;
        keys::CLIPS.store(on && clips, Relaxed);
        keys::NOTES.store(on && self.st.cfg.home.notifications, Relaxed);
        let cap_shot = on && self.st.cfg.capture.replace_win_shift_s;
        let cap_rec = on && self.st.cfg.capture.shortcut_record;
        keys::CAPTURE_SHOT.store(cap_shot, Relaxed);
        keys::CAPTURE_RECORD.store(cap_rec, Relaxed);
        let custom = !self.run.trial && (keys::has_custom_bindings() || keys::CAPTURING.load(Relaxed));
        if win_only || alt_tab || custom || cap_shot || cap_rec || on && (g.win_key || g.media_keys || clips) {
            keys::start(self.link.post(Msg::Key));
        } else {
            keys::stop();
        }
    }

    /// Launch Lumo's native freeze-frame screenshot / recording overlay on the active monitor.
    /// If the capture overlay is already open, smoothly toggles it closed instead of stacking!
    pub fn start_capture(&mut self, mode: lumo_core::config::CaptureMode) {
        // Toggle behavior: trying to open capture while it is already open closes it smoothly!
        if os::capture::close_capture_overlay() {
            return;
        }
        // Pressing Record hotkey while already recording stops the active recording cleanly.
        if mode == lumo_core::config::CaptureMode::Record && self.native_recorder.is_some() {
            let at = self.keyboard();
            self.act(Act::StopRecording, at);
            return;
        }
        self.close_menu();
        if self.panel() == Some(&What::ShotEditor) {
            self.close(false);
            return;
        }
        if self.panel() == Some(&What::DropPreview) {
            self.close(false);
        }
        let here = self.here();
        let Some(m) = self.screens.iter().find(|s| s.m.id == here).or_else(|| self.screens.first()).map(|s| s.m.clone()) else {
            return;
        };
        let mon_rect = (m.x, m.y, m.x + m.w, m.y + m.h);
        let include_cursor = if mode == lumo_core::config::CaptureMode::Record {
            self.st.cfg.capture.rec_include_cursor
        } else {
            self.st.cfg.capture.shot_include_cursor
        };
        let open_editor = self.st.cfg.capture.shot_open_editor;
        let accent = self.st.pal.accent;
        let accent_rgb = (accent.r, accent.g, accent.b);
        let rec_opts = os::capture::RecordOverlayOpts {
            audio_system: self.st.cfg.capture.rec_audio_system,
            audio_mic: self.st.cfg.capture.rec_audio_mic,
            copy_clipboard: self.st.cfg.capture.shot_copy_clipboard,
        };
        let link = self.link.clone();
        os::capture::run_capture_overlay(mode, mon_rect, include_cursor, open_editor, accent_rgb, rec_opts, move |res| {
            link.send(Msg::CaptureDone(res));
        });
    }

    /// Open `What::ShotEditor` with `pixels` loaded as the editable screenshot canvas.
    pub fn open_shot_editor(&mut self, pixels: os::image::Pixels, source_path: Option<PathBuf>) {
        let bmp = Bitmap::new(pixels.w, pixels.h, pixels.bgra.clone());
        self.st.editor = EditorState {
            pixels: Some(std::sync::Arc::new(pixels)),
            bitmap: Some(bmp),
            source_path,
            ..EditorState::default()
        };
        self.st.drafts.remove(&Field::EditorText);
        self.open(What::ShotEditor, Some(self.here()), None);
    }

    /// Commit any active inline `Field::EditorText` placement into `st.editor.doc`.
    pub fn commit_editor_text(&mut self) {
        let text = self.st.draft(Field::EditorText).trim().to_string();
        if let Some(at) = self.st.editor.text_at.take() {
            if !text.is_empty() {
                self.st.editor.doc.push(lumo_core::annotate::Annotation {
                    kind: lumo_core::annotate::AnnotationKind::Text { at, text },
                    color: self.st.editor.color,
                    thickness: self.st.editor.thickness,
                });
            }
        }
        self.st.drafts.remove(&Field::EditorText);
        if self.st.field == Some(Field::EditorText) {
            self.set_field(None);
        }
        self.dirty |= topic::VIEW | topic::EDIT;
    }

    fn on_capture_done(&mut self, res: os::capture::CaptureResult) {
        match res {
            os::capture::CaptureResult::Canceled => {}
            os::capture::CaptureResult::Shot { pixels, rect: _, action } => {
                use os::capture::ShotAction;
                let now = Instant::now();
                match action {
                    ShotAction::Copy => {
                        self.last_clip_drop_at = Some(now);
                        match os::image::copy_pixels_to_clipboard(&pixels) {
                            Ok(()) => self.say(tr("Screenshot"), tr("Screenshot copied")),
                            Err(e) => self.say(tr("That did not work"), &format!("{e}")),
                        }
                    }
                    ShotAction::Save | ShotAction::Shelf => {
                        if self.st.cfg.capture.shot_copy_clipboard {
                            self.last_clip_drop_at = Some(now);
                            let _ = os::image::copy_pixels_to_clipboard(&pixels);
                        }
                        match os::capture::save_screenshot(&pixels, self.st.cfg.capture.shot_quality, None) {
                            Ok(path) => {
                                let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Screenshot.png".into());
                                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                                let path_str = path.to_string_lossy().to_string();
                                let shelf_id = if action == ShotAction::Shelf {
                                    self.st.shelf_add_paths(vec![path], now);
                                    self.sync_drop_shelf();
                                    self.st.shelf.first().map(|it| it.id)
                                } else {
                                    self.keep(lumo_core::stash::StashKind::Image(path_str.clone()));
                                    None
                                };
                                self.st.wanted.borrow_mut().insert(format!("{}{}", crate::icons::BIG, path_str));
                                self.st.wanted.borrow_mut().insert(format!("preview:{path_str}"));
                                self.st.drop_preview = Some(DropPreview {
                                    name,
                                    size,
                                    kind: DropPreviewKind::Image(path_str),
                                    shelf_id,
                                    shown_at: now,
                                });
                                if !self.game && (self.shown.panel.is_none() || self.panel() == Some(&What::DropPreview)) {
                                    let from = self
                                        .screens
                                        .iter()
                                        .find(|s| s.m.id == self.st.main)
                                        .and_then(|s| s.island(Island::Pill))
                                        .unwrap_or(rect(0.0, 0.0, 1.0, 1.0));
                                    self.open_soft(What::DropPreview, self.st.main, from);
                                    self.after(Tick::DropPreviewClose, 4200);
                                } else {
                                    self.say(tr("Screenshot saved"), tr("Saved to your Screenshots folder"));
                                }
                                self.dirty |= topic::VIEW | topic::PILL | topic::ICONS;
                            }
                            Err(e) => self.say(tr("That did not work"), &format!("{e}")),
                        }
                    }
                }
            }
            os::capture::CaptureResult::StartRecord { mon_rect, region, target_hwnd, audio_system, audio_mic } => {
                if self.native_recorder.is_some() {
                    return;
                }
                if self.st.cfg.capture.rec_audio_system != audio_system || self.st.cfg.capture.rec_audio_mic != audio_mic {
                    self.set(|c| {
                        c.capture.rec_audio_system = audio_system;
                        c.capture.rec_audio_mic = audio_mic;
                    });
                }
                let cfg = self.st.cfg.capture.clone();
                let fps_target = cfg.rec_fps.fps();
                let (rw, rh) = region.map_or(
                    ((mon_rect.2 - mon_rect.0).max(2) as u32, (mon_rect.3 - mon_rect.1).max(2) as u32),
                    |r| ((r.2 - r.0).max(2) as u32, (r.3 - r.1).max(2) as u32),
                );
                let (fw, fh) = cfg.rec_resolution.fit(rw, rh);
                let res_label = format!("{fw}×{fh}");
                let quality_label = format!("{:?}", cfg.rec_quality);
                let link = self.link.clone();
                match os::recorder::NativeRecorder::start(mon_rect, region, target_hwnd, cfg, move |res| {
                    link.send(Msg::RecordDone(res));
                }) {
                    Ok(rec) => {
                        let now = Instant::now();
                        self.native_recorder = Some(rec);
                        self.st.native_recording = Some(NativeRecordingState {
                            started: now,
                            paused: false,
                            paused_total: Duration::ZERO,
                            paused_at: None,
                            fps_target,
                            res_label,
                            quality_label,
                        });
                        let info = lumo_core::live::CallInfo {
                            key: "lumo:native-recording".into(),
                            app: "Lumo".into(),
                            detail: tr("Recording screen").into(),
                            kind: lumo_core::live::CallKind::Recording,
                            color: lumo_core::color::rgb(0xef4444),
                            camera: false,
                        };
                        let activity = os::privacy::Activity {
                            key: "lumo:native-recording".into(),
                            icon_key: String::new(),
                            pid: std::process::id(),
                            exe: String::new(),
                            aumid: String::new(),
                            name: "Lumo".into(),
                            kind: os::privacy::ActivityKind::Recording,
                            camera: false,
                            screen: true,
                        };
                        self.st.live_recording = Some(LiveCall {
                            info,
                            activity,
                            started: now,
                            dismissed: false,
                            demo_until: None,
                        });
                        self.st.activity_focus = ActivityFocus::Recording;
                        self.dirty |= topic::PRIVACY | topic::PILL | topic::VIEW;
                    }
                    Err(e) => self.say(tr("That did not work"), &e),
                }
            }
        }
    }

    fn on_record_done(&mut self, res: std::result::Result<PathBuf, String>) {
        self.native_recorder = None;
        self.st.native_recording = None;
        if self.st.live_recording.as_ref().is_some_and(|r| r.activity.key == "lumo:native-recording") {
            self.st.live_recording = None;
        }
        if self.panel() == Some(&What::Call) && self.st.active_live().is_none() {
            self.close(false);
        }
        match res {
            Ok(path) => {
                let now = Instant::now();
                let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Recording.mp4".into());
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let path_str = path.to_string_lossy().to_string();
                self.st.shelf_add_paths(vec![path], now);
                let shelf_id = self.st.shelf.first().map(|it| it.id);
                self.sync_drop_shelf();
                self.st.wanted.borrow_mut().insert(format!("preview:{path_str}"));
                self.st.drop_preview = Some(DropPreview {
                    name: name.clone(),
                    size,
                    kind: DropPreviewKind::File { path: path_str, count: 1 },
                    shelf_id,
                    shown_at: now,
                });
                if !self.game && (self.shown.panel.is_none() || self.panel() == Some(&What::DropPreview)) {
                    let from = self
                        .screens
                        .iter()
                        .find(|s| s.m.id == self.st.main)
                        .and_then(|s| s.island(Island::Pill))
                        .unwrap_or(rect(0.0, 0.0, 1.0, 1.0));
                    self.open_soft(What::DropPreview, self.st.main, from);
                    self.after(Tick::DropPreviewClose, 4800);
                } else {
                    self.say(tr("Saved"), &name);
                }
            }
            Err(e) => self.say(tr("That did not work"), &e),
        }
        self.dirty |= topic::PRIVACY | topic::PILL | topic::VIEW | topic::ICONS;
    }
    /// Hide the taskbar, take the keys: whatever the settings say.
    pub fn take_over(&mut self) {
        self.take_keys();
        let g = &self.st.cfg.general;
        let on = !self.run.trial;
        if on && g.replace_taskbar {
            taskbar::hide();
            self.after(Tick::Cover, 500);
            // Better before there is a tray host of ours in between, but not at any price.
            taskbar::finish(Duration::from_millis(300));
            tray::start(self.link.post(Msg::Tray));
        } else if on {
            tray::stop();
            taskbar::give_back(Duration::ZERO);
            self.st.tray.clear();
        }
        self.reserve();
    }
    /// Keep maximised windows off the bar, or keep an eye on whether they reach it.
    fn reserve(&mut self) {
        if !self.covered.is_empty() || self.game || wins::game_running() {
            return;
        }
        let c = &self.st.cfg;
        wins::FOLLOW.store(c.bar.hide == Hide::Covered, Relaxed);
        let on = c.bar.reserve_space && c.bar.hide == Hide::Never && c.general.replace_taskbar && !self.run.trial;
        for s in &mut self.screens {
            s.reserve(&self.st, on);
        }
    }

    pub fn refresh_apps(&mut self) {
        if self.apps_at.is_none_or(|t| t.elapsed().as_secs() > 600) {
            self.apps_at = Some(Instant::now());
            jobs::apps(&self.link);
        }
    }
    /// Look at the apps again in `ms`, and twice more: Windows takes some seconds to put a new shortcut into its own
    /// list, or to drop one, and does not say when it has.
    fn apps_changed(&mut self, ms: u64) {
        self.apps_at = None;
        self.apps_again = vec![10_000, 4000];
        self.later(Tick::Apps, ms);
    }
    fn refresh_search(&mut self) {
        if self.panel() != Some(&What::Start) {
            return;
        }
        let q = self.st.draft(Field::Search).to_string();
        if q.trim().is_empty() {
            return;
        }
        self.st.results = crate::search::refresh(&self.st, &q, &self.st.results);
        self.st.selected = self.st.selected.min(self.st.results.len().saturating_sub(1));
    }

    /// Exchange pins that cannot be started for the apps they stand for, and deduplicate equivalent entries.
    fn mend_pins(&mut self) {
        if self.st.apps.is_empty() {
            return;
        }
        let st = &mut self.st;
        let apps: Vec<(&str, &str)> = st.apps.iter().map(|a| (a.id.as_str(), a.target.as_str())).collect();
        let mend = |v: &[String]| {
            let mended = lumo_core::tasks::mend(v, &st.shortcuts, &apps);
            os::apps::dedup_pins(&mended, &st.shortcuts, &st.apps)
        };
        let (bar, start) = (st.cfg.bar.pins.as_deref().map(mend), st.cfg.bar.start_pins.as_deref().map(mend));
        st.taskbar_pins = mend(&st.taskbar_pins);
        self.set(|c| (c.bar.pins, c.bar.start_pins) = (bar, start));
    }

    /// Upgrade default/unresolved Space app placeholders (especially `"MSEdge"`) to real installed
    /// apps (`os::apps::default_browser_id(&st.apps)`, Notepad, Terminal, etc.) so Spaces never show
    /// gray `"M"` letter fallbacks.
    pub fn resolve_default_spaces(&mut self) {
        if self.st.apps.is_empty() {
            return;
        }
        let mut changed = false;
        let resolved: Vec<lumo_core::config::Space> = self
            .st
            .cfg
            .spaces
            .items
            .iter()
            .map(|sp| {
                let mut next = sp.clone();
                let is_default_space = matches!(sp.id.as_str(), "study" | "work") || sp.id.starts_with("tpl-");
                for a in &mut next.apps {
                    let missing = !a.target.starts_with("http") && !self.st.apps.iter().any(|x| x.id.eq_ignore_ascii_case(&a.target));
                    if missing || (is_default_space && a.target.eq_ignore_ascii_case("MSEdge")) {
                        let mapped = self.st.resolve_space_app(a);
                        if mapped != *a {
                            *a = mapped;
                            changed = true;
                        }
                    }
                }
                next
            })
            .collect();
        if changed {
            self.set(|c| c.spaces.items = resolved);
        }
    }

    /// Read the list of windows and match them with apps (binding pinned apps cleanly so
    /// opening Brave Nightly, rustyfiles, Antigravity, Electron, or UWP apps never duplicates).
    pub fn windows(&mut self) {
        let list = self.lister.list();
        let st = &mut self.st;
        let pins = st.pins().to_vec();
        let apps: Vec<(&str, &str)> = st.apps.iter().map(|a| (a.id.as_str(), a.target.as_str())).collect();
        let mut owner = HashMap::new();
        for w in &list {
            let id = os::apps::match_window_to_pin(w, &pins, &st.shortcuts, &st.apps)
                .unwrap_or_else(|| lumo_core::tasks::match_window(&w.aumid, &w.exe, &pins, &st.shortcuts, &apps));
            owner.insert(w.hwnd, id);
        }
        let pairs: Vec<(isize, String)> = list.iter().map(|w| (w.hwnd, owner[&w.hwnd].clone())).collect();
        if st.cfg.bar.pins.is_none() && self.pins_were != pins {
            // The taskbar's pins arrive after the first look at the windows, and again with better ids. An arrangement
            // of one's own is in the settings.
            lumo_core::tasks::pins_first(&mut st.order, &pins);
            self.pins_were.clone_from(&pins);
        }
        let tasks = lumo_core::tasks::arrange(&mut st.order, &pins, &pairs, &st.cfg.bar.hidden_apps);
        let open_unique: std::collections::HashSet<&str> = list
            .iter()
            .filter(|w| !w.minimized)
            .filter_map(|w| owner.get(&w.hwnd).map(String::as_str))
            .collect();
        st.open_apps_count = open_unique.len();
        let mut describe_ids: Vec<String> = Vec::new();
        for id in owner
            .values()
            .chain(pins.iter())
            .chain(st.cfg.bar.bar_groups.iter().flat_map(|g| g.apps.iter()))
        {
            if id.is_empty() || id.starts_with("tray:") {
                continue;
            }
            let in_apps = st.apps.iter().any(|a| a.id.eq_ignore_ascii_case(id));
            if !in_apps && !st.names.contains_key(id) {
                st.names.insert(id.clone(), String::new());
                describe_ids.push(id.clone());
            }
        }
        for id in describe_ids {
            jobs::describe(&self.link, id);
        }
        for t in lumo_core::tasks::opened(&st.tasks, &tasks).filter(|t| t.id.contains(":\\") && st.icons.borrow().contains_key(&t.id)) {
            // Its picture was looked for while there was no window to ask.
            self.to.loader.load(t.id.clone(), t.windows.first().copied());
        }
        // Remember non-minimized bounds of every open window so native `—` minimize always has
        // exact pre-minimize geometry even if `IsIconic` is already true when WinEvent fires.
        st.win_rects.retain(|h, _| owner.contains_key(h));
        for w in &list {
            if !w.minimized {
                if let Some(r) = wins::rect_of(w.hwnd) {
                    st.win_rects.insert(w.hwnd, r);
                }
            }
        }
        // Detect newly launched windows of apps currently hopping in `self.starting` for smooth open flight.
        let prev_wins: std::collections::HashSet<isize> = st.wins.iter().map(|w| w.hwnd).collect();
        let freshly_launched: Vec<(String, isize, isize)> = list
            .iter()
            .filter(|w| !w.minimized && !prev_wins.contains(&w.hwnd))
            .filter_map(|w| {
                let id = owner.get(&w.hwnd)?;
                self.starting.iter().any(|s| s.0 == *id).then(|| (id.clone(), w.hwnd, w.monitor))
            })
            .collect();
        let show_titles = self.shown.panel.as_ref().is_some_and(|p| matches!(p.what, What::Windows(_) | What::Switcher | What::Carried(_)));
        if tasks != st.tasks || (list != st.wins && show_titles) {
            self.dirty |= topic::APPS;
        }
        st.attention.retain(|h| owner.contains_key(h));
        (st.wins, st.owner, st.tasks) = (list, owner, tasks);
        for (id, hwnd, mon) in freshly_launched {
            self.animate_app_window(&id, hwnd, mon, true);
        }
        self.activated();
        // The last window of the app that is being looked at is gone, so there is nothing to look at.
        if matches!(self.panel(), Some(What::Windows(id)) if !self.st.owner.values().any(|o| o == id)) {
            self.close(!self.soft);
        }
        if let Some(p) = &self.passing {
            if let Some(h) = self.st.wins.iter().find(|w| !w.minimized && !p.known.contains(&w.hwnd)).map(|w| w.hwnd) {
                self.pass_to(h);
            }
        }
    }

    /// Step aside on screens where something covers everything; respect the Start and switcher preferences in games.
    pub fn look_around(&mut self) {
        let foreground = wins::foreground();
        self.sync_snipping(foreground);
        // Start takes focus from the game. Keep checking the window it will return to.
        let front = if self.game && self.panel().is_some() && self.before != 0 && self.screens.iter().any(|s| s.input == foreground) { self.before } else { foreground };
        let mut fs_monitors: Vec<(isize, bool)> = vec![];
        self.reached.clear();
        let is_game_hwnd = |hwnd: isize| {
            let exe = self.st.wins.iter().find(|w| w.hwnd == hwnd).map(|w| w.exe.to_lowercase()).unwrap_or_default();
            exe.contains("\\steamapps\\common\\") || self.st.cfg.games.exes.iter().any(|e| exe.ends_with(&e.to_lowercase())) || wins::listed_game(&exe)
        };
        let game_running = wins::game_running();
        for s in &self.screens {
            let reaches = |w: &wins::Win| !w.minimized && wins::reaches(w.hwnd, s.m.id, s.area(&self.st));
            if self.st.cfg.bar.hide == Hide::Covered && self.st.wins.iter().any(reaches) {
                self.reached.push(s.m.id);
            }
            // What is in front on that screen decides, not only what has the keyboard.
            let top = self.st.wins.iter().find(|w| w.monitor == s.m.id && !w.minimized).map(|w| w.hwnd);
            if let Some(h) = [Some(front), top].into_iter().flatten().find(|h| !wins::screenshot_overlay(*h) && wins::fullscreen(*h) == Some(s.m.id)) {
                fs_monitors.push((s.m.id, is_game_hwnd(h) || game_running));
            }
        }
        let front_is_game = !fs_monitors.is_empty() && (wins::fullscreen(front).is_some() && is_game_hwnd(front) || game_running);
        // ALWAYS inform `keys.rs` when a game is active regardless of `step_aside` so the
        // keyboard hook NEVER injects SendInput(0xE8) into exclusive-fullscreen games!
        keys::IN_GAME.store(front_is_game || game_running, Relaxed);
        let covered: Vec<isize> = fs_monitors
            .into_iter()
            .filter_map(|(mon, is_game)| screen_covered_for_step_aside(self.st.cfg.games.step_aside, true, is_game).then_some(mon))
            .collect();
        let front_is_shell_overlay = self.game && !front_is_game && wins::shell_overlay(front);
        let want_game = step_aside_game(self.st.cfg.games.step_aside, self.game, !covered.is_empty(), front_is_game, front_is_shell_overlay);
        // 150 ms debounce before entering fullscreen/game auto-hide so brief focus transitions
        // never snap the bar off-screen instantaneously; exiting game mode remains instant.
        let now = Instant::now();
        let game = if want_game && !self.game {
            match self.game_debounce {
                Some(until) if now >= until => {
                    self.game_debounce = None;
                    true
                }
                Some(_) => false,
                None => {
                    self.game_debounce = Some(now + Duration::from_millis(150));
                    self.after(Tick::GameDebounce, 155);
                    false
                }
            }
        } else {
            self.game_debounce = None;
            self.cancel(Tick::GameDebounce);
            want_game
        };
        if game != self.game {
            self.game = game;
            self.native_overlay = game && front_is_shell_overlay;
            if game {
                self.close(false);
            }
            // Only toggle keyboard hooks (NEVER `take_over()` -> `taskbar::hide`/`ABM_SETPOS`!)
            // so launcher->splash->game focus blips never disrupt exclusive-fullscreen swapchains.
            self.take_keys();
            for s in &self.screens {
                s.vanish(game);
            }
            self.dirty |= topic::CLOCK;
        } else if game && self.native_overlay != front_is_shell_overlay {
            self.native_overlay = front_is_shell_overlay;
            self.take_keys();
        }
        if let Some(m) = self.revealed {
            // Shown by the pointer at the edge; hidden again once the pointer is elsewhere.
            let near = !covered.contains(&m) && self.screens.iter().any(|s| s.m.id == m && self.near(s));
            let busy = self.shown.panel.is_some()
                || self.shown.menu.is_some()
                || !matches!(self.grab, crate::input::Grab::None)
                || self.in_tray_menu()
                || wins::screenshot_overlay(foreground);
            if !near && !busy {
                self.revealed = None;
            } else {
                self.after(Tick::Look, 400);
            }
        }
        self.covered = covered;
        // The settings stay open next to other windows, but not on top of a video.
        if self.shown.panel.as_ref().is_some_and(|p| matches!(p.what, What::Settings(_)) && !wins::screenshot_overlay(front) && wins::fullscreen(front) == Some(p.monitor)) {
            self.close(false);
        }
        self.aside();
        self.update_live_wallpaper_pause();
    }
    /// Temporarily drop Lumo's overlays out of `HWND_TOPMOST` while Snipping Tool / Win+Shift+S
    /// is open so Settings stays cleanly underneath the capture overlay, then restore afterward.
    fn sync_snipping(&mut self, fg: isize) {
        let active = wins::screenshot_overlay(fg);
        if active && !self.snipping {
            self.snipping = true;
            for s in &self.screens {
                s.set_topmost(false);
            }
        } else if !active && self.snipping {
            self.snipping = false;
            self.snipping_ended_at = Some(Instant::now());
            for s in &self.screens {
                if !self.game && !self.covered.contains(&s.m.id) {
                    s.set_topmost(true);
                }
            }
        }
    }

    /// Show as much of the bar on each screen as is wanted there.
    pub fn aside(&mut self) {
        let now = Instant::now();
        let keep_live = self.st.cfg.alerts.keep_live_visible;
        for n in 0..self.screens.len() {
            let id = self.screens[n].m.id;
            let full = self.covered.contains(&id) || self.game && self.covered.is_empty();
            self.screens[n].keep_off(&self.st, full);
            let s = &self.screens[n];
            let away = full || self.st.cfg.bar.hide == Hide::Always || self.reached.contains(&id);
            // It does not leave from under the pointer, except for something that is full screen.
            if away && !full && s.side == Side::Here && self.revealed.is_none() && self.near(s) {
                self.revealed = Some(id);
                self.after(Tick::Look, 400);
            }
            let s = &self.screens[n];
            let grace = !full && self.grace_until.is_some_and(|(m, until)| m == id && until > now);
            let panel = self.shown.panel.as_ref().filter(|p| p.monitor == id).map(|p| in_the_middle(&self.st, &p.what));
            let cargo = self.shown.cargo.as_ref().is_some_and(|c| s.concerns(c)) || self.taking.as_ref().is_some_and(|t| s.touches(t.size, t.at));
            let menu = self.shown.menu.as_ref().is_some_and(|p| p.monitor == id);
            // A screenshot preview can float above the pill while the other islands stay hidden.
            let shot = panel.is_some() && matches!(self.panel(), Some(What::Shot | What::DropPreview));
            // Nor does the pill, while it is pointed at.
            let pointed = matches!(s.side, Side::Pill | Side::Live)
                && matches!(self.hover, Some((w, Slot::Bar(i), _)) if w == s.input && (i == Island::Pill || (keep_live && i == Island::Activity)));
            let standalone_toast = !full && self.st.standalone_toast().is_some() && self.shown.toast_monitor.unwrap_or(self.st.main) == id;
            let live_float = !full && keep_live && self.st.active_live().is_some();
            let side = Side::of(Scene {
                away,
                revealed: self.revealed == Some(id) || grace,
                used: panel == Some(false) && !shot || panel.is_none() && menu,
                middle: panel == Some(true) || cargo || standalone_toast || self.shown.picker.as_ref().is_some_and(|p| p.monitor == id),
                news: (pointed && s.side == Side::Pill) || shot || self.news(full),
                live: live_float || self.shown.live_drag.is_some(),
            });
            if s.side != side {
                let from = self.along(&self.screens[n]);
                self.screens[n].step_aside(&self.st, self.motion, side, from);
                self.dirty |= topic::CLOCK;
            }
            if pointed {
                self.after(Tick::Look, 400);
            }
        }
    }
    /// Has the pill something to say that is worth coming out for? Over a video only the volume is.
    /// Screenshots route to standalone `Slot::Toast` (never hijacking Pill 2).
    /// Solo floating Live Activity (`keep_live_visible`) is routed to `Side::Live` so ONLY `Island::Activity` shows!
    fn news(&self, full: bool) -> bool {
        let (st, now) = (&self.st, Instant::now());
        let has_pill = st.cfg.bar.order.contains(&Island::Pill);
        let secs = Duration::from_secs(st.cfg.alerts.seconds as u64);
        // A code is offered for longer than anyone wants the pill in the way.
        let code = has_pill && st.code.as_ref().is_some_and(|c| c.until > now && (c.copied || c.until - now + secs > CODE));
        let in_pill = has_pill && st.cfg.alerts.anchor == NotifyAnchor::InPill;
        let toast = in_pill && st.toast.as_ref().is_some_and(|t| t.shot_id.is_none() && t.active(now));
        let app_vol = has_pill && st.app_vol_osd.as_ref().is_some_and(|o| o.until > now);
        let undo = has_pill && st.undo.as_ref().is_some_and(|u| u.active(now));
        let shelf_drag = has_pill && st.drag_over_shelf;
        (has_pill && (app_vol || st.volume_until.is_some_and(|t| t > now) || st.brightness_level().is_some())) || !full && (toast || code || undo || shelf_drag)
    }
    /// Where the pointer is on the desktop. Automatic checks only pretend to have one.
    pub fn pointer(&self) -> (i32, i32) {
        if self.run.hands_off {
            self.last
        } else {
            util::cursor()
        }
    }
    /// How far the pointer is from the active bar edge(s) on this screen (checks BOTH Top and Bottom when split!).
    pub fn depth(&self, s: &Overlay) -> Option<i32> {
        let (x, y) = self.pointer();
        if util::monitor_at(x, y) != s.m.id {
            return None;
        }
        let d_bot = s.m.y + s.m.h - y;
        let d_top = y - s.m.y;
        if self.st.cfg.bar.has_split_edges() {
            Some(d_bot.min(d_top))
        } else if self.st.cfg.bar.edge == Edge::Bottom {
            Some(d_bot)
        } else {
            Some(d_top)
        }
    }
    /// Where along the bar the pointer is, if it is on that screen.
    fn along(&self, s: &Overlay) -> Option<f32> {
        let (x, y) = self.pointer();
        (util::monitor_at(x, y) == s.m.id).then(|| s.point(x - s.m.x, 0).0)
    }
    pub fn at_edge(&self, s: &Overlay) -> bool {
        self.depth(s).is_some_and(|d| (d as f32) <= (6.0 * s.scale).max(4.0))
    }
    fn near(&self, s: &Overlay) -> bool {
        self.depth(s).is_some_and(|d| (d as f32) < 80.0 * s.scale)
    }

    fn power(&mut self) -> bool {
        let before = self.st.battery;
        let b = power::battery();
        if b != before {
            self.st.battery = b;
            self.dirty |= topic::POWER;
        }
        power_source_changed(before, b)
    }
    fn refresh_power(&mut self) {
        if self.to.power.is_some() {
            self.send_power(power::Pick::Refresh);
        }
        if self.to.light.is_some() {
            self.send_light(power::Cmd::Refresh);
        }
    }
    /// Give the time since the last look to the app that was in front, unless nobody was there.
    fn screen_time(&mut self) {
        let now = util::now();
        let secs = now - self.used.1;
        self.used.1 = now;
        if self.visible && (1..=300).contains(&secs) && util::idle_seconds() < 180 && !self.used.0.is_empty() {
            let id = self.used.0.clone();
            self.st.screen.add(self.st.today(), &id, secs);
            self.unsaved.screen = true;
            self.after(Tick::Save, 60_000);
            self.dirty |= topic::SCREEN;
        }
    }

    // Panels.

    pub fn panel(&self) -> Option<&What> {
        self.shown.panel.as_ref().map(|p| &p.what)
    }
    /// The screen to open something on when nobody said which.
    pub fn here(&self) -> isize {
        let (x, y) = util::cursor();
        let m = util::monitor_at(x, y);
        if self.screens.iter().any(|s| s.m.id == m) {
            m
        } else {
            self.st.monitor
        }
    }
    pub fn screen(&self, id: isize) -> Option<&Overlay> {
        self.screens.iter().find(|s| s.m.id == id)
    }

    /// Open a panel. `from`: what it belongs to; found out when not given.
    pub fn open(&mut self, what: What, monitor: Option<isize>, from: Option<Rect>) {
        self.open_with_history(what, monitor, from, true);
    }

    /// Open a panel with explicit control over whether to push the previous panel onto `st.panel_back`.
    pub fn open_with_history(&mut self, what: What, monitor: Option<isize>, from: Option<Rect>, push_history: bool) {
        self.clear_tray_menu();
        self.close_menu();
        self.cancel(Tick::Unhover);
        // A screen that has just lost its bar cannot show anything.
        let monitor = monitor.filter(|m| self.screen(*m).is_some()).unwrap_or_else(|| match &self.shown.panel {
            Some(p) => p.monitor,
            None => self.here(),
        });
        // Preserve the owning island & back-stack when navigating into sub-panels from an already open bar panel!
        if push_history {
            if let Some(prev) = self.shown.panel.as_ref().filter(|p| p.monitor == monitor && p.what != what) {
                let prev_owner = self.st.panel_anchor.or_else(|| crate::overlay::panel_owner(&self.st, &prev.what));
                let is_anchored_sub = matches!(what, What::Vault | What::Accounts | What::Shelf | What::Voice);
                let is_same_island_sub = is_anchored_sub
                    || matches!(
                        what,
                        What::Tools
                            | What::Calc
                            | What::Convert
                            | What::Disk
                            | What::Spaces
                            | What::EditSpace
                            | What::Habits
                            | What::Notes
                            | What::Clips
                            | What::Mail
                            | What::Weather
                            | What::Ai
                            | What::Widget(_)
                            | What::Music
                            | What::Call
                            | What::Update
                            | What::Uninstall
                    );
                if let Some(owner) = prev_owner.filter(|_| is_same_island_sub) {
                    if is_anchored_sub {
                        self.st.panel_anchor = Some(owner);
                    }
                    if self.st.panel_back.last() != Some(&prev.what) {
                        self.st.panel_back.push(prev.what.clone());
                    }
                } else {
                    self.st.panel_anchor = None;
                    self.st.panel_back.clear();
                }
            } else if self.shown.panel.is_none() {
                self.st.panel_anchor = None;
                self.st.panel_back.clear();
            }
        }
        let island = crate::overlay::panel_owner(&self.st, &what).unwrap_or(match &what {
            What::Windows(_) => Island::Apps,
            _ => Island::Pill,
        });
        let from = from.or_else(|| {
            let s = self.screen(monitor)?;
            let fallback = || s.island(island).or_else(|| s.island(Island::Pill)).or_else(|| s.bar.first().map(|b| b.1.rect));
            if !self.st.cfg.bar.floating_panels || crate::overlay::panel_owner(&self.st, &what).is_none() {
                return fallback();
            }
            // Keyboard shortcuts and deeper Quick settings pages use the same button as a click.
            let target = if matches!(what, What::Quick(_)) { &What::Quick(Quick::Main) } else { &what };
            let bar = s.surface(Slot::Bar(island)).or_else(|| s.surface(Slot::Bar(Island::Pill))).or_else(|| s.bar.first().map(|b| &b.1))?;
            let button = bar.page.out.spots.iter().find(|b| matches!(&b.act, Act::Toggle(w) if w == target));
            Some(button.map_or(bar.rect, |b| b.r.offset(bar.rect.x, bar.rect.y)))
        });
        if self.game {
            if let Some(screen) = self.screen(monitor) {
                screen.vanish(false);
            }
        }
        let fresh = self.panel() != Some(&what);
        let was = std::mem::take(&mut self.soft);
        // Preserve user drag offset when navigating in-place within the same owning panel!
        let keep_offset = self
            .shown
            .panel
            .as_ref()
            .filter(|p| p.monitor == monitor && crate::overlay::panel_owner(&self.st, &p.what) == crate::overlay::panel_owner(&self.st, &what))
            .map_or((0.0, 0.0), |p| p.offset);
        self.shown.panel = Some(Panel { what: what.clone(), monitor, from: from.unwrap_or(rect(0.0, 0.0, 0.0, 0.0)), offset: keep_offset });
        self.passing = None;
        self.shown.tip = None;
        self.st.monitor = monitor;
        self.focus = None;
        self.set_field(None);
        if fresh {
            self.switch_cursor = matches!(what, What::Switcher).then(|| self.pointer());
        }
        if fresh || was {
            self.prepare(&what);
        }
        self.dirty |= topic::VIEW;
        // A game can keep recentering the pointer until it loses foreground focus.
        let switcher = what == What::Switcher;
        if !self.run.hands_off && (!switcher || self.game || wins::fullscreen(wins::foreground()).is_some() || win::cursor_confined()) {
            if let Some(h) = self.screen(monitor).map(|s| s.input) {
                let front = wins::foreground();
                if front != h {
                    if !self.screens.iter().any(|s| s.input == front) {
                        self.before = front;
                    }
                    win::focus(h);
                }
                if switcher && wins::foreground() == h {
                    win::release_cursor();
                    self.switch_cursor = Some(self.pointer());
                }
            }
        }
    }
    /// Open by pointing: no keyboard, and it leaves with the pointer.
    pub fn open_soft(&mut self, what: What, monitor: isize, from: Rect) {
        self.shown.panel = Some(Panel { what, monitor, from, offset: (0.0, 0.0) });
        self.shown.tip = None;
        self.soft = true;
        self.dirty |= topic::VIEW;
    }
    /// Have ready what a panel is going to show.
    fn prepare(&mut self, w: &What) {
        self.st.mixer = false;
        let watch = matches!(w, What::Quick(Quick::Sound));
        let _ = self.to.audio.send(audio::Cmd::Watch(watch));
        match w {
            What::Start => {
                // Ensure native Windows Start / Search overlay is never stuck open behind Lumo Start!
                let fg = wins::foreground();
                if fg != 0 && !self.game && wins::shell_overlay(fg) {
                    unsafe {
                        let _ = PostMessageW(Some(util::hwnd(fg)), WM_CANCELMODE, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
                    }
                }
                self.st.drafts.insert(Field::Search, TextBox::default());
                (self.st.results, self.st.selected, self.st.search_selected) = (vec![], 0, 0);
                self.st.start_page = 0;
                self.st.open_group = None;
                self.st.start_editing = false;
                self.set_field(Some(Field::Search));
                self.refresh_apps();
                if self.st.cfg.search.recent {
                    jobs::recent(&self.link);
                }
            }
            What::Clips => self.open_clips(),
            What::Home => {
                self.st.day = self.st.today();
                self.st.selected_day = self.st.day;
                self.st.now = util::local_now();
                self.st.home_drawer = None;
                self.st.timer_expanded = false;
                self.st.timer_presets_open = false;
                self.st.home_focus = HomeFocus::None;
                self.st.home_split.set(0.50);
                self.cancel(Tick::HomeLeave);
                self.cancel(Tick::HomeAnim);
                self.later(Tick::Stats, 320);
                if self.st.current_weather.is_none() {
                    jobs::weather(&self.link, self.st.cfg.weather.town.as_ref());
                }
            }
            What::Music => {
                if self.st.lyrics_open {
                    self.request_lyrics();
                }
            }
            What::Call => {}
            What::Weather => {
                self.st.weather_anim_t = 0.0;
                if self.motion.reduced {
                    self.st.weather_reveal.set(1.0);
                } else {
                    self.st.weather_reveal.set(0.0);
                    self.st.weather_reveal.go(Instant::now(), 1.0, Some(lumo_motion::Spring::new(11.0, 0.86)));
                    self.later(Tick::WeatherAnim, 33);
                }
                if self.st.current_weather.is_none() || self.st.weather.is_none() {
                    jobs::weather(&self.link, self.st.cfg.weather.town.as_ref());
                }
            }
            What::Calc => {
                if self.st.calc_mode == CalcMode::Convert {
                    if self.st.draft(Field::Convert).trim().is_empty() {
                        self.st.drafts.insert(Field::Convert, TextBox::new("1"));
                    }
                    self.set_field(Some(Field::Convert));
                } else {
                    self.set_field(None);
                }
            }
            What::Convert => {
                self.st.calc_mode = CalcMode::Convert;
                if self.st.draft(Field::Convert).trim().is_empty() {
                    self.st.drafts.insert(Field::Convert, TextBox::new("1"));
                }
                self.set_field(Some(Field::Convert));
            }
            What::Disk => {
                self.st.disk_report = None;
                self.st.disk_clean_result = None;
                self.st.disk_clean_progress = 0.0;
                self.st.disk_clean_label.clear();
                self.st.usb_locked = None;
                self.animate_disk_reveal();
                jobs::usb_list(&self.link);
                if self.st.disk_breakdown.is_none() || !self.st.disk_loading {
                    self.st.disk_loading = true;
                    jobs::disk_scan_all(&self.link, false);
                }
            }
            What::Tasks => {
                self.st.tasks_mgr.ctx_menu = None;
                self.refresh_tasks_snapshot();
                if self.st.tasks_mgr.tab == TaskTab::Startup && self.st.startup_apps.is_empty() {
                    jobs::startup(&self.link);
                }
                let ms = if self.st.tasks_mgr.snapshot.is_none() {
                    450
                } else {
                    match self.st.tasks_mgr.tab {
                        TaskTab::Performance => 1500,
                        TaskTab::Processes | TaskTab::Details => 2500,
                        TaskTab::Services => 5000,
                        TaskTab::Startup => 0,
                    }
                };
                if ms > 0 {
                    self.after(Tick::Tasks, ms);
                }
            }
            What::Voice => {
                self.st.voice.error = None;
                self.st.voice.creating_preset = false;
                self.st.voice_ptt_capturing = false;
                jobs::voice_devices(&self.link);
                let meters = self
                    .st
                    .voice
                    .engine
                    .as_ref()
                    .map_or_else(os::voice::VoiceMeters::default, |e| e.meters());
                self.st.voice_ptt_active = meters.ptt_active;
                self.st.voice.meters = meters;
                self.later(Tick::VoiceMeters, 33);
            }
            What::Spaces => {
                if self.st.apps.is_empty() {
                    self.apps_at = None;
                }
                self.refresh_apps();
                self.resolve_default_spaces();
                for sp in &self.st.cfg.spaces.items {
                    for app in &sp.apps {
                        if !app.target.is_empty() && !app.target.starts_with("http") && !self.st.icons.borrow().contains_key(&app.target) {
                            self.st.wanted.borrow_mut().insert(app.target.clone());
                        }
                    }
                }
                let mon = self.st.monitor;
                jobs::open_apps_count(&self.link, mon);
            }
            What::EditSpace => {
                if self.st.apps.is_empty() {
                    self.apps_at = None;
                }
                self.refresh_apps();
                if let Some(d) = &self.st.space_draft {
                    for app in &d.apps {
                        if !app.target.is_empty() && !app.target.starts_with("http") && !self.st.icons.borrow().contains_key(&app.target) {
                            self.st.wanted.borrow_mut().insert(app.target.clone());
                        }
                    }
                }
            }
            What::Habits => {
                self.st.day = self.st.today();
                self.st.drafts.insert(Field::Habit, TextBox::default());
            }
            What::Notifications => {
                self.st.day = self.st.today();
                self.st.now = util::local_now();
            }
            What::Background => {
                jobs::background(&self.link, self.st.tray.clone());
            }
            What::Ai | What::Widget(Island::Ai) => {
                jobs::ai_status(&self.link);
                let conns = self.st.cfg.ai.effective_connections();
                if !conns.is_empty() {
                    jobs::poll_ai_accounts(&self.link, conns, true);
                }
                self.after(Tick::Limits, 0);
                self.after(Tick::AiStatus, 2500);
            }
            What::Accounts => {
                jobs::detect_proton_cli(&self.link);
                let conns = self.st.cfg.ai.effective_connections();
                if !conns.is_empty() {
                    jobs::poll_ai_accounts(&self.link, conns, false);
                }
            }
            What::Vault => {
                self.st.vault.last_activity = Instant::now();
                self.st.vault.error = None;
                jobs::detect_proton_cli(&self.link);
                if self.st.vault.unlocked {
                    self.set_field(Some(Field::VaultSearch));
                    self.later(Tick::VaultTotp, 1000);
                }
            }
            What::Mail => {
                self.st.mail.error = None;
                let link = self.link.clone();
                util::thread("proton-bridge-probe", move || {
                    link.send(Msg::ProtonBridge(os::mail::detect_proton_bridge()));
                });
                if self.st.mail_accounts().is_empty() {
                    self.st.mail.setup = true;
                    self.set_field(Some(Field::MailEmail));
                } else {
                    self.st.mail.setup = false;
                    // Instant 0 ms local disk header cache hydration before background IMAP delta sync.
                    let folder = self.st.mail.folder;
                    let cached = os::mail::load_cached_folder("", folder);
                    self.st.mail.seed_cached_folder(folder, cached);
                    self.sync_mail(false);
                }
            }
            What::Quick(q) => {
                self.send_power(power::Pick::Refresh);
                self.send_light(power::Cmd::Refresh);
                jobs::night_light(&self.link);
                jobs::usb_list(&self.link);
                match q {
                    Quick::Wifi | Quick::Bluetooth => {
                        self.forget_password();
                        self.after(Tick::Rescan, 0);
                    }
                    Quick::Main => {
                        self.st.quick_page = 0;
                        let _ = self.to.net.send(net::Cmd::Refresh);
                    }
                    _ => {}
                }
            }
            What::Update if self.st.update.release.is_none() => self.look_for_update(),
            What::Changelog => {
                self.st.changelog_version = Version::own();
                if self.st.changelog_notes.is_empty() {
                    if let Some(r) = self.st.update.release.as_ref().filter(|r| r.version == Version::own()) {
                        self.st.changelog_notes = r.notes.clone();
                    } else if self.st.update.release.is_none() {
                        self.look_for_update();
                    }
                }
            }
            What::Widget(Island::Wallpaper) => {
                self.wallpaper();
                jobs::wallpapers(&self.link);
            }
            What::Widget(Island::ScreenTime) => {
                self.st.screen_day = 0;
                self.screen_time();
            }
            What::Widget(Island::Memory) => {
                // Keep existing rows in place so scrolling never jumps on re-open; refresh startup apps only when stale.
                self.later(Tick::Stats, 0);
                if self.st.startup_apps.is_empty() || self.st.startup_loaded_at.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
                    jobs::startup(&self.link);
                }
            }
            What::Widget(Island::Disk) => {
                self.st.top.clear();
                self.later(Tick::Stats, 0);
                if self.st.disk_summary.is_none() && !self.st.disk_loading {
                    self.st.disk_loading = true;
                    jobs::disk_summary(&self.link);
                }
            }
            What::Widget(Island::Cpu | Island::Network) => {
                self.st.top.clear();
                self.later(Tick::Stats, 0);
            }
            What::Notes => {
                if self.st.active_note.is_none() {
                    self.st.active_note = self.st.quick_notes.first().map(|n| n.id);
                }
                self.load_note_drafts();
            }
            What::Settings(_) => {
                let c = &self.st.cfg;
                for (f, t) in [(Field::Name, &c.general.name), (Field::Font, &c.look.font), (Field::Accent, &c.look.accent), (Field::Github, &c.feeds.github)] {
                    self.st.drafts.insert(f, TextBox::new(t));
                }
                jobs::settings_probes(&self.link);
            }
            _ => {}
        }
        // Reclaim WARP/D2D scratch lazily well after the open animation finishes.
        self.after(Tick::Trim, 2200);
    }
    /// Close what is open. `back`: return the keyboard to whoever had it.
    pub fn close(&mut self, back: bool) {
        self.clear_tray_menu();
        self.close_menu();
        self.shown.tip = None;
        let Some(p) = self.shown.panel.take() else { return };
        if p.what == What::Switcher {
            self.clear_switch();
        }
        self.st.timer_expanded = false;
        self.st.timer_presets_open = false;
        self.st.home_focus = HomeFocus::None;
        self.st.home_split.set(0.50);
        self.cancel(Tick::HomeLeave);
        self.cancel(Tick::HomeAnim);
        self.cancel(Tick::SettingsNavScroll);
        self.st.start_all_apps = false;
        self.st.start_editing = false;
        self.st.open_group = None;
        self.st.start_drag = None;
        self.st.group_pop = None;
        self.st.quick_page = 0;
        self.st.start_page = 0;
        self.st.search_selected = 0;
        self.st.page_swipe_dir = 0;
        self.cancel(Tick::Lyrics);
        if p.what == What::Music {
            self.st.lyrics_open = false;
        }
        if p.what == What::Changelog {
            self.dismiss_changelog();
        }
        if p.what == What::Mail {
            self.st.mail.clear_reader();
            self.st.mail.clear_selection();
            self.st.drafts.remove(&Field::MailReply);
            self.st.drafts.remove(&Field::MailForwardTo);
            self.st.drafts.remove(&Field::MailForwardNote);
        }
        if p.what == What::Clips {
            self.st.clips_selecting = false;
            self.st.clips_selected.clear();
        }
        if p.what == What::Uninstall && self.st.uninstall.as_ref().is_none_or(|u| !u.running) {
            self.st.uninstall = None;
        }
        if p.what == What::Vault {
            self.st.vault.revealed_id = None;
            self.st.drafts.remove(&Field::VaultPassword);
            self.st.drafts.remove(&Field::Vault2FA);
            self.st.drafts.remove(&Field::VaultApiSecret);
            self.cancel(Tick::VaultTotp);
        }
        if matches!(p.what, What::Ai | What::Accounts) {
            self.st.drafts.remove(&Field::AiSecret);
        }
        if matches!(p.what, What::Settings(_)) {
            self.st.icons.borrow_mut().retain(|k, _| !k.starts_with(crate::icons::WALL_PRESET));
        }
        self.st.drafts.remove(&Field::MailPassword);
        self.st.drafts.remove(&Field::SettingsSearch);
        self.st.drafts.remove(&Field::VoicePresetName);
        self.st.voice.creating_preset = false;
        self.st.panel_anchor = None;
        self.st.panel_back.clear();
        if self.st.capturing_shortcut.take().is_some() {
            keys::CAPTURING.store(false, Relaxed);
        }
        self.cancel(Tick::VoiceMeters);
        self.cancel(Tick::DiskReveal);
        self.cancel(Tick::Tasks);
        self.cancel(Tick::WeatherAnim);
        if p.what == What::Tasks {
            if let Ok(mut g) = self.tasks_sampler.lock() {
                *g = None;
            }
            self.tasks_sampling = false;
            self.st.tasks_mgr.snapshot = None;
            self.st.tasks_mgr.ctx_menu = None;
            self.st.drafts.remove(&Field::TasksSearch);
            // Evict transient task-process icons so RAM drops immediately back under baseline
            // while preserving tray icons, pinned apps, custom icon overrides, and live activity icons!
            let mut keep: HashSet<String> = self
                .st
                .tasks
                .iter()
                .map(|t| t.id.clone())
                .chain(self.st.apps.iter().map(|a| a.id.clone()))
                .chain(self.st.taskbar_pins.iter().cloned())
                .chain(self.st.cfg.bar.icons.values().cloned())
                .collect();
            for c in &self.st.live_calls {
                keep.insert(c.activity.icon_key.clone());
            }
            if let Some(c) = &self.st.live_call {
                keep.insert(c.activity.icon_key.clone());
            }
            if let Some(r) = &self.st.live_recording {
                keep.insert(r.activity.icon_key.clone());
            }
            let keep_key = |k: &String| {
                k.starts_with("tray:")
                    || keep.contains(k)
                    || k.starts_with(crate::icons::MAIL_BRAND)
                    || k.starts_with(crate::icons::BRAND)
                    || k.starts_with(crate::icons::WALL_PRESET)
                    || k.starts_with(crate::icons::FACE)
            };
            {
                let mut icons = self.st.icons.borrow_mut();
                icons.retain(|k, _| keep_key(k));
                icons.shrink_to_fit();
            }
            {
                let mut lru = self.st.icon_lru.borrow_mut();
                lru.retain(|k, _| keep_key(k));
                lru.shrink_to_fit();
            }
            {
                let mut cols = self.st.icon_colors.borrow_mut();
                cols.retain(|k, _| keep_key(k));
                cols.shrink_to_fit();
            }
            self.after(Tick::Trim, 350);
        }
        if p.what == What::Weather {
            self.st.weather_menu = false;
            self.st.weather_reveal.set(1.0);
        }
        self.shown.dragging_panel = false;
        // Cursor-aware dwell window: keep the bar up while the pointer is near/over it or closing a menu,
        // otherwise blend straight off the edge in one seamless reverse motion (no naked-island freeze!).
        let near_bar = matches!(p.what, What::Menu(_))
            || self.revealed == Some(p.monitor)
            || self.screens.iter().any(|s| s.m.id == p.monitor && self.near(s));
        let dwell_ms = if near_bar { 700 } else { 140 };
        self.grace_until = Some((p.monitor, Instant::now() + Duration::from_millis(dwell_ms)));
        self.later(Tick::Aside, dwell_ms + 10);
        self.commit_field();
        self.set_field(None);
        self.forget_password();
        if matches!(p.what, What::Welcome(_)) && !self.st.cfg.general.welcomed {
            self.set(|c| c.general.welcomed = true);
        }
        let _ = self.to.audio.send(audio::Cmd::Watch(false));
        if self.watching_call.take().is_some() {
            audio::stop_call_levels();
        }
        self.focus = None;
        self.soft = false;
        self.switch_cursor = None;
        self.dirty |= topic::VIEW;
        self.after(Tick::Trim, 400);
        let mine = wins::foreground();
        if back && self.before != 0 && self.screens.iter().any(|s| s.input == mine) {
            // The window that was in front may be the one that was just closed.
            let next = Some(self.before).filter(|w| wins::exists(*w)).or_else(|| self.st.wins.iter().find(|w| !w.minimized && wins::exists(w.hwnd)).map(|w| w.hwnd));
            if let Some(w) = next {
                wins::activate(w);
            }
        }
        self.before = 0;
        if self.game && self.shown.panel.is_none() && self.shown.menu.is_none() {
            if let Some(screen) = self.screen(p.monitor) {
                screen.vanish(true);
            }
        }
    }
    pub fn forget_password(&mut self) {
        self.st.wifi_ask = None;
        self.st.drafts.remove(&Field::WifiPassword);
    }
    pub fn close_menu(&mut self) {
        if let Some(m) = self.shown.menu.take() {
            self.focus = None;
            self.shown.dragging_panel = false;
            self.grace_until = Some((m.monitor, Instant::now() + Duration::from_millis(850)));
            self.later(Tick::Aside, 860);
            if self.game && self.shown.panel.is_none() {
                if let Some(screen) = self.screen(m.monitor) {
                    screen.vanish(true);
                }
            }
            self.dirty |= topic::VIEW;
        }
    }
    pub fn open_menu(&mut self, what: What, monitor: isize, x: f32, y: f32) {
        self.clear_tray_menu();
        self.shown.tip = None;
        self.cancel(Tick::Tip);
        self.focus = None;
        if self.game {
            if let Some(screen) = self.screen(monitor) {
                screen.vanish(false);
            }
        }
        self.shown.menu = Some(Panel { what, monitor, from: rect(x, y, 0.0, 0.0), offset: (0.0, 0.0) });
        self.dirty |= topic::VIEW;
        if !self.run.hands_off {
            if let Some(h) = self.screen(monitor).map(|s| s.input) {
                if wins::foreground() != h {
                    self.before = wins::foreground();
                    win::focus(h);
                }
            }
        }
    }
    /// Whether this is already open, in any of its variants.
    pub fn is_open(&self, w: &What, monitor: isize) -> bool {
        self.shown.panel.as_ref().is_some_and(|p| p.monitor == monitor && (p.what == *w || matches!((&p.what, w), (What::Quick(_), What::Quick(_)))))
    }

    // Things that happen to the user.

    fn notes(&mut self, e: notify::Event) {
        if self.to.notes.is_none() {
            // Read before they were switched off.
            return;
        }
        match e {
            notify::Event::Denied => self.st.notes_denied = true,
            notify::Event::All(mut v, mut new) => {
                self.st.notes_denied = false;
                // Filter out phantom/empty shell notifications (blank title AND blank body) AND tombstones.
                v.retain(State::is_visible_note);
                self.note_tombstones.filter(&mut v, &mut new, Instant::now());
                // Merge active Lumo-delivered Mail notifications so clicking them opens `What::Mail` directly.
                for (_, _, _, mn) in &self.mail_notifs {
                    if !v.iter().any(|existing| existing.id == mn.id) {
                        v.insert(0, mn.clone());
                    }
                }
                self.st.notes = v;
                // Pictures of people go when their messages do.
                let notes = &self.st.notes;
                self.st.icons.borrow_mut().retain(|k, _| k.strip_prefix(FACE).is_none_or(|p| notes.iter().any(|n| n.face.as_ref().is_some_and(|f| f.path == p))));
                let fresh: Vec<_> = self.st.notes.iter().filter(|n| new.contains(&n.id) && !self.st.cfg.alerts.muted.contains(&n.aumid)).cloned().collect();
                for n in fresh.into_iter().rev() {
                    self.toast(n);
                }
            }
        }
        self.dirty |= topic::NOTES;
    }
    /// Dismiss a single notification on the first try: record shell-side tombstones BEFORE
    /// sending `notify::Cmd::Remove` so any in-flight `Event::All` can never boomerang it back.
    pub fn dismiss(&mut self, id: u32) {
        let now = Instant::now();
        let existing = self
            .st
            .notes
            .iter()
            .find(|n| n.id == id)
            .or_else(|| self.st.toast.as_ref().filter(|t| t.note.id == id).map(|t| &t.note))
            .or_else(|| self.st.toast_queue.iter().find(|t| t.note.id == id).map(|t| &t.note))
            .cloned();
        self.note_tombstones.dismiss(id, existing.as_ref(), now);
        self.mail_notifs.retain(|(nid, _, _, _)| *nid != id);
        if id != 0 {
            if id < 0x7E00_0000 {
                self.to.notes(notify::Cmd::Remove(id));
            }
            self.st.notes.retain(|n| n.id != id);
        }
        if let Some(n) = &existing {
            let group_key = State::note_group_key(n);
            if !self.st.notes.iter().any(|m| State::note_group_key(m) == group_key) {
                self.st.expanded_note_groups.remove(&group_key);
            }
        }
        self.st.toast_queue.retain(|t| t.note.id != id || id == 0);
        if self.st.toast.as_ref().is_some_and(|t| t.note.id == id) {
            self.advance_toast();
        }
        self.dirty |= topic::NOTES | topic::PILL | topic::VIEW;
    }
    /// Dismiss an entire collapsed notification stack (`group_key`) on the first click.
    pub fn dismiss_group(&mut self, group_key: &str) {
        let key = group_key.trim().to_ascii_lowercase();
        if key.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut removed: Vec<notify::Note> = self.st.notes.iter().filter(|n| State::note_group_key(n) == key).cloned().collect();
        if let Some(t) = self.st.toast.as_ref().filter(|t| State::note_group_key(&t.note) == key) {
            removed.push(t.note.clone());
        }
        for t in &self.st.toast_queue {
            if State::note_group_key(&t.note) == key {
                removed.push(t.note.clone());
            }
        }
        for n in &removed {
            self.note_tombstones.dismiss(n.id, Some(n), now);
            self.mail_notifs.retain(|(nid, _, _, _)| *nid != n.id);
            if n.id != 0 && n.id < 0x7E00_0000 {
                self.to.notes(notify::Cmd::Remove(n.id));
            }
        }
        self.st.notes.retain(|n| State::note_group_key(n) != key);
        self.st.expanded_note_groups.remove(&key);
        self.st.toast_queue.retain(|t| State::note_group_key(&t.note) != key);
        if self.st.toast.as_ref().is_some_and(|t| State::note_group_key(&t.note) == key) {
            self.advance_toast();
        }
        self.dirty |= topic::NOTES | topic::PILL | topic::VIEW;
    }
    /// Clear all notifications on the first click with tombstones for every visible note + clear timestamp.
    pub fn clear_all_notes(&mut self) {
        let now = Instant::now();
        let mut all = self.st.notes.clone();
        if let Some(t) = &self.st.toast {
            all.push(t.note.clone());
        }
        all.extend(self.st.toast_queue.iter().map(|t| t.note.clone()));
        self.note_tombstones.clear_all(&all, util::now(), now);
        self.mail_notifs.clear();
        self.to.notes(notify::Cmd::Clear);
        self.st.notes.clear();
        self.st.expanded_note_groups.clear();
        self.st.toast = None;
        self.st.toast_queue.clear();
        self.dirty |= topic::NOTES | topic::PILL | topic::VIEW;
    }
    pub fn quiet(&self) -> bool {
        self.st.cfg.alerts.do_not_disturb || self.st.timer.as_ref().is_some_and(|t| t.focus && t.paused.is_none())
    }
    /// Let the pill say something.
    pub fn toast(&mut self, n: notify::Note) {
        // The same thing said twice: by a program and by the phone, or as a balloon that Windows
        // turns into a notification.
        let text = format!("{}\n{}", n.title, n.body);
        let again = self.said.0 == text && self.said.1.elapsed() < Duration::from_secs(4);
        self.said = (text, Instant::now());
        if again {
            return;
        }
        // The agents of T3 Code are told about by `agents`, which knows the thread.
        if self.st.cfg.alerts.agents != Agents::Off && self.st.t3().is_some_and(|a| a.id == self.st.sender(&n)) {
            return;
        }
        let secs = Duration::from_secs(self.st.cfg.alerts.seconds as u64);
        if self.st.cfg.alerts.codes {
            if let Some(d) = lumo_core::codes::find(&format!("{}\n{}", n.title, n.body)) {
                let from = if n.title.is_empty() { n.app.clone() } else { n.title.clone() };
                self.keep(StashKind::Code { code: d.clone(), from: from.clone() });
                self.st.code = Some(Code { digits: d, from, copied: false, copied_at: None, compact: false, until: Instant::now() + CODE });
                self.dirty |= topic::PILL;
                return;
            }
        }
        if self.st.cfg.alerts.in_pill && !self.quiet() {
            self.enqueue_toast(Toast::new(n, secs, To::Sender), false);
        }
    }
    /// Enqueue a toast so a new incoming notification immediately bounces onto the SAME card
    /// (`App · N more`), pushing any unexpired previous notification into the queue cleanly.
    pub fn enqueue_toast(&mut self, mut toast: Toast, immediate: bool) {
        let now = Instant::now();
        toast.until = now + toast.duration;
        self.shown.toast_monitor = Some(self.here());
        let dup = (toast.note.id != 0
            && (self.st.toast.as_ref().is_some_and(|t| t.active(now) && t.note.id == toast.note.id)
                || self.st.toast_queue.iter().any(|t| t.note.id == toast.note.id)))
            || (toast.note.id == 0
                && self.st.toast.as_ref().is_some_and(|t| t.active(now) && t.note.title == toast.note.title && t.note.body == toast.note.body));
        if dup && !immediate {
            return;
        }
        toast.shown_at = now;
        if let Some(prev) = self.st.toast.take().filter(|t| t.active(now) && t.shot_id.is_none()) {
            // Only keep `prev` in the queue if it just arrived in the same simultaneous burst
            // (< 1.2s on screen); otherwise let the new notification replace it cleanly without
            // replaying already-read notifications later.
            if now.saturating_duration_since(prev.shown_at) < Duration::from_millis(1200) && self.st.toast_queue.len() < 20 {
                self.st.toast_queue.push_front(prev);
            }
        }
        self.st.toast = Some(toast);
        self.dirty |= topic::NOTES | topic::PILL;
    }
    /// Advance to the next queued notification on the exact same toast surface (or trigger bouncy collapse if empty).
    pub fn advance_toast(&mut self) {
        if let Some(mut next) = self.st.toast_queue.pop_front() {
            let now = Instant::now();
            next.paused_left = None;
            next.until = now + next.duration;
            self.st.toast = Some(next);
        } else {
            self.st.toast = None;
        }
        self.dirty |= topic::NOTES | topic::PILL;
    }
    /// A message of our own.
    pub fn say(&mut self, title: &str, body: &str) {
        let n = notify::Note { id: 0, app: lumo_core::APP.into(), aumid: String::new(), title: title.into(), body: body.into(), at: util::now(), face: None, link: None };
        self.enqueue_toast(Toast::new(n, Duration::from_secs(self.st.cfg.alerts.seconds as u64), To::Sender), false);
        crate::uia::announce(self, &format!("{title} {body}"));
    }
    /// Whether the tray icons are shown in a panel, which has the keyboard. On the bar they leave it where it is.
    fn tray_in_panel(&self) -> bool {
        self.panel() == Some(&What::Quick(Quick::Main))
    }
    /// A tray app can only take focus for its menu if the foreground app grants it. Until the menu is gone the bar stays
    /// below it.
    pub fn begin_tray_menu(&mut self, input: isize, window: isize, pid: u32) {
        if pid == 0 || self.run.hands_off {
            return;
        }
        let panel = self.tray_in_panel();
        if panel && wins::foreground() != input {
            win::focus(input);
        }
        self.tray_menu = Some(TrayMenu { window, pid, input, focus: MenuFocus::Waiting });
        // On the bar nothing waits to be closed, so a slow program may take its time.
        self.later(Tick::TrayMenu, if panel { 500 } else { 3000 });
    }

    pub fn resume_tray_input(&mut self, input: isize) {
        if !self.run.hands_off && self.tray_in_panel() && self.tray_menu.as_ref().is_some_and(|menu| menu.input == input) && wins::foreground() != input {
            win::focus(input);
        }
    }

    /// Is the menu of a tray icon open, or about to be? The bar does not leave from under it.
    fn in_tray_menu(&self) -> bool {
        self.tray_menu.as_ref().is_some_and(|m| matches!(m.focus, MenuFocus::Waiting) || wins::menu_of(m.pid, |h| self.st.wins.iter().any(|w| w.hwnd == h)))
    }
    fn clear_tray_menu(&mut self) {
        self.tray_menu = None;
        self.cancel(Tick::TrayMenu);
    }

    fn tray_foreground(&mut self, settled: bool) {
        let Some(menu) = &mut self.tray_menu else { return };
        let front = wins::foreground();
        let foreground = if front == menu.input {
            Foreground::Panel
        } else if wins::pid(util::hwnd(front)) == menu.pid {
            Foreground::Owner
        } else {
            Foreground::Elsewhere
        };
        match menu.focus.change(foreground, settled, wins::exists(menu.window)) {
            tray_menu::Action::KeepWaiting => {}
            tray_menu::Action::TrackOwner => {
                menu.focus = MenuFocus::App;
                self.cancel(Tick::TrayMenu);
            }
            tray_menu::Action::WaitForExit => self.later(Tick::TrayMenu, 120),
            tray_menu::Action::Clear => self.clear_tray_menu(),
            tray_menu::Action::Close => self.close(false),
            tray_menu::Action::Restore => {
                let input = menu.input;
                self.clear_tray_menu();
                if self.tray_in_panel() {
                    win::focus(input);
                }
            }
        }
    }

    fn tray(&mut self, e: tray::Event) {
        match e {
            tray::Event::Icons(v) => {
                let mut icons = self.st.icons.borrow_mut();
                icons.retain(|k, _| !k.starts_with("tray:"));
                let px = crate::icons::SIZE.load(Relaxed);
                for (i, t) in v.iter().enumerate() {
                    let b = t
                        .image
                        .as_ref()
                        .filter(|p| p.w >= 48 && p.h >= 48)
                        .map(|p| Bitmap::new(p.w, p.h, p.bgra.clone()))
                        .or_else(|| tray::crisp_icon(t, px).map(|p| Bitmap::new(p.w, p.h, p.bgra)))
                        .or_else(|| t.image.as_ref().map(|p| Bitmap::new(p.w, p.h, p.bgra.clone())))
                        .or_else(|| {
                            tray::owner_exe(t).and_then(|exe| {
                                os::apps::icon_for_app(&exe, px)
                                    .map(|p| Bitmap::new(p.w, p.h, p.bgra))
                                    .or_else(|| {
                                        let stem = os::apps::exe_stem(&exe);
                                        self.st
                                            .apps
                                            .iter()
                                            .find(|a| !stem.is_empty() && os::apps::exe_stem(&a.target) == stem)
                                            .and_then(|a| icons.get(&a.id).and_then(|o| o.clone()))
                                    })
                            })
                        })
                        .or_else(|| wins::icon(t.hwnd).map(|p| Bitmap::new(p.w, p.h, p.bgra)));
                    if let Some(bmp) = b {
                        icons.insert(format!("tray:{i}"), Some(bmp));
                    }
                }
                drop(icons);
                self.st.tray = v;
                if self.panel() == Some(&What::Background) {
                    jobs::background(&self.link, self.st.tray.clone());
                }
                self.dirty |= topic::TRAY;
            }
            tray::Event::Balloon { hwnd, title, body } => {
                let exe = self.st.tray.iter().find(|i| i.hwnd == hwnd).and_then(|i| util::process_path(tray::owner_pid(i))).unwrap_or_default();
                let id = self.st.apps.iter().find(|a| a.target.eq_ignore_ascii_case(&exe)).map_or(exe, |a| a.id.clone());
                if !self.st.cfg.alerts.muted.contains(&id) {
                    let app = self.st.app_name(&id);
                    self.toast(notify::Note { id: 0, app, aumid: id, title, body, at: util::now(), face: None, link: None });
                }
            }
        }
    }
    /// Say when a limit is nearly used up, and when it is back.
    fn limits(&mut self) {
        let now = util::now();
        let seats = usage::seats(&self.st.cfg.ai, &self.st.accounts);
        let mut news = vec![];
        for (p, seat) in self.st.accounts.iter().zip(seats) {
            for w in &p.windows {
                let is = w.current(now);
                let was = self.used_up.insert((p.id.clone(), w.label.clone(), w.length), is.used);
                if let Some(t) = was.and_then(|was| usage::turn(was, is.used)).filter(|_| seat != Seat::Hidden) {
                    news.push((p.name.clone(), t, is));
                }
            }
        }
        if self.st.cfg.ai.warn && !self.quiet() {
            for (name, t, w) in news {
                let what = crate::views::widgets::window_name(&w);
                let limit = |used| crate::views::bar::limit(&self.st.cfg.ai, used);
                match t {
                    Turn::NearlyOut if w.resets_at > now => self.say(
                        &format!("{name}: {}", tr("limit nearly used up")),
                        &format!("{what}: {}, {}", limit(w.used), tr("resets in {}").replace("{}", &lumo_core::i18n::span(w.resets_at - now))),
                    ),
                    Turn::NearlyOut => self.say(&format!("{name}: {}", tr("limit nearly used up")), &format!("{what}: {}", limit(w.used))),
                    Turn::Fresh => self.say(&format!("{name}: {}", tr("limit is back")), &what),
                }
            }
        }
    }
    /// Agents have moved on. What matters most is told, unless the user is looking at T3 Code anyway.
    fn agents(&mut self, now: Option<Vec<Agent>>) {
        let was = std::mem::replace(&mut self.st.agents, now);
        self.dirty |= topic::APPS | topic::PILL;
        let (Some(was), Some(now)) = (was, &self.st.agents) else { return };
        let mut news = lumo_core::agents::news(&was, now);
        news.retain(|a| a.phase.wanted(self.st.cfg.alerts.agents));
        let Some(a) = news.into_iter().max_by_key(|a| (a.phase.waits(), a.phase == Phase::Failed)).cloned() else { return };
        let app = self.st.t3().map_or(String::new(), |a| a.id.clone());
        let looking = !app.is_empty() && self.st.owner.get(&self.st.active) == Some(&app);
        if looking || self.quiet() {
            return;
        }
        let body = [crate::views::bar::doing(a.phase), a.project.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
        self.say(&a.title, &body);
        if let Some(t) = &mut self.st.toast {
            (t.note.app, t.note.aumid, t.to) = ("T3 Code".into(), app, To::Thread(a.id));
        }
    }
    // New versions.

    /// The first moments of this copy. If it is an update, or one that had to be taken back, that is worth a word.
    fn arrived(&mut self) {
        let kept = file("timer.json");
        if kept.exists() {
            let t: KeptTimer = store::load(&kept);
            let _ = std::fs::remove_file(kept);
            if let Some(ms) = t.now(util::now()) {
                let left = Duration::from_millis(ms as u64);
                self.st.timer = Some(Timer { total: t.total, ends: Instant::now() + left, paused: t.paused.then_some(left), focus: t.focus });
            }
        }
        let was = self.memory.clone();
        let own = Version::own();
        self.st.changelog_version = own;
        self.st.changelog_notes = self.memory.pending_notes.clone();
        let news = self.memory.begin(own);
        if self.memory != was {
            crate::install::refresh();
            if let Ok(b) = store::to_json_bytes(&self.memory) {
                self.save_bytes_async(crate::update::memory_file(), b);
            }
        }
        // Whoever has just updated may ask at once what is new. Otherwise there is no hurry, and maybe no network yet.
        self.after(Tick::Update, if news == Some(News::Updated) { 1000 } else { 40_000 });
        // By then the old copy has seen that this one is well.
        self.after(Tick::Clean, 40_000);
        let own_s = own.to_string();
        match news {
            Some(News::Updated) => {
                if self.memory.should_show_changelog(own) && !self.run.hands_off {
                    self.open(What::Changelog, Some(self.st.main), None);
                } else {
                    self.say_update(&tr("Lumo is now {}").replace("{}", &own_s), tr("Click to see what is new"));
                }
            }
            Some(News::Failed(v)) => self.say_update(&tr("Lumo {} did not start").replace("{}", &v), &tr("So this is {} again").replace("{}", &own_s)),
            None => {}
        }
    }
    /// Permanently dismiss the center-bar update prompt for the currently offered version.
    pub fn dismiss_update(&mut self) {
        self.st.update_dismissed = true;
        if let Some(v) = self.st.update.newer().map(|r| r.version) {
            self.memory.dismiss_update(v);
            if let Ok(b) = store::to_json_bytes(&self.memory) {
                self.save_bytes_async(crate::update::memory_file(), b);
            }
        }
        self.dirty |= topic::UPDATE | topic::PILL | topic::VIEW;
    }
    /// Permanently mark the current version's "What's New" changelog as seen so it never reopens.
    pub fn dismiss_changelog(&mut self) {
        let own = Version::own();
        let changed = self.memory.should_show_changelog(own) || !self.memory.pending_notes.is_empty();
        self.memory.mark_changelog_seen(own);
        self.memory.pending_notes.clear();
        if changed {
            if let Ok(b) = store::to_json_bytes(&self.memory) {
                self.save_bytes_async(crate::update::memory_file(), b);
            }
        }
        self.dirty |= topic::UPDATE | topic::VIEW;
    }
    /// A word about a version; a click on it shows more (toast at user's `NotifyAnchor` + Notification Center entry!).
    fn say_update(&mut self, title: &str, body: &str) {
        self.say(title, body);
        if let Some(t) = &mut self.st.toast {
            t.to = To::Update;
            t.duration += Duration::from_secs(6);
            t.until += Duration::from_secs(6);
        }
        // Also surface the update inside Notification Center so clicking it later still opens What's New & Update!
        const UPDATE_NOTE_ID: u32 = 0x7FFF_0001;
        let note = notify::Note {
            id: UPDATE_NOTE_ID,
            app: lumo_core::APP.into(),
            aumid: "lumo:update".into(),
            title: title.into(),
            body: body.into(),
            at: util::now(),
            face: None,
            link: None,
        };
        self.st.notes.retain(|n| n.id != UPDATE_NOTE_ID && n.aumid != "lumo:update");
        self.st.notes.insert(0, note);
        self.dirty |= topic::NOTES;
    }
    pub fn look_for_update(&mut self) {
        if !self.st.update.busy() {
            self.st.update.stage = Stage::Looking;
            self.dirty |= topic::UPDATE;
            crate::update::look(&self.link);
        }
    }
    fn newest(&mut self, a: Answer) {
        let u = &mut self.st.update;
        if u.busy() {
            return;
        }
        let asked = u.stage == Stage::Looking;
        u.stage = Stage::Rest;
        match a {
            Answer::Newest(r) => {
                if r.version == Version::own() && self.st.changelog_notes.is_empty() {
                    self.st.changelog_notes = r.notes.clone();
                }
                (u.release, u.looked) = (Some(r), Some(util::local_now()));
            }
            Answer::Nothing => u.looked = Some(util::local_now()),
            Answer::Silence => {
                if asked {
                    u.stage = Stage::Failed(tr("GitHub does not answer").into());
                }
                self.later(Tick::Update, 30 * 60_000);
            }
        }
        self.st.update_dismissed = self.st.update.newer().is_some_and(|r| self.memory.is_update_dismissed(r.version));
        self.dirty |= topic::UPDATE | topic::PILL | topic::VIEW;
        // Auto-fetch and stage newer releases once per version per session when updates are enabled.
        if self.st.cfg.general.updates && !self.run.hands_off && !self.run.trial && !self.game && !self.st.update_dismissed && !self.st.update.busy() {
            if let Some(r) = self.st.update.newer().cloned() {
                if self.auto_update_tried != Some(r.version) {
                    self.auto_update_tried = Some(r.version);
                    self.st.update.stage = Stage::Fetching(0.0);
                    self.dirty |= topic::UPDATE | topic::PILL;
                    crate::update::fetch(&self.link, r, self.run.trial);
                    return;
                }
            }
        }
        // Told once for each version, and not while somebody wants quiet. A later look tells it then.
        let Some(v) = self.st.update.newer().map(|r| r.version) else { return };
        let looking = asked || matches!(self.panel(), Some(What::Update | What::Changelog));
        if (looking || !self.quiet() && !self.game) && self.memory.tell(v) {
            if let Ok(b) = store::to_json_bytes(&self.memory) {
                self.save_bytes_async(crate::update::memory_file(), b);
            }
            if looking {
                return;
            }
            self.say_update(
                &tr("Lumo {} is available").replace("{}", &v.to_string()),
                tr("Click to review What's New and update"),
            );
        }
    }
    fn save_bytes_async(&self, path: std::path::PathBuf, bytes: Vec<u8>) {
        self.to.saver.push(jobs::SaveBatch { files: vec![(path, bytes)] });
    }
    fn keep_timer(&self) {
        if let Some(t) = &self.st.timer {
            let t = KeptTimer { total: t.total, left: t.left().as_millis() as i64, at: util::now(), paused: t.paused.is_some(), focus: t.focus };
            if let Ok(b) = store::to_json_bytes(&t) {
                self.save_bytes_async(file("timer.json"), b);
            }
        }
    }

    fn timer_done(&mut self) {
        let Some(t) = self.st.timer.take() else { return };
        unsafe {
            let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
        }
        let len = lumo_core::i18n::exact(t.total);
        self.say(if t.focus { tr("Focus is over") } else { tr("Time is up") }, &len);
        self.dirty |= topic::TIMER;
    }

    // Settings and files.

    /// Change the settings and do whatever follows from the change.
    pub fn set(&mut self, f: impl FnOnce(&mut Config)) {
        let was = self.st.cfg.clone();
        f(&mut self.st.cfg);
        self.st.cfg.repair();
        let now = self.st.cfg.clone();
        if was == now {
            return;
        }
        self.unsaved.config = true;
        self.after(Tick::Save, 400);
        if was.look != now.look || was.general.language != now.general.language {
            if was.look.window_anim != now.look.window_anim && !self.run.trial && !self.run.hands_off {
                if now.look.window_anim {
                    if self.prev_min_anim.is_none() {
                        self.prev_min_anim = wins::set_system_minimize_anim(false);
                    }
                } else if let Some(prev) = self.prev_min_anim.take() {
                    let _ = wins::set_system_minimize_anim(prev);
                }
            }
            if was.look.accent != now.look.accent && self.st.field != Some(Field::Accent) {
                self.st.drafts.insert(Field::Accent, TextBox::new(&now.look.accent));
            }
            let needs_full_redo = was.look.font != now.look.font || was.look.glass != now.look.glass || was.look.theme != now.look.theme || was.general.language != now.general.language;
            if was.look.font != now.look.font {
                self.gfx.shared.set_family(&now.look.font);
            }
            self.look();
            if (was.look.glass != now.look.glass || was.look.accent != now.look.accent) && self.needs_wallpaper() {
                self.wallpaper();
            }
            if needs_full_redo {
                self.after(Tick::Restyle, 25);
            } else {
                // Zero-stutter live pack/accent/outline/motion swap without tearing down animations!
                self.restyle_in_place();
            }
        }
        if was.general.size != now.general.size || was.bar.edge != now.bar.edge || was.bar.all_screens != now.bar.all_screens {
            let open = self.shown.panel.clone();
            self.start_over();
            // Stay in the settings while trying things out.
            if let Some(p) = open {
                self.open(p.what, Some(p.monitor), None);
            }
        }
        let g = |c: &Config| {
            let g = &c.general;
            (g.replace_taskbar, g.win_key, g.alt_tab, g.media_keys, g.clips_key && c.feeds.clipboard, c.home.notifications, c.bar.reserve_space, c.bar.hide, c.bar.height as i32)
        };
        if g(&was) != g(&now) {
            self.take_over();
            self.look_around();
        } else if was.capture.replace_win_shift_s != now.capture.replace_win_shift_s
            || was.capture.shortcut_record != now.capture.shortcut_record
        {
            self.take_keys();
        }
        if !now.alerts.shots || !now.feeds.clipboard {
            self.drop_shot();
        }
        if was.weather.town != now.weather.town
            || (was.bar.idle != now.bar.idle
                && matches!(now.bar.idle, lumo_core::config::PillIdle::Weather | lumo_core::config::PillIdle::DateWeather)
                && self.st.current_weather.is_none())
        {
            if was.weather.town != now.weather.town {
                self.st.weather = None;
                self.st.current_weather = None;
                self.st.towns.clear();
            }
            self.later(Tick::Weather, 0);
        }
        if was.feeds.calendars != now.feeds.calendars {
            self.st.events.clear();
            self.later(Tick::Calendars, 0);
        }
        if now.reads_notifications() != self.to.notes.is_some() {
            self.to.notes = now.reads_notifications().then(|| notify::start(self.link.post(Msg::Notes)));
            self.st.notes.clear();
            self.st.notes_denied = false;
        }
        if was.alerts.agents != now.alerts.agents {
            self.after(Tick::Agents, 0);
        }
        if was.alerts.live_transfers != now.alerts.live_transfers {
            if now.alerts.live_transfers && !self.run.hands_off {
                self.start_transfer_watcher();
            } else {
                self.transfer_watcher = None;
                self.st.transfers.clear();
                self.st.completed_transfer = None;
                self.dirty |= topic::PILL;
            }
        }
        if was.alerts.bt_battery_alerts != now.alerts.bt_battery_alerts {
            if now.alerts.bt_battery_alerts && !self.run.hands_off {
                self.after(Tick::BtBattery, 0);
            } else {
                self.cancel(Tick::BtBattery);
            }
        }
        if was.mail.accounts != now.mail.accounts || was.feeds.mail != now.feeds.mail {
            if !self.run.hands_off && !self.st.mail_accounts().is_empty() {
                self.after(Tick::MailPoll, 1_500);
            } else {
                self.cancel(Tick::MailPoll);
                self.mail_notifs.clear();
            }
        }
        if was.ai != now.ai {
            self.after(Tick::Limits, 0);
        }
        if now.general.updates && !was.general.updates {
            self.look_for_update();
        }
        if was.feeds.github != now.feeds.github {
            self.st.github.clear();
            self.later(Tick::Github, 0);
        }
        if was.bar.pins != now.bar.pins || was.bar.hidden_apps != now.bar.hidden_apps {
            self.windows();
        }
        if was.bar.pins != now.bar.pins || was.bar.start_pins != now.bar.start_pins {
            crate::search::pins_changed(&mut self.st);
        }
        if !was.bar.order.contains(&Island::Ai) && now.bar.order.contains(&Island::Ai) {
            self.after(Tick::Limits, 0);
            self.after(Tick::AiStatus, 0);
        }
        if (was.bar.order != now.bar.order || was.bar.disk != now.bar.disk) && now.bar.order.contains(&Island::Disk) {
            self.later(Tick::Stats, 0);
        }
        if was.bar.icons != now.bar.icons || was.bar.magnify != now.bar.magnify || was.bar.icon_size != now.bar.icon_size || was.bar.height != now.bar.height || was.bar.start_icon != now.bar.start_icon {
            self.after(Tick::Restyle, 0);
        }
        if was.bar.wave != now.bar.wave || was.bar.venom != now.bar.venom || was.bar.magnify_scale != now.bar.magnify_scale || was.bar.edge != now.bar.edge || was.look.style != now.look.style || was.look.animations != now.look.animations {
            for s in &self.screens {
                s.configure_lens(&self.st, self.motion);
            }
        }
        if was.cursors != now.cursors && !self.run.hands_off {
            let pack = os::cursors::CursorPack::from_core(now.cursors.style);
            let prob = now.cursors.cursor_problem;
            util::thread("cursors-apply", move || {
                let _ = os::cursors::apply_cursor_pack(pack, prob);
                let _ = os::cursors::apply_cursor_problem_fix(prob);
            });
        }
        // Narrow dirty invalidation masks on localized edits instead of forcing `topic::ALL`
        // across every bar island when only a single panel's settings changed.
        if was.look != now.look || was.general != now.general {
            self.dirty = topic::ALL;
        } else {
            let mut mask = topic::VIEW;
            if was.bar != now.bar {
                mask |= topic::APPS | topic::PILL | topic::CLOCK | topic::ICONS | topic::TRAY | topic::SEARCH;
            }
            if was.home != now.home {
                mask |= topic::TIMER | topic::AGENDA | topic::NOTES;
            }
            if was.weather != now.weather {
                mask |= topic::WEATHER | topic::PILL;
            }
            if was.search != now.search {
                mask |= topic::SEARCH;
            }
            if was.alerts != now.alerts {
                mask |= topic::NOTES | topic::PILL | topic::PRIVACY;
            }
            if was.feeds != now.feeds {
                mask |= topic::MAIL | topic::AGENDA | topic::GITHUB | topic::LISTS;
            }
            if was.ai != now.ai {
                mask |= topic::LIMITS;
            }
            if was.spaces != now.spaces {
                mask |= topic::LISTS | topic::ICONS;
            }
            self.dirty |= mask;
        }
    }

    /// Persist dirty state asynchronously off the UI thread so typing Notes, toggling items,
    /// or adjusting config NEVER blocks a compositor frame on `FlushFileBuffers()`.
    pub fn save(&mut self) {
        let u = std::mem::take(&mut self.unsaved);
        let st = &self.st;
        let mut batch = jobs::SaveBatch::default();
        let mut ok = true;
        if u.config {
            match st.cfg.to_toml_bytes() {
                Ok(b) => batch.files.push((file("config.toml"), b)),
                Err(_) => ok = false,
            }
        }
        if u.todos {
            match store::to_json_bytes(&st.todos) {
                Ok(b) => batch.files.push((file("todos.json"), b)),
                Err(_) => ok = false,
            }
        }
        if u.notes {
            match store::to_json_bytes(&st.quick_notes) {
                Ok(b) => batch.files.push((file("notes.json"), b)),
                Err(_) => ok = false,
            }
        }
        if u.habits {
            match store::to_json_bytes(&st.habits) {
                Ok(b) => batch.files.push((file("habits.json"), b)),
                Err(_) => ok = false,
            }
        }
        if u.own {
            match store::to_json_bytes(&st.own) {
                Ok(b) => batch.files.push((file("events.json"), b)),
                Err(_) => ok = false,
            }
        }
        if u.stash {
            match store::to_json_bytes(&st.stash) {
                Ok(b) => batch.files.push((file("clipboard.json"), b)),
                Err(_) => ok = false,
            }
        }
        if u.screen {
            match store::to_json_bytes(&st.screen) {
                Ok(b) => batch.files.push((file("screen.json"), b)),
                Err(_) => ok = false,
            }
        }
        if !batch.files.is_empty() {
            self.to.saver.push(batch);
        }
        if !ok {
            self.unsaved = u;
            self.later(Tick::Save, 30_000);
        }
    }

    /// Synchronous atomic flush used ONLY during shutdown / session end so nothing is ever lost.
    pub fn save_sync(&mut self) {
        let u = std::mem::take(&mut self.unsaved);
        let st = &self.st;
        let mut ok = true;
        if u.config {
            ok &= st.cfg.save(&file("config.toml")).is_ok();
        }
        if u.todos {
            ok &= store::save(&file("todos.json"), &st.todos).is_ok();
        }
        if u.notes {
            ok &= store::save(&file("notes.json"), &st.quick_notes).is_ok();
        }
        if u.habits {
            ok &= store::save(&file("habits.json"), &st.habits).is_ok();
        }
        if u.own {
            ok &= store::save(&file("events.json"), &st.own).is_ok();
        }
        if u.stash {
            ok &= store::save(&file("clipboard.json"), &st.stash).is_ok();
        }
        if u.screen {
            ok &= store::save(&file("screen.json"), &st.screen).is_ok();
        }
        if !ok {
            self.unsaved = u;
            self.later(Tick::Save, 30_000);
        }
    }

    fn owner_and_monitor(&self, hwnd: isize) -> Option<(String, isize)> {
        let id = self.st.owner.get(&hwnd).cloned()?;
        let mon = self.st.wins.iter().find(|w| w.hwnd == hwnd).map(|w| w.monitor).unwrap_or(self.st.main);
        Some((id, mon))
    }

    /// Animate an app window smoothly collapsing into (`opening = false`) or opening out of
    /// (`opening = true`) its taskbar icon on the Smooth bar. Returns `true` if started.
    pub fn animate_app_window(&mut self, id: &str, hwnd: isize, monitor: isize, opening: bool) -> bool {
        if !self.st.cfg.look.window_anim || self.motion.reduced || self.game || self.run.hands_off {
            return false;
        }
        let now = Instant::now();
        if self.anim_dedup.get(&hwnd).is_some_and(|t| now.saturating_duration_since(*t) < Duration::from_millis(320)) {
            return false;
        }
        let win_rect = if opening {
            wins::restore_rect(hwnd).or_else(|| self.st.win_rects.get(&hwnd).copied())
        } else {
            wins::rect_of(hwnd).or_else(|| self.st.win_rects.get(&hwnd).copied())
        };
        let Some(win_rect) = win_rect else { return false };
        let screen_idx = self
            .screens
            .iter()
            .position(|s| s.m.id == monitor && s.app_icon_rect(id).is_some())
            .or_else(|| self.screens.iter().position(|s| s.m.id == self.st.main && s.app_icon_rect(id).is_some()))
            .or_else(|| self.screens.iter().position(|s| s.app_icon_rect(id).is_some()))
            .or_else(|| self.screens.iter().position(|s| s.m.id == monitor))
            .or_else(|| self.screens.iter().position(|s| s.m.id == self.st.main));
        let Some(idx) = screen_idx else { return false };
        let icon_rect = self.screens[idx].app_icon_rect(id).unwrap_or_else(|| {
            let s = &self.screens[idx];
            let sz = 36.0 * s.scale;
            let y = if self.st.cfg.bar.edge == Edge::Bottom { s.m.h as f32 - sz - 12.0 * s.scale } else { 12.0 * s.scale };
            rect((s.m.w as f32 - sz) * 0.5, y, sz, sz)
        });
        let shot = if opening {
            self.min_shots.iter().position(|(h, _)| *h == hwnd).map(|p| self.min_shots.remove(p).1)
        } else {
            let captured = wins::snapshot(hwnd, 240).map(|p| Bitmap::new(p.w, p.h, p.bgra));
            if let Some(ref bmp) = captured {
                self.min_shots.retain(|(h, _)| *h != hwnd);
                self.min_shots.push((hwnd, bmp.clone()));
                while self.min_shots.len() > 8 {
                    self.min_shots.remove(0);
                }
            }
            captured
        };
        let app_icon = self.st.icon(id);
        let bg = self.st.pal.solid;
        self.anim_dedup.insert(hwnd, now);
        self.screens[idx].animate_window(shot.as_deref(), app_icon.as_deref(), bg, win_rect, icon_rect, opening, self.motion).is_some()
    }

    pub fn start_transfer_watcher(&mut self) {
        if self.transfer_watcher.is_some() || self.run.hands_off {
            return;
        }
        let link = self.link.clone();
        self.transfer_watcher = Some(os::downloads::TransferWatcher::start(move |list| {
            link.send(Msg::Transfers(list));
        }));
    }

    /// Enable or disable Caffeine (Keep Awake): `None` = Off, `Some(0)` = Until closed, `Some(mins)` = timed.
    pub fn set_caffeine(&mut self, mins: Option<u32>) {
        self.cancel(Tick::Caffeine);
        match mins {
            None => {
                os::caffeine::set_awake(false);
                self.st.caffeine = CaffeineState::default();
            }
            Some(0) => {
                let on = os::caffeine::set_awake(true);
                self.st.caffeine = CaffeineState {
                    active: on,
                    until: None,
                    label: if on { "Until closed".into() } else { String::new() },
                };
            }
            Some(m) => {
                let on = os::caffeine::set_awake(true);
                let dur = Duration::from_secs(m as u64 * 60);
                let until = Instant::now() + dur;
                let label = if m >= 60 && m % 60 == 0 {
                    format!("{}h", m / 60)
                } else {
                    format!("{m}m")
                };
                self.st.caffeine = CaffeineState { active: on, until: on.then_some(until), label };
                if on {
                    self.at(Tick::Caffeine, until);
                }
            }
        }
        self.dirty |= topic::VIEW | topic::PILL;
    }

    /// Mount, update, or tear down Lumo's 60Hz DirectComposition GPU Live Wallpaper behind desktop icons.
    /// Uses exact DPI-aware physical pixel geometry relative to `WorkerW`'s virtual desktop origin so the
    /// live shader fills 100.0% of the monitor at every DPI scale (`100%–200%`) — never tiny in a corner!
    pub fn sync_live_wallpaper(&mut self) {
        let scene = crate::ui::wall_scene_for(self.st.cfg.look.wallpaper.preset);
        if !self.st.cfg.look.wallpaper.live || scene.is_none() || self.run.hands_off {
            self.destroy_live_wallpaper();
            return;
        }
        let Some(scene) = scene else { return };
        let speed = self.st.cfg.look.wallpaper.live_speed;
        let geo = os::wallpaper::worker_geometry();
        let (rx, ry, rw, rh) = lumo_compose::live_wall::worker_local_rect(
            geo.virtual_x + geo.primary_rel_x,
            geo.virtual_y + geo.primary_rel_y,
            geo.primary_w.max(640),
            geo.primary_h.max(360),
            geo.virtual_x,
            geo.virtual_y,
        );
        if let Some((host_h, lw)) = self.live_wall.as_mut() {
            if lw.scene() != scene || (lw.speed() - speed).abs() > 0.01 {
                let _ = lw.set_scene(scene, speed);
            }
            win::place(*host_h, rx, ry, rw, rh);
            let _ = lw.resize(rw as f32, rh as f32);
        } else if let Some(worker_w) = os::wallpaper::find_desktop_worker_w() {
            if let Ok(host_h) = win::wallpaper_host(worker_w, rx, ry, rw, rh) {
                match lumo_compose::LiveWallpaper::new(&self.gfx, util::hwnd(host_h), scene, speed) {
                    Ok(mut lw) => {
                        let _ = lw.resize(rw as f32, rh as f32);
                        self.live_wall = Some((host_h, lw));
                    }
                    Err(_) => {
                        win::destroy(host_h);
                    }
                }
            }
        }
        self.update_live_wallpaper_pause();
    }

    pub fn destroy_live_wallpaper(&mut self) {
        if let Some((host_h, mut lw)) = self.live_wall.take() {
            lw.destroy();
            drop(lw);
            win::destroy(host_h);
            util::trim_memory();
        }
    }

    pub fn update_live_wallpaper_pause(&mut self) {
        let Some((_, lw)) = self.live_wall.as_mut() else { return };
        let covered_by_max = self.st.cfg.look.wallpaper.pause_when_covered
            && (self.game
                || !self.covered.is_empty()
                || self.st.wins.iter().any(|w| {
                    !w.minimized && unsafe { windows::Win32::UI::WindowsAndMessaging::IsZoomed(util::hwnd(w.hwnd)).as_bool() }
                }));
        let want_pause = !self.visible || covered_by_max;
        if lw.is_paused() != want_pause {
            let _ = lw.set_paused(want_pause);
        }
    }

    pub fn quit(&mut self) {
        self.quit = true;
    }
    fn leave(&mut self) {
        if let Some(rec) = self.native_recorder.take() {
            rec.stop();
        }
        self.screen_time();
        self.save_sync();
        self.destroy_live_wallpaper();
        self.transfer_watcher = None;
        os::caffeine::release_if_awake();
        os::mail::close_sessions();
        os::cursors::restore_if_custom();
        if let Some(prev) = self.prev_min_anim.take() {
            let _ = wins::set_system_minimize_anim(prev);
        }
        audio::stop_listening();
        audio::stop_call_levels();
        self.stop_voice_engine();
        power::stop_brightness_watch();
        keys::stop();
        tray::stop();
        self.screens.clear();
        if !self.run.trial {
            taskbar::give_back(Duration::from_secs(2));
        }
    }

    /// Stutter-free trim safe while a panel or menu is open: prunes excess icon entries and
    /// clears WARP/D2D intermediate scratch without evicting live GPU bitmaps, DirectWrite caches,
    /// or paging out the OS working set.
    pub fn trim_while_open(&mut self) {
        self.thin_out();
        self.gfx.trim_scratch();
        if util::process_memory().1 > 32 * 1024 * 1024 {
            self.gfx.trim();
        }
    }

    /// Strict `< 20 MB` RAM reclamation: evict unused icon/wallpaper/panel caches, drop idle DWM
    /// thumbnail devices, release Direct2D/DXGI scratch resources, and trim the OS working set.
    pub fn reclaim_memory(&mut self) {
        self.thin_out();
        self.min_shots.retain(|(h, _)| self.st.wins.iter().any(|w| w.hwnd == *h && w.minimized));
        self.min_shots.shrink_to_fit();
        self.anim_dedup.retain(|_, t| t.elapsed() < Duration::from_secs(2));
        self.anim_dedup.shrink_to_fit();
        let panel = self.panel().cloned();
        if panel != Some(What::Start) {
            self.st.recent.clear();
            self.st.recent.shrink_to_fit();
            self.st.results.clear();
            self.st.results.shrink_to_fit();
        }
        if panel != Some(What::Background) {
            self.st.background.clear();
            self.st.background.shrink_to_fit();
        }
        if panel != Some(What::Widget(Island::Wallpaper)) {
            self.st.wallpapers.clear();
            self.st.wallpapers.shrink_to_fit();
            if !self.st.cfg.bar.order.contains(&Island::Wallpaper) {
                self.st.wallpaper = None;
            }
        }
        if !self.wallpaper_glass() {
            self.walls.clear();
            self.walls.shrink_to_fit();
            for s in &mut self.screens {
                s.drop_wall();
            }
        }
        if !matches!(panel, Some(What::Widget(Island::Memory | Island::Cpu) | What::Home)) {
            self.st.top.clear();
            self.st.top.shrink_to_fit();
        }
        if panel != Some(What::Widget(Island::Memory)) {
            self.st.memory_apps.clear();
            self.st.memory_apps.shrink_to_fit();
            self.st.startup_apps.clear();
            self.st.startup_apps.shrink_to_fit();
            self.st.startup_loaded_at = None;
        }
        if panel != Some(What::Mail) {
            self.st.mail.clear_reader();
            os::mail::close_sessions();
        }
        if !matches!(panel, Some(What::Settings(_))) {
            self.st.icons.borrow_mut().retain(|k, _| !k.starts_with(crate::icons::WALL_PRESET));
            self.st.towns.clear();
            self.st.towns.shrink_to_fit();
        }
        if panel != Some(What::Disk) {
            self.st.disk_report = None;
        }
        self.st.release_shelf_icons_if_empty();
        if panel.is_none() {
            let mut keep: std::collections::HashSet<String> = self.st.tasks.iter().map(|t| t.id.clone()).collect();
            for id in self.st.cfg.bar.icons.values() {
                keep.insert(id.clone());
            }
            for c in &self.st.live_calls {
                keep.insert(c.activity.icon_key.clone());
            }
            if let Some(c) = &self.st.live_call {
                keep.insert(c.activity.icon_key.clone());
            }
            if let Some(r) = &self.st.live_recording {
                keep.insert(r.activity.icon_key.clone());
            }
            let mut icons = self.st.icons.borrow_mut();
            icons.retain(|k, _| k.starts_with("tray:") || keep.contains(k));
            self.st.icon_lru.borrow_mut().retain(|k, _| icons.contains_key(k));
            self.st.icon_colors.borrow_mut().retain(|k, _| icons.contains_key(k));
            for bmp in icons.values().flatten() {
                bmp.evict_gpu();
            }
            if icons.capacity() > icons.len().saturating_add(32) {
                icons.shrink_to_fit();
            }
            if let Some((_, bmp, _)) = &self.st.cover {
                bmp.evict_gpu();
            }
            if let Some(bmp) = &self.st.wallpaper {
                bmp.evict_gpu();
            }
            for (_, bmp) in &self.min_shots {
                bmp.evict_gpu();
            }
        }
        for s in &mut self.screens {
            s.release_thumbs_if_idle();
        }
        self.gfx.trim();
        util::trim_memory();
    }

    /// Full post-uninstall cleanup across live catalogs, pins, Start groups, Spaces, custom icons,
    /// hidden lists, and taskbar order — followed by a crisp summary notification while keeping
    /// `What::Uninstall` open so it morphs cleanly into the animated green-check Success view.
    pub fn finish_app_uninstall(&mut self, id: &str, name: &str, freed_bytes: u64) {
        let target = id.to_string();
        self.st.apps.retain(|a| !a.id.eq_ignore_ascii_case(&target));
        self.st.icons.borrow_mut().remove(&target);
        self.st.taskbar_pins.retain(|p| !p.eq_ignore_ascii_case(&target));
        self.st.order.retain(|p| !p.eq_ignore_ascii_case(&target));

        let mut start_pins = self.st.cfg.bar.start_pins.clone();
        let mut bar_pins = self.st.cfg.bar.pins.clone();
        let mut start_groups = self.st.cfg.bar.start_groups.clone();
        let mut spaces = self.st.cfg.spaces.items.clone();
        let mut cfg_changed = false;

        if let Some(v) = start_pins.as_mut() {
            let before = v.len();
            v.retain(|p| !p.eq_ignore_ascii_case(&target));
            cfg_changed |= v.len() != before;
        }
        if let Some(v) = bar_pins.as_mut() {
            let before = v.len();
            v.retain(|p| !p.eq_ignore_ascii_case(&target));
            cfg_changed |= v.len() != before;
        }
        let mut dissolved_apps = Vec::new();
        let mut i = 0;
        while i < start_groups.len() {
            let before = start_groups[i].apps.len();
            start_groups[i].apps.retain(|a| !a.eq_ignore_ascii_case(&target));
            if start_groups[i].apps.len() != before {
                cfg_changed = true;
                if start_groups[i].apps.len() <= 1 {
                    let g = start_groups.remove(i);
                    if self.st.open_group.as_deref() == Some(g.id.as_str()) {
                        self.st.open_group = None;
                    }
                    dissolved_apps.extend(g.apps);
                    continue;
                }
            }
            i += 1;
        }
        if !dissolved_apps.is_empty() {
            let pins = start_pins.get_or_insert_with(|| crate::views::start::pinned(&self.st));
            for a in dissolved_apps {
                if !pins.iter().any(|p| p.eq_ignore_ascii_case(&a)) {
                    pins.push(a);
                }
            }
        }
        for sp in &mut spaces {
            let before = sp.apps.len();
            sp.apps.retain(|a| !a.target.eq_ignore_ascii_case(&target));
            cfg_changed |= sp.apps.len() != before;
        }
        let had_icon = self.st.cfg.bar.icons.contains_key(&target);
        let had_hidden = self.st.cfg.bar.hidden_apps.iter().any(|h| h.eq_ignore_ascii_case(&target));
        cfg_changed |= had_icon || had_hidden;

        if cfg_changed {
            let id_rm = target.clone();
            self.set(|c| {
                c.bar.start_pins = start_pins;
                c.bar.pins = bar_pins;
                c.bar.start_groups = start_groups;
                c.spaces.items = spaces;
                c.bar.icons.remove(&id_rm);
                c.bar.hidden_apps.retain(|h| !h.eq_ignore_ascii_case(&id_rm));
            });
        }
        self.windows();
        self.refresh_search();
        self.dirty |= topic::APPS | topic::SEARCH | topic::ICONS | topic::VIEW;
        jobs::apps(&self.link);
        self.apps_changed(2000);
        let title = tr("{} uninstalled").replace("{}", name);
        let body = if freed_bytes > 0 {
            tr("Removed cleanly · Freed {}").replace("{}", &crate::ui::bytes(freed_bytes))
        } else {
            tr("Removed cleanly").into()
        };
        self.say(&title, &body);
    }

    /// Background periodic IMAP poll that runs even when `What::Mail` is closed so newly arriving
    /// unread emails deliver real Lumo toasts + Notification Center items within ~40s (zero UI stalls).
    pub fn poll_mail_background(&mut self) {
        let accounts = self.st.mail_accounts();
        if accounts.is_empty() || self.st.mail.syncing {
            return;
        }
        os::mail::poll_new_mail_async(accounts, 30, self.link.post(Msg::Mail));
    }

    /// Look up `(account_email, uid)` for a Lumo-generated Mail notification ID so clicking it opens
    /// `What::Mail` straight to that exact message.
    pub fn mail_notif_target(&self, note_id: u32) -> Option<(String, u32)> {
        self.mail_notifs
            .iter()
            .find(|(nid, _, _, _)| *nid == note_id)
            .map(|(_, acct, uid, _)| (acct.clone(), *uid))
    }

    /// Detect newly arrived unread Inbox emails (establishing a silent baseline on first sync so startup
    /// never spams old mail), insert them into the visible Notifications list, and fire a Lumo toast
    /// respecting DND and the user's notification placement corner!
    fn notify_new_mail(&mut self, messages: &[os::mail::Message]) {
        if !self.mail_seeded {
            for m in messages {
                self.seen_mail_uids.insert((m.account.trim().to_ascii_lowercase(), m.uid));
            }
            self.mail_seeded = true;
            return;
        }
        let mut arrived: Vec<os::mail::Message> = Vec::new();
        for m in messages {
            let key = (m.account.trim().to_ascii_lowercase(), m.uid);
            let is_new = self.seen_mail_uids.insert(key);
            if is_new && m.unread {
                arrived.push(m.clone());
            }
        }
        if arrived.is_empty() {
            return;
        }
        let secs = Duration::from_secs(self.st.cfg.alerts.seconds as u64);
        let dnd = self.quiet();
        for m in arrived.into_iter().take(5).rev() {
            let nid = self.next_mail_note_id;
            self.next_mail_note_id = self.next_mail_note_id.wrapping_add(1).max(0x7E00_0001);
            let sender = if !m.from_name.trim().is_empty() {
                m.from_name.trim().to_string()
            } else {
                m.from_email.trim().to_string()
            };
            let title = if sender.is_empty() { m.subject.clone() } else { sender };
            let body = if !m.snippet.trim().is_empty() && !m.subject.trim().is_empty() {
                format!("{} — {}", m.subject.trim(), m.snippet.trim())
            } else if !m.subject.trim().is_empty() {
                m.subject.trim().to_string()
            } else {
                m.snippet.trim().to_string()
            };
            let acct_low = m.account.trim().to_ascii_lowercase();
            let prov = self
                .st
                .cfg
                .mail
                .accounts
                .iter()
                .find(|a| a.email.trim().eq_ignore_ascii_case(&acct_low))
                .map(|a| {
                    let p = a.provider.trim().to_ascii_lowercase();
                    let h = a.imap_host.trim().to_ascii_lowercase();
                    if p.contains("gmail") || p.contains("google") {
                        os::mail::Provider::Gmail
                    } else if p.contains("outlook") || p.contains("microsoft") || p.contains("hotmail") {
                        os::mail::Provider::Outlook
                    } else if p.contains("proton") || h.contains("127.0.0.1") || h.contains("localhost") {
                        os::mail::Provider::Proton
                    } else if p.contains("yahoo") {
                        os::mail::Provider::Yahoo
                    } else if p.contains("icloud") || p.contains("apple") {
                        os::mail::Provider::ICloud
                    } else if p.contains("fastmail") {
                        os::mail::Provider::Fastmail
                    } else {
                        os::mail::Provider::infer(&acct_low)
                    }
                })
                .unwrap_or_else(|| os::mail::Provider::infer(&acct_low));
            let (app_name, slug) = match prov {
                os::mail::Provider::Gmail => ("Gmail", "gmail"),
                os::mail::Provider::Outlook => ("Outlook", "outlook"),
                os::mail::Provider::Proton => ("Proton Mail", "proton"),
                os::mail::Provider::Yahoo => ("Yahoo Mail", "yahoo"),
                os::mail::Provider::ICloud => ("iCloud Mail", "icloud"),
                os::mail::Provider::Fastmail => ("Fastmail", "fastmail"),
                os::mail::Provider::Custom => ("Mail", "imap"),
            };
            let note = notify::Note {
                id: nid,
                app: app_name.into(),
                aumid: format!("lumo:mail:{slug}:{acct_low}:{}", m.uid),
                title,
                body,
                at: if m.at > 0 { m.at } else { util::now() },
                face: None,
                link: None,
            };
            if State::is_visible_note(&note) {
                self.mail_notifs.insert(0, (nid, m.account.clone(), m.uid, note.clone()));
                if self.mail_notifs.len() > 25 {
                    self.mail_notifs.truncate(25);
                }
                self.st.notes.insert(0, note.clone());
                if !dnd && !self.game {
                    self.enqueue_toast(Toast::new(note, secs, To::Sender), false);
                }
            }
        }
        self.dirty |= topic::NOTES | topic::PILL | topic::MAIL;
    }

    /// Scan newly arrived unread Inbox emails for 2FA/OTP codes (ignoring historical emails on first sync).
    fn scan_mail_for_otp(&mut self, messages: &[os::mail::Message]) {
        if !self.mail_otp_seeded {
            for m in messages {
                self.seen_mail_otp_uids.insert(m.uid);
            }
            self.mail_otp_seeded = true;
            return;
        }
        let mut found: Option<(String, String)> = None;
        for m in messages {
            let is_new = self.seen_mail_otp_uids.insert(m.uid);
            if is_new && m.unread && self.st.cfg.alerts.codes && found.is_none() {
                if let Some(d) = lumo_core::codes::find(&format!("{}\n{}", m.subject, m.snippet)) {
                    let from = if !m.from_name.trim().is_empty() { m.from_name.clone() } else { m.subject.clone() };
                    found = Some((d, from));
                }
            }
        }
        if let Some((digits, from)) = found {
            self.keep(StashKind::Code { code: digits.clone(), from: from.clone() });
            self.st.code = Some(Code { digits, from, copied: false, copied_at: None, compact: false, until: Instant::now() + CODE });
            self.dirty |= topic::PILL;
        }
    }

    /// Fetch or hydrate synced/plain LRC lyrics for the current track asynchronously (LRU-cached).
    pub fn request_lyrics(&mut self) {
        let Some(t) = self.st.track.as_ref() else {
            self.st.lyrics_loading = false;
            self.st.lyrics = None;
            self.st.lyrics_line = None;
            self.st.lyrics_key.clear();
            return;
        };
        if t.is_video() {
            self.st.lyrics_loading = false;
            self.st.lyrics = None;
            self.st.lyrics_line = None;
            self.st.lyrics_key.clear();
            return;
        }
        let key = os::lyrics::cache_key(&t.title, &t.artist);
        if key == self.st.lyrics_key && (self.st.lyrics_loading || self.st.lyrics.is_some()) {
            if let Some(l) = &self.st.lyrics {
                self.st.lyrics_line = l.active_line(t.now());
            }
            return;
        }
        self.st.lyrics_gen = self.st.lyrics_gen.wrapping_add(1);
        let gen = self.st.lyrics_gen;
        self.st.lyrics_key = key;
        self.st.lyrics = None;
        self.st.lyrics_line = None;
        if let Some(cached) = os::lyrics::cached(&t.title, &t.artist) {
            self.st.lyrics_loading = false;
            self.st.lyrics_line = cached.as_ref().and_then(|l| l.active_line(t.now()));
            self.st.lyrics = cached;
            return;
        }
        self.st.lyrics_loading = true;
        os::lyrics::fetch_async(gen, t.title.clone(), t.artist.clone(), t.duration, self.link.post(Msg::Lyrics));
    }

    /// Cycle cleanly across all active live activities (Call, Recording, every SMTC session).
    pub fn cycle_activity(&mut self, dir: i8, monitor: isize) {
        let list = self.st.live_activities();
        if list.len() <= 1 {
            if dir > 0 {
                let _ = self.to.media.send(media::Cmd::NextSource);
            } else if dir < 0 {
                let _ = self.to.media.send(media::Cmd::PrevSource);
            }
            return;
        }
        let cur = list.iter().position(|e| e.active).unwrap_or(0) as isize;
        let step = if dir >= 0 { 1isize } else { -1isize };
        let next_idx = (cur + step).rem_euclid(list.len() as isize) as usize;
        self.st.page_swipe_dir = if dir >= 0 { 1 } else { -1 };
        let pick = list[next_idx].pick.clone();
        self.select_activity(pick, monitor);
    }

    /// Activate one specific live activity entry cleanly on both the bar pill and open activity panel.
    pub fn select_activity(&mut self, pick: ActivityPick, monitor: isize) {
        match pick {
            ActivityPick::Call(key) => {
                self.st.active_call_key = Some(key);
                self.st.activity_focus = ActivityFocus::Call;
                self.st.sync_focused_call();
                let target = self.st.active_call().filter(|c| c.demo_until.is_none()).map(|c| c.activity.call_target());
                if target != self.call_target {
                    self.call_target = target.clone();
                    let _ = self.to.audio.send(audio::Cmd::CallTarget(target));
                }
                if self.panel() == Some(&What::Music) {
                    self.open(What::Call, Some(monitor), None);
                }
            }
            ActivityPick::Recording => {
                self.st.activity_focus = ActivityFocus::Recording;
                if self.panel() == Some(&What::Music) {
                    self.open(What::Call, Some(monitor), None);
                }
            }
            ActivityPick::Media(id) => {
                self.st.activity_focus = ActivityFocus::Media;
                if !id.is_empty() && self.st.track.as_ref().is_none_or(|t| !t.app.eq_ignore_ascii_case(&id)) {
                    let _ = self.to.media.send(media::Cmd::SelectSource(id));
                }
                if self.panel() == Some(&What::Call) {
                    self.open(What::Music, Some(monitor), None);
                }
            }
        }
        self.dirty |= topic::PILL | topic::MEDIA | topic::PRIVACY | topic::VIEW;
    }

    /// Target horizontal width share for Home's Timer vs To-do split row.
    pub fn home_split_target(focus: HomeFocus) -> f32 {
        match focus {
            HomeFocus::Timer => 0.61,
            HomeFocus::Todo => 0.39,
            HomeFocus::None => 0.50,
        }
    }

    /// Smoothly animate Home's Timer / To-do horizontal width share via `Motion::hover_grow()`.
    /// Arms lightweight `16 ms` `Tick::HomeAnim` repaints ONLY while `!settled` (0% idle CPU).
    pub fn set_home_split(&mut self, target: f32) {
        let now = Instant::now();
        let target = target.clamp(0.32, 0.68);
        if (self.st.home_split.target() - target).abs() > 0.001 {
            self.st.home_split.go(now, target, self.motion.hover_grow());
            self.dirty |= topic::VIEW | topic::TIMER;
            if !self.st.home_split.settled(now) {
                self.later(Tick::HomeAnim, 16);
            } else {
                self.cancel(Tick::HomeAnim);
            }
        }
    }

    // Native IMAP Mail orchestration (zero idle background threads).

    pub fn mail_connect(&mut self) {
        let email = self.st.draft(Field::MailEmail).trim().to_string();
        let password = self.st.draft(Field::MailPassword).to_string();
        if email.is_empty() || !email.contains('@') {
            self.st.mail.error = Some(tr("Enter a valid email address").into());
            self.dirty |= topic::MAIL | topic::VIEW;
            return;
        }
        if password.trim().is_empty() {
            self.st.mail.error = Some(tr("Enter your app password").into());
            self.dirty |= topic::MAIL | topic::VIEW;
            return;
        }
        let provider = self.st.mail.provider.unwrap_or_else(|| os::mail::Provider::infer(&email));
        let host_in = self.st.draft(Field::MailHost).trim().to_string();
        let host = if !host_in.is_empty() { host_in } else { provider.default_host().to_string() };
        let port = self.st.draft(Field::MailPort).trim().parse::<u16>().ok().filter(|p| *p != 0).unwrap_or_else(|| provider.default_port());
        if host.is_empty() {
            self.st.mail.error = Some(tr("Enter your IMAP server host").into());
            self.dirty |= topic::MAIL | topic::VIEW;
            return;
        }
        let account = os::mail::Account { email, host, port, provider: Some(provider) };
        self.pending_mail = Some(account.clone());
        self.st.mail.syncing = true;
        self.st.mail.error = None;
        self.dirty |= topic::MAIL | topic::VIEW;
        os::mail::connect_and_save_async(account, password, 30, self.link.post(Msg::Mail));
    }

    pub fn sync_mail(&mut self, force: bool) {
        let accounts = self.st.mail_accounts();
        if accounts.is_empty() || self.st.mail.syncing {
            return;
        }
        let now = util::now();
        let folder = self.st.mail.folder;
        let disk_cached = os::mail::load_cached_folder("", folder);
        self.st.mail.seed_cached_folder(folder, disk_cached);
        let synced = self.st.mail.folder_synced.contains(&folder);
        let has_any = synced || self.st.mail.messages_by_folder.get(&folder).is_some_and(|v| !v.is_empty());
        if !force && synced && self.st.mail.last_sync.is_some_and(|t| now - t < 300) {
            return;
        }
        self.st.mail.syncing = true;
        self.st.mail.error = None;
        self.dirty |= topic::MAIL | topic::VIEW;
        if folder == os::mail::MailFolder::Inbox {
            os::mail::sync_all_async(accounts, 30, self.link.post(Msg::Mail));
        } else {
            self.st.mail.folder_loading = !has_any;
            os::mail::fetch_folder_all(accounts, folder, 30, self.link.post(Msg::Mail));
        }
    }

    pub fn mail_switch_folder(&mut self, folder: os::mail::MailFolder) {
        let all = os::mail::MailFolder::ALL;
        let old_idx = all.iter().position(|f| *f == self.st.mail.folder).unwrap_or(0);
        let new_idx = all.iter().position(|f| *f == folder).unwrap_or(0);
        if folder != self.st.mail.folder {
            self.st.page_swipe_dir = if new_idx > old_idx { 1 } else { -1 };
        }
        self.st.mail.folder = folder;
        self.st.mail.clear_reader();
        self.st.mail.clear_selection();
        self.st.mail.error = None;
        // Hydrate 0 ms local disk header cache immediately before refreshing delta over IMAP!
        let disk_cached = os::mail::load_cached_folder("", folder);
        self.st.mail.seed_cached_folder(folder, disk_cached);
        self.st.mail.messages = self.st.mail.messages_by_folder.get(&folder).cloned().unwrap_or_default();
        let has_any = self.st.mail.folder_synced.contains(&folder) || !self.st.mail.messages.is_empty();
        let accounts = self.st.mail_accounts();
        if !accounts.is_empty() {
            self.st.mail.syncing = true;
            self.st.mail.folder_loading = !has_any;
            os::mail::fetch_folder_all(accounts, folder, 30, self.link.post(Msg::Mail));
        }
        self.dirty |= topic::MAIL | topic::VIEW;
    }

    fn mail_account_for(&self, email: &str) -> Option<os::mail::Account> {
        let accounts = self.st.mail_accounts();
        accounts
            .iter()
            .find(|a| a.email.eq_ignore_ascii_case(email))
            .or_else(|| accounts.first())
            .cloned()
    }

    pub fn mail_open(&mut self, uid: u32) {
        self.st.mail.clear_reader();
        self.st.mail.open_uid = Some(uid);
        let folder = self.st.mail.folder;
        let msg = self.st.mail.messages.iter_mut().find(|m| m.uid == uid);
        let Some((acct_email, msg_folder, was_unread)) = msg.map(|m| {
            let was = m.unread;
            m.unread = false;
            (m.account.clone(), m.folder, was)
        }) else {
            self.dirty |= topic::MAIL | topic::VIEW;
            return;
        };
        if let Some(list) = self.st.mail.messages_by_folder.get_mut(&folder) {
            if let Some(m) = list.iter_mut().find(|m| m.uid == uid) {
                m.unread = false;
            }
        }
        let target_folder = if folder == os::mail::MailFolder::Inbox { msg_folder } else { folder };
        if let Some(acct) = self.mail_account_for(&acct_email) {
            os::mail::fetch_rich_in_folder_async(acct.clone(), target_folder, uid, self.link.post(Msg::Mail));
            if was_unread {
                os::mail::mark_read(acct, target_folder, vec![uid], true, self.link.post(Msg::Mail));
            }
        }
        self.dirty |= topic::MAIL | topic::VIEW;
    }

    pub fn mail_mark_unread(&mut self, uid: u32, unread: bool) {
        let folder = self.st.mail.folder;
        let acct_email = self.st.mail.messages.iter_mut().find(|m| m.uid == uid).map(|m| {
            m.unread = unread;
            m.account.clone()
        });
        if let Some(list) = self.st.mail.messages_by_folder.get_mut(&folder) {
            if let Some(m) = list.iter_mut().find(|m| m.uid == uid) {
                m.unread = unread;
            }
        }
        if let Some(email) = acct_email {
            if let Some(acct) = self.mail_account_for(&email) {
                os::mail::mark_read(acct, folder, vec![uid], !unread, self.link.post(Msg::Mail));
            }
        }
        self.dirty |= topic::MAIL | topic::VIEW;
    }

    pub fn mail_delete(&mut self, uids: Vec<u32>) {
        if uids.is_empty() {
            return;
        }
        let folder = self.st.mail.folder;
        let now = Instant::now();
        let fallback_email = self.st.mail_accounts().first().map(|a| a.email.clone()).unwrap_or_default();
        let mut by_acct: HashMap<String, Vec<u32>> = HashMap::new();
        for &uid in &uids {
            let email = self
                .st
                .mail
                .messages
                .iter()
                .find(|m| m.uid == uid)
                .or_else(|| self.st.mail.messages_by_folder.get(&folder).and_then(|v| v.iter().find(|m| m.uid == uid)))
                .or_else(|| self.st.mail.messages_by_folder.values().flatten().find(|m| m.uid == uid))
                .map(|m| m.account.clone())
                .unwrap_or_else(|| fallback_email.clone());
            by_acct.entry(email).or_default().push(uid);
        }
        for (email, list) in by_acct {
            self.st.mail.mark_deleted(&email, folder, &list, now);
            // Synchronously prune local disk cache before spawning IMAP delete so any immediate
            // folder switch or reopen reads the already-pruned cache at 0 ms.
            os::mail::remove_cached_uids(&email, folder, &list);
            if let Some(acct) = self.mail_account_for(&email) {
                os::mail::delete_messages(acct, folder, list, self.link.post(Msg::Mail));
            }
        }
        self.dirty |= topic::MAIL | topic::VIEW;
    }

    pub fn mail_star(&mut self, uid: u32) {
        let folder = self.st.mail.folder;
        let info = self.st.mail.messages.iter_mut().find(|m| m.uid == uid).map(|m| {
            m.starred ^= true;
            (m.account.clone(), m.starred)
        });
        let Some((email, next_starred)) = info else { return };
        if let Some(list) = self.st.mail.messages_by_folder.get_mut(&folder) {
            if let Some(m) = list.iter_mut().find(|m| m.uid == uid) {
                m.starred = next_starred;
            }
            if folder == os::mail::MailFolder::Starred && !next_starred {
                list.retain(|m| m.uid != uid);
            }
        }
        if folder == os::mail::MailFolder::Starred && !next_starred {
            self.st.mail.messages.retain(|m| m.uid != uid);
            if self.st.mail.open_uid == Some(uid) {
                self.st.mail.clear_reader();
            }
        } else if folder != os::mail::MailFolder::Starred {
            self.st.mail.folder_synced.remove(&os::mail::MailFolder::Starred);
        }
        if let Some(acct) = self.mail_account_for(&email) {
            os::mail::set_starred(acct, folder, uid, next_starred, self.link.post(Msg::Mail));
        }
        self.dirty |= topic::MAIL | topic::VIEW;
    }

    pub fn mail_mark_all_read(&mut self) {
        let folder = self.st.mail.folder;
        for m in &mut self.st.mail.messages {
            m.unread = false;
        }
        if let Some(list) = self.st.mail.messages_by_folder.get_mut(&folder) {
            for m in list {
                m.unread = false;
            }
        }
        for acct in self.st.mail_accounts() {
            os::mail::mark_all_read(acct, folder, self.link.post(Msg::Mail));
        }
        self.dirty |= topic::MAIL | topic::VIEW;
    }

    pub fn mail_mark_selected_read(&mut self) {
        let uids: Vec<u32> = self.st.mail.selected.iter().copied().collect();
        self.st.mail.clear_selection();
        if uids.is_empty() {
            return;
        }
        let folder = self.st.mail.folder;
        let mut by_acct: HashMap<String, Vec<u32>> = HashMap::new();
        for m in &mut self.st.mail.messages {
            if uids.contains(&m.uid) {
                m.unread = false;
                by_acct.entry(m.account.clone()).or_default().push(m.uid);
            }
        }
        if let Some(list) = self.st.mail.messages_by_folder.get_mut(&folder) {
            for m in list {
                if uids.contains(&m.uid) {
                    m.unread = false;
                }
            }
        }
        for (email, list) in by_acct {
            if let Some(acct) = self.mail_account_for(&email) {
                os::mail::mark_read(acct, folder, list, true, self.link.post(Msg::Mail));
            }
        }
        self.dirty |= topic::MAIL | topic::VIEW;
    }

    fn on_mail(&mut self, ev: os::mail::Event) {
        match ev {
            os::mail::Event::Synced { messages, total_inbox } => {
                self.st.mail.syncing = false;
                self.st.mail.folder_loading = false;
                self.st.mail.error = None;
                let messages = self.st.mail.filter_deleted_at(os::mail::MailFolder::Inbox, messages, Instant::now());
                self.scan_mail_for_otp(&messages);
                self.notify_new_mail(&messages);
                self.st.mail.set_folder_messages(os::mail::MailFolder::Inbox, messages);
                self.st.mail.total_inbox = total_inbox;
                self.st.mail.last_sync = Some(util::now());
                if let Some(acct) = self.pending_mail.take() {
                    let prov = match acct.provider.unwrap_or_else(|| os::mail::Provider::infer(&acct.email)) {
                        os::mail::Provider::Gmail => "gmail",
                        os::mail::Provider::Outlook => "outlook",
                        os::mail::Provider::ICloud => "icloud",
                        os::mail::Provider::Yahoo => "yahoo",
                        os::mail::Provider::Fastmail => "fastmail",
                        os::mail::Provider::Proton => "proton",
                        os::mail::Provider::Custom => "custom",
                    };
                    let entry = MailAccountCfg { email: acct.email.clone(), host: acct.host.clone(), port: acct.port, provider: prov.into() };
                    let multi = lumo_core::config::MailAccount {
                        id: format!("mail:{}", acct.email.trim().to_ascii_lowercase()),
                        provider: prov.into(),
                        label: acct.email.split('@').next().unwrap_or(&acct.email).to_string(),
                        email: acct.email.clone(),
                        imap_host: acct.host,
                        imap_port: acct.port,
                        smtp_host: String::new(),
                        smtp_port: 587,
                        enabled: true,
                    };
                    self.set(|c| {
                        c.feeds.mail.retain(|a| !a.email.eq_ignore_ascii_case(&entry.email));
                        c.feeds.mail.push(entry);
                        c.mail.accounts.retain(|a| !a.email.eq_ignore_ascii_case(&multi.email));
                        c.mail.accounts.push(multi);
                    });
                    self.st.mail.setup = false;
                    self.st.drafts.remove(&Field::MailPassword);
                    self.set_field(None);
                }
                self.after(Tick::Trim, 2000);
            }
            os::mail::Event::FolderSynced { folder, messages, total } => {
                self.st.mail.syncing = false;
                self.st.mail.folder_loading = false;
                self.st.mail.error = None;
                let messages = self.st.mail.filter_deleted_at(folder, messages, Instant::now());
                if folder == os::mail::MailFolder::Inbox {
                    self.scan_mail_for_otp(&messages);
                    self.notify_new_mail(&messages);
                }
                self.st.mail.set_folder_messages(folder, messages);
                if self.st.mail.folder == folder {
                    self.st.mail.last_sync = Some(util::now());
                }
                if folder == os::mail::MailFolder::Inbox {
                    self.st.mail.total_inbox = total;
                }
                self.after(Tick::Trim, 2000);
            }
            os::mail::Event::Body { uid, body } => {
                if self.st.mail.open_uid == Some(uid) {
                    self.st.mail.open_body = Some((uid, body));
                }
            }
            os::mail::Event::RichBody { uid, rich } => {
                if self.st.mail.open_uid == Some(uid) {
                    self.st.mail.open_body = Some((uid, rich.text.clone()));
                    self.st.mail.images.clear();
                    self.st.mail.loading_images.clear();
                    let mut remote_urls = Vec::new();
                    for block in &rich.blocks {
                        match block {
                            os::mail::MailBlock::InlineImage { cid, pixels, .. } if self.st.mail.images.len() < os::mail::MAX_MAIL_IMAGES * 2 => {
                                self.st.mail.images.insert(format!("cid:{cid}"), Bitmap::new(pixels.w, pixels.h, pixels.bgra.clone()));
                            }
                            os::mail::MailBlock::RemoteImage { url, .. } if remote_urls.len() < os::mail::MAX_MAIL_IMAGES && !remote_urls.contains(url) => {
                                remote_urls.push(url.clone());
                            }
                            _ => {}
                        }
                    }
                    for url in remote_urls {
                        self.st.mail.loading_images.insert(url.clone());
                        os::mail::fetch_mail_image_async(uid, url, self.link.post(Msg::Mail));
                    }
                    self.st.mail.open_rich = Some((uid, rich));
                }
            }
            os::mail::Event::RemoteImage { uid, url, pixels } => {
                self.st.mail.loading_images.remove(&url);
                if self.st.mail.open_uid == Some(uid) && self.st.mail.images.len() < os::mail::MAX_MAIL_IMAGES * 2 {
                    self.st.mail.images.insert(url, Bitmap::new(pixels.w, pixels.h, pixels.bgra));
                }
            }
            os::mail::Event::Marked { uid, unread } => {
                if let Some(m) = self.st.mail.messages.iter_mut().find(|m| m.uid == uid) {
                    m.unread = unread;
                }
                for list in self.st.mail.messages_by_folder.values_mut() {
                    if let Some(m) = list.iter_mut().find(|m| m.uid == uid) {
                        m.unread = unread;
                    }
                }
            }
            os::mail::Event::MarkedMany { folder, uids, unread } => {
                if let Some(list) = self.st.mail.messages_by_folder.get_mut(&folder) {
                    for m in list {
                        if uids.contains(&m.uid) {
                            m.unread = unread;
                        }
                    }
                }
                if self.st.mail.folder == folder {
                    for m in &mut self.st.mail.messages {
                        if uids.contains(&m.uid) {
                            m.unread = unread;
                        }
                    }
                }
            }
            os::mail::Event::MarkedAllRead { folder, .. } => {
                if let Some(list) = self.st.mail.messages_by_folder.get_mut(&folder) {
                    for m in list {
                        m.unread = false;
                    }
                }
                if self.st.mail.folder == folder {
                    for m in &mut self.st.mail.messages {
                        m.unread = false;
                    }
                }
            }
            os::mail::Event::Starred { folder, uid, starred } => {
                if let Some(list) = self.st.mail.messages_by_folder.get_mut(&folder) {
                    if let Some(m) = list.iter_mut().find(|m| m.uid == uid) {
                        m.starred = starred;
                    }
                    if folder == os::mail::MailFolder::Starred && !starred {
                        list.retain(|m| m.uid != uid);
                    }
                }
                if self.st.mail.folder == folder {
                    if let Some(m) = self.st.mail.messages.iter_mut().find(|m| m.uid == uid) {
                        m.starred = starred;
                    }
                    if folder == os::mail::MailFolder::Starred && !starred {
                        self.st.mail.messages.retain(|m| m.uid != uid);
                    }
                }
            }
            os::mail::Event::Deleted { account, folder, uids, ok, err } => {
                if ok {
                    // Keep the 60s tombstones alive against any still-in-flight pre-delete syncs
                    // and confirm local state stays pruned cleanly.
                    self.st.mail.mark_deleted(&account, folder, &uids, Instant::now());
                } else {
                    // Deletion failed on the server: clear those tombstones and surface the error honestly.
                    self.st.mail.clear_deleted(&account, folder, &uids);
                    self.st.mail.error = err.or_else(|| Some(tr("That did not work").into()));
                }
            }
            os::mail::Event::ReplySent { uid, ok, err } => {
                self.st.mail.reply_sending = false;
                if ok {
                    self.st.mail.reply_open = false;
                    self.st.mail.reply_status = Some(tr("Reply sent").into());
                    self.st.drafts.insert(Field::MailReply, TextBox::default());
                    if self.st.field == Some(Field::MailReply) {
                        self.set_field(None);
                    }
                    if self.st.mail.open_uid == Some(uid) {
                        self.st.mail.folder_synced.remove(&os::mail::MailFolder::Sent);
                    }
                    self.say(tr("Reply sent"), "");
                } else {
                    self.st.mail.reply_status = Some(err.unwrap_or_else(|| tr("That did not work").into()));
                }
            }
            os::mail::Event::Forwarded { uid, ok, err } => {
                self.st.mail.forward_sending = false;
                if ok {
                    self.st.mail.forward_open = false;
                    self.st.mail.forward_status = Some(tr("Forwarded").into());
                    self.st.drafts.insert(Field::MailForwardTo, TextBox::default());
                    self.st.drafts.insert(Field::MailForwardNote, TextBox::default());
                    if matches!(self.st.field, Some(Field::MailForwardTo | Field::MailForwardNote)) {
                        self.set_field(None);
                    }
                    if self.st.mail.open_uid == Some(uid) {
                        self.st.mail.folder_synced.remove(&os::mail::MailFolder::Sent);
                    }
                    self.say(tr("Forwarded"), "");
                } else {
                    self.st.mail.forward_status = Some(err.unwrap_or_else(|| tr("That did not work").into()));
                }
            }
            os::mail::Event::Unsubscribed { uid: _, ok, message } => {
                self.st.mail.unsubscribing = false;
                self.st.mail.unsub_status = Some(message.clone());
                if ok {
                    self.say(tr("Unsubscribed"), &message);
                }
            }
            os::mail::Event::NewArrivals { messages } => {
                let messages = self.st.mail.filter_deleted_at(os::mail::MailFolder::Inbox, messages, Instant::now());
                self.scan_mail_for_otp(&messages);
                self.notify_new_mail(&messages);
                // Keep cached Inbox messages fresh if any new mail arrived while Mail was closed.
                if !messages.is_empty() {
                    let list = self.st.mail.messages_by_folder.entry(os::mail::MailFolder::Inbox).or_default();
                    for m in messages.into_iter().rev() {
                        if !list.iter().any(|e| e.uid == m.uid && e.account.eq_ignore_ascii_case(&m.account)) {
                            list.insert(0, m);
                        }
                    }
                    if self.st.mail.folder == os::mail::MailFolder::Inbox {
                        self.st.mail.messages = list.clone();
                    }
                }
            }
            os::mail::Event::Error(e) => {
                self.st.mail.syncing = false;
                self.st.mail.folder_loading = false;
                self.st.mail.reply_sending = false;
                self.st.mail.forward_sending = false;
                self.st.mail.unsubscribing = false;
                self.pending_mail = None;
                self.st.mail.error = Some(e);
            }
        }
        self.dirty |= topic::MAIL | topic::VIEW;
    }

    /// Arrange up to 4 visible non-minimized windows on `monitor` neatly in a tiled grid.
    pub fn tile_windows(&mut self, monitor: isize) {
        let Some(screen) = self.screen(monitor).or_else(|| self.screens.first()) else { return };
        let m = screen.m.clone();
        let bar_h = if self.st.cfg.bar.hide == Hide::Never { (crate::layout::strip(&self.st) * screen.scale).round() as i32 } else { 0 };
        let (wx, wy, ww, wh) = match self.st.cfg.bar.edge {
            Edge::Bottom => (m.x, m.y, m.w, (m.h - bar_h).max(200)),
            Edge::Top => (m.x, m.y + bar_h, m.w, (m.h - bar_h).max(200)),
        };
        let list: Vec<isize> = self.st.wins.iter().filter(|w| w.monitor == m.id && !w.minimized).take(4).map(|w| w.hwnd).collect();
        let n = list.len();
        if n == 0 {
            return;
        }
        let cols = if n == 1 { 1 } else { 2 };
        let rows = n.div_ceil(cols);
        let cw = ww / cols as i32;
        let ch = wh / rows as i32;
        for (i, h) in list.into_iter().enumerate() {
            let col = (i % cols) as i32;
            let row = (i / cols) as i32;
            let x = wx + col * cw;
            let y = wy + row * ch;
            let w = if col + 1 == cols as i32 { wx + ww - x } else { cw };
            let bh = if row + 1 == rows as i32 { wy + wh - y } else { ch };
            unsafe {
                let hwnd = util::hwnd(h);
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetWindowPos(hwnd, None, x, y, w, bh, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        self.after(Tick::Windows, 200);
    }

    /// Lock the native Password Vault immediately, zeroizing all decrypted secrets in RAM
    /// and trimming process working set so locked vaults use 0 KB of secret memory.
    pub fn lock_vault(&mut self) {
        self.cancel(Tick::VaultAutoLock);
        self.cancel(Tick::VaultTotp);
        self.st.vault.lock();
        self.st.drafts.remove(&Field::VaultPassword);
        self.st.drafts.remove(&Field::Vault2FA);
        self.st.drafts.remove(&Field::VaultApiSecret);
        util::trim_memory();
        self.dirty |= topic::VIEW;
    }

    /// Build the current WASAPI/DSP routing config for `lumo_platform::voice::VoiceEngine`.
    /// Build the current WASAPI/DSP multi-bus routing config for `lumo_platform::voice::VoiceEngine`.
    pub fn build_voice_route(&self) -> os::voice::VoiceRouteConfig {
        os::voice::VoiceRouteConfig::from_core(&self.st.cfg.voice)
    }

    /// Lazy-allocate and start the Coda Voice Mixer audio engine (zero threads when disabled!).
    pub fn start_voice_engine(&mut self) {
        let route = self.build_voice_route();
        let eng = self.st.voice.engine.get_or_insert_with(os::voice::VoiceEngine::new);
        eng.start(route);
        self.st.voice.error = None;
        self.st.voice.meters = eng.meters();
        self.dirty |= topic::SOUND | topic::VIEW;
    }

    /// Stop and drop the Coda Voice Mixer audio engine, reclaiming all DSP buffers & working set.
    pub fn stop_voice_engine(&mut self) {
        if let Some(mut eng) = self.st.voice.engine.take() {
            eng.stop();
        }
        self.st.voice.meters = os::voice::VoiceMeters::default();
        self.dirty |= topic::SOUND | topic::VIEW;
    }

    /// Restart `VoiceEngine` when routing endpoints (mic / A1 / A2 / B1 / B2 / routed app) change.
    pub fn restart_voice_if_running(&mut self) {
        if self.st.cfg.voice.enabled {
            self.stop_voice_engine();
            self.start_voice_engine();
        }
    }

    /// Async off-UI-thread sample for the built-in Task Manager (0 ms UI stall, 0 threads/bytes when closed!).
    pub fn refresh_tasks_snapshot(&mut self) {
        if self.tasks_sampling {
            return;
        }
        self.tasks_sampling = true;
        let include_svc = self.st.tasks_mgr.tab == TaskTab::Services;
        let need_ports = self.st.draft(Field::TasksSearch).contains(':');
        let include_net = self.st.tasks_mgr.tab == TaskTab::Performance;
        jobs::tasks_sample(&self.link, self.tasks_sampler.clone(), include_svc, need_ports, include_net);
    }

    /// Push live DSP/bus/gain parameters lock-free into a running `VoiceEngine` (zero glitches mid-call!).
    pub fn push_voice_live(&mut self) {
        if let Some(eng) = self.st.voice.engine.as_ref() {
            eng.update_from_core(&self.st.cfg.voice);
        }
        self.dirty |= topic::SOUND | topic::VIEW;
    }

    /// Mutate live Voice Mixer DSP settings, mark `custom_overrides = true`, push live, and debounce-save.
    pub fn edit_voice_dsp(&mut self, f: impl FnOnce(&mut lumo_core::config::VoiceDspSettings)) {
        f(&mut self.st.cfg.voice.dsp);
        self.st.cfg.voice.dsp.repair();
        self.st.cfg.voice.custom_overrides = true;
        self.push_voice_live();
        self.save_voice_debounced();
    }

    /// Schedule a debounced `config.toml` write after a Voice Mixer knob tweak.
    pub fn save_voice_debounced(&mut self) {
        self.unsaved.config = true;
        self.after(Tick::Save, 450);
    }

    /// Sweep the glowing Dot-Matrix Storage Division Bar smoothly from `0.0 -> 1.0` over ~650 ms.
    pub fn animate_disk_reveal(&mut self) {
        let now = Instant::now();
        if self.motion.reduced {
            self.st.disk_reveal.set(1.0);
            self.cancel(Tick::DiskReveal);
        } else {
            self.st.disk_reveal.set(0.0);
            self.st.disk_reveal.go(now, 1.0, Some(lumo_motion::Spring::new(11.0, 0.96)));
            self.later(Tick::DiskReveal, 16);
        }
        self.dirty |= topic::VIEW;
    }

    /// Arm the 4.5-second Undo toast (`Pill::Undo` + `Ctrl+Z`).
    /// If a previous clipboard Undo toast held deferred image deletions, clean up those orphaned
    /// stash pictures immediately before replacing it.
    pub fn arm_undo(&mut self, kind: UndoKind, label: impl Into<String>) {
        self.cleanup_replaced_undo();
        let toast = UndoToast::new(kind, label, Instant::now());
        self.st.undo = Some(toast);
        self.dirty |= topic::PILL | topic::VIEW;
    }

    /// Expire the active Undo toast cleanly after 4.5 s (zero background polling once cleared).
    pub fn expire_undo(&mut self) {
        self.cleanup_replaced_undo();
        self.dirty |= topic::PILL | topic::VIEW;
    }

    /// Dismiss the active Undo toast immediately without restoring.
    pub fn dismiss_undo(&mut self) {
        self.expire_undo();
    }

    fn cleanup_replaced_undo(&mut self) {
        let Some(prev) = self.st.undo.take() else { return };
        if let UndoKind::Clipboard(items) = prev.kind {
            let ours = file("stash");
            let mut stale = Vec::new();
            for item in items {
                if let lumo_core::stash::StashKind::Image(p) = item.kind {
                    let still_used = self.st.stash.items.iter().any(|cur| matches!(&cur.kind, lumo_core::stash::StashKind::Image(cp) if cp == &p));
                    if !still_used && std::path::Path::new(&p).starts_with(&ours) {
                        stale.push(p);
                    }
                }
            }
            if !stale.is_empty() {
                self.forget_pictures(stale);
            }
        }
    }

    /// Restore the items snapshotted in `st.undo` (`Ctrl+Z` or clicking Undo on `Pill::Undo`).
    pub fn perform_undo(&mut self) {
        let Some(toast) = self.st.undo.take() else { return };
        if !toast.active(Instant::now()) {
            return;
        }
        match toast.kind {
            UndoKind::Clipboard(items) => {
                let restored_kinds: Vec<_> = items.iter().map(|i| i.kind.clone()).collect();
                self.clip_delete_guard.forget(&restored_kinds);
                for item in items.into_iter().rev() {
                    if !self.st.stash.items.iter().any(|cur| cur.id == item.id || cur.kind == item.kind) {
                        self.st.stash.items.insert(0, item);
                    }
                }
                self.st.clips = self.st.stash.find(self.st.draft(Field::Clips), self.st.sort);
                self.unsaved.stash = true;
                self.later(Tick::Save, 250);
                self.dirty |= topic::LISTS | topic::PILL | topic::VIEW;
            }
            UndoKind::Todos(todos) => {
                for todo in todos.into_iter().rev() {
                    self.st.todos.insert(0, todo);
                }
                self.unsaved.todos = true;
                self.later(Tick::Save, 250);
                self.dirty |= topic::LISTS | topic::PILL | topic::VIEW;
            }
            UndoKind::Note(note) => {
                let id = note.id;
                if !self.st.quick_notes.iter().any(|n| n.id == id) {
                    self.st.quick_notes.insert(0, note);
                }
                self.st.active_note = Some(id);
                self.load_note_drafts();
                self.unsaved.notes = true;
                self.later(Tick::Save, 250);
                self.dirty |= topic::LISTS | topic::EDIT | topic::PILL | topic::VIEW;
            }
            UndoKind::Shelf(items) => {
                for item in items.into_iter().rev() {
                    let key = item.dedup_key();
                    if !self.st.shelf.iter().any(|cur| cur.dedup_key() == key) {
                        self.st.shelf.insert(0, item);
                    }
                }
                if self.st.shelf.len() > SHELF_CAP {
                    self.st.shelf.truncate(SHELF_CAP);
                }
                self.dirty |= topic::LISTS | topic::PILL | topic::VIEW;
            }
            UndoKind::VoicePreset(preset) => {
                let id = preset.id.clone();
                let dsp = preset.dsp;
                if !self.st.cfg.voice.presets.iter().any(|p| p.id == id) {
                    self.st.cfg.voice.presets.push(preset);
                }
                self.st.cfg.voice.presets_initialized = true;
                self.st.cfg.voice.active_preset = id;
                self.st.cfg.voice.dsp = dsp;
                self.st.cfg.voice.custom_overrides = false;
                self.push_voice_live();
                self.save_voice_debounced();
                self.dirty |= topic::SOUND | topic::PILL | topic::VIEW;
            }
        }
        // Crisp spring pop on the center pill confirming restoration.
        for s in &self.screens {
            s.absorb_pulse(Island::Pill, self.motion);
        }
    }

    // For the parts of the program that live in other files.

    pub fn link_host(&self) -> isize {
        self.host
    }
    /// Whose keyboard it was before a panel took it, or 0.
    pub fn before(&self) -> isize {
        self.before
    }
}

/// Whether Smooth should step aside for a game.
/// While already stepped aside, keep hands off as long as a native Windows shell overlay (Start
/// menu, Search, Task View) holds foreground focus so a second `Win` press closes the native menu
/// instead of opening Smooth's bar and Start menu underneath it.
fn step_aside_game(enabled: bool, was_game: bool, covered: bool, front_is_game: bool, front_is_shell_overlay: bool) -> bool {
    enabled && (covered && front_is_game || was_game && front_is_shell_overlay)
}

/// Whether a fullscreen monitor counts as `covered` (hiding the bar via `Side::Gone` / `keep_off`).
/// When `step_aside == false` and the fullscreen window is a game, return `false` so Lumo's bar stays
/// calmly visible without toggling `keep_off`, fighting Z-order, or tearing down `Strip`!
fn screen_covered_for_step_aside(step_aside: bool, fullscreen_on_screen: bool, is_game: bool) -> bool {
    fullscreen_on_screen && (step_aside || !is_game)
}

/// Start the interface and stay in it until the end.
pub fn start(run: Run) -> Result<()> {
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    // Animations need it for as long as the thread runs.
    let _queue =
        unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    // For dragging things onto the bar.
    unsafe { windows::Win32::System::Ole::OleInitialize(None)? };
    App::new(run)?.main_loop();
    Ok(())
}

fn active_levels(listening: bool, playing: bool, incoming: [f32; os::audio::BANDS]) -> Option<[f32; os::audio::BANDS]> {
    (listening && playing).then_some(incoming)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_aside_survives_native_start_menu_until_focus_leaves() {
        // Enter game mode when a fullscreen game covers a screen.
        assert!(step_aside_game(true, false, true, true, false));
        // Native Start opens over a borderless fullscreen game (still covered) -> stay stepped aside.
        assert!(step_aside_game(true, true, true, false, true));
        // Native Start opens after an exclusive fullscreen game minimizes (not covered) -> stay stepped aside.
        assert!(step_aside_game(true, true, false, false, true));
        // Focus leaves native Start for the desktop or a regular app -> exit game mode.
        assert!(!step_aside_game(true, true, false, false, false));
        assert!(!step_aside_game(true, true, true, false, false));
        // Native Start opened outside a game (or over a non-game fullscreen video) -> never enter game mode.
        assert!(!step_aside_game(true, false, false, false, true));
        assert!(!step_aside_game(true, false, true, false, true));
        // Disabling the setting exits game mode immediately even while native Start is open.
        assert!(!step_aside_game(false, true, true, true, false));
        assert!(!step_aside_game(false, true, true, false, true));
    }
    #[test]
    fn stale_levels_after_pause_are_ignored() {
        let live = [0.7, 0.5, 0.9, 0.4, 0.6];
        assert_eq!(active_levels(true, true, live), Some(live));
        assert_eq!(active_levels(false, false, live), None);
        assert_eq!(active_levels(true, false, live), None);
        assert_eq!(active_levels(false, true, live), None);
    }
    fn bat(percent: u8, charging: bool, plugged: bool, saver: bool, minutes: Option<u32>) -> power::Battery {
        power::Battery { percent, charging, plugged, saver, minutes }
    }

    #[test]
    fn power_source_changed_tracks_ac_saver_and_presence() {
        let dc = Some(bat(80, false, false, false, Some(240)));
        let ac = Some(bat(80, false, true, false, Some(240)));
        assert!(power_source_changed(dc, ac));
        assert!(power_source_changed(ac, dc));

        let dc_saver = Some(bat(80, false, false, true, Some(240)));
        assert!(power_source_changed(dc, dc_saver));
        assert!(power_source_changed(dc_saver, dc));

        assert!(power_source_changed(None, dc));
        assert!(power_source_changed(dc, None));
    }

    #[test]
    fn power_source_changed_ignores_level_charging_or_none() {
        let base = Some(bat(80, false, false, false, Some(240)));
        assert!(!power_source_changed(base, Some(bat(79, false, false, false, Some(240)))));
        assert!(!power_source_changed(base, Some(bat(80, false, false, false, Some(230)))));
        assert!(!power_source_changed(base, Some(bat(80, true, false, false, Some(240)))));
        assert!(!power_source_changed(base, Some(bat(81, true, false, false, None))));
        assert!(!power_source_changed(None, None));
    }

    #[test]
    fn grace_window_prevents_instant_autohide_collapse_after_closing_panel() {
        // When a panel closes while auto-hide is active, `grace` acts as `revealed = true` so the bar
        // stays visible instead of snapping to `Side::Gone` on the very same frame.
        let closing_with_grace = Scene { away: true, revealed: true, used: false, middle: false, news: false, live: false };
        assert_eq!(Side::of(closing_with_grace), Side::Here);
        let after_grace_pointer_left = Scene { away: true, revealed: false, used: false, middle: false, news: false, live: false };
        assert_eq!(Side::of(after_grace_pointer_left), Side::Gone);
        // Standalone toast remains visible via `Side::Panel` even while bar is auto-hidden.
        let hidden_bar_with_toast = Scene { away: true, revealed: false, used: false, middle: true, news: false, live: false };
        assert_eq!(Side::of(hidden_bar_with_toast), Side::Panel);
    }

    #[test]
    fn fullscreen_game_start_menu_open_and_close_transitions_cleanly() {
        // Opening Start over a fullscreen game transitions `Side::Gone -> Side::Here` (`used = true`),
        // and closing Start via Windows logo or Win key immediately transitions back to `Side::Gone`
        // (`used = false`, `revealed = false` because `full = true` disables grace).
        let game_idle = Scene { away: true, revealed: false, used: false, middle: false, news: false, live: false };
        assert_eq!(Side::of(game_idle), Side::Gone);
        let game_start_open = Scene { away: true, revealed: false, used: true, middle: false, news: false, live: false };
        assert_eq!(Side::of(game_start_open), Side::Here);
        let game_start_closed = Scene { away: true, revealed: false, used: false, middle: false, news: false, live: false };
        assert_eq!(Side::of(game_start_closed), Side::Gone);
        // Toggle decision while game is active: Win key opens Start when closed, closes Start when open!
        assert_eq!(crate::input::answer(None, &What::Start, 1, true), crate::input::Answer::Open);
        assert_eq!(crate::input::answer(Some((&What::Start, 1)), &What::Start, 1, true), crate::input::Answer::Close);
        // When `step_aside == false`, a detected game NEVER marks the monitor as `covered`,
        // while non-game fullscreen videos still cover cleanly and `step_aside == true` covers games.
        assert!(!screen_covered_for_step_aside(false, true, true));
        assert!(screen_covered_for_step_aside(false, true, false));
        assert!(screen_covered_for_step_aside(true, true, true));
        assert!(!screen_covered_for_step_aside(true, false, true));
    }

    #[test]
    fn notification_tombstones_stop_inflight_poll_boomerang_on_dismiss_group_and_clear() {
        let mk = |id, aumid: &str, title: &str, body: &str, at| notify::Note {
            id,
            app: aumid.into(),
            aumid: aumid.into(),
            title: title.into(),
            body: body.into(),
            at,
            face: None,
            link: None,
        };
        let n1 = mk(101, "WhatsApp", "Maya", "Lunch?", 1000);
        let n2 = mk(102, "WhatsApp", "Alex", "On my way", 1002);
        let n3 = mk(201, "Mail", "Olek", "Slides ready", 1005);
        let t0 = Instant::now();

        let mut tomb = NoteTombstones::default();
        // 1. Single dismiss blocks both exact ID and re-emitted content signature with a new ID.
        tomb.dismiss(n1.id, Some(&n1), t0);
        let mut incoming = vec![n1.clone(), mk(999, "whatsapp", "Maya", "Lunch?", 1000), n2.clone(), n3.clone()];
        let mut new_ids = vec![101, 999, 102];
        tomb.filter(&mut incoming, &mut new_ids, t0 + Duration::from_secs(5));
        assert_eq!(incoming.iter().map(|n| n.id).collect::<Vec<_>>(), vec![102, 201]);
        assert_eq!(new_ids, vec![102]);

        // 2. Clear all drops all pre-clear notes from stale in-flight polls while allowing genuinely newer notes!
        tomb.clear_all(&[n2.clone(), n3.clone()], 1010, t0 + Duration::from_secs(6));
        let fresh = mk(301, "Mail", "Sam", "Brand new after clear", 1012);
        let mut stale_poll = vec![n2.clone(), n3.clone(), mk(250, "Mail", "Old unseen", "Before clear", 1009), fresh.clone()];
        let mut stale_new = vec![250, 301];
        tomb.filter(&mut stale_poll, &mut stale_new, t0 + Duration::from_secs(8));
        assert_eq!(stale_poll.iter().map(|n| n.id).collect::<Vec<_>>(), vec![301]);
        assert_eq!(stale_new, vec![301]);

        // 3. Tombstones expire cleanly after the 30s hold window.
        let mut after_ttl = vec![n1];
        let mut after_new = vec![101];
        tomb.filter(&mut after_ttl, &mut after_new, t0 + Duration::from_secs(37));
        assert_eq!(after_ttl.len(), 1);
    }

    #[test]
    fn clipboard_single_store_delete_and_recapture_guard_never_resurrect() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        st.stash.push(lumo_core::stash::StashKind::Text("first".into()), 10, None);
        st.stash.push(lumo_core::stash::StashKind::Text("second".into()), 20, None);
        st.stash.push(lumo_core::stash::StashKind::Text("third".into()), 30, None);
        let ids: Vec<u64> = st.stash.find("", lumo_core::stash::Sort::All);
        assert_eq!(ids.len(), 3);

        // Single delete removes immediately from the sole authoritative store.
        let removed_kind = st.stash.get(ids[0]).unwrap().kind.clone();
        st.stash.remove(ids[0]);
        assert_eq!(st.stash.find("", lumo_core::stash::Sort::All).len(), 2);

        // Stray duplicate WM_CLIPBOARDUPDATE right after delete is suppressed; intentional re-copy later succeeds.
        let t0 = Instant::now();
        let mut guard = crate::clips::ClipDeleteGuard::default();
        guard.record(removed_kind.clone(), t0);
        assert!(guard.should_suppress(&removed_kind, t0 + Duration::from_millis(400)));
        assert!(!guard.should_suppress(&removed_kind, t0 + Duration::from_secs(2)));

        // Select-All delete leaves zero items with no secondary clip_history fallback to resurrect them.
        for id in st.stash.find("", lumo_core::stash::Sort::All) {
            st.stash.remove(id);
        }
        assert!(st.stash.items.is_empty());
        assert!(st.stash.find("", lumo_core::stash::Sort::All).is_empty());
    }

    #[test]
    fn undo_clipboard_restore_clears_delete_guard_and_restores_item() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let kind = lumo_core::stash::StashKind::Text("important snippet".into());
        st.stash.push(kind.clone(), 100, None);
        let removed = st.stash.items[0].clone();
        st.stash.remove(removed.id);
        assert!(st.stash.items.is_empty());

        let t0 = Instant::now();
        let mut guard = crate::clips::ClipDeleteGuard::default();
        guard.record(kind.clone(), t0);
        assert!(guard.should_suppress(&kind, t0 + Duration::from_millis(200)));

        // Arming 4.5s UndoToast and executing restore clears delete guard + puts item back.
        let toast = UndoToast::new(UndoKind::Clipboard(vec![removed.clone()]), "Deleted", t0);
        assert!(toast.active(t0 + Duration::from_secs(4)));
        assert!(!toast.active(t0 + Duration::from_secs(5)));
        if let UndoKind::Clipboard(items) = toast.kind {
            let kinds: Vec<_> = items.iter().map(|i| i.kind.clone()).collect();
            guard.forget(&kinds);
            for item in items {
                st.stash.items.insert(0, item);
            }
        }
        assert!(!guard.should_suppress(&kind, t0 + Duration::from_millis(200)));
        assert_eq!(st.stash.items.len(), 1);
        assert_eq!(st.stash.items[0].kind, kind);
    }
}
