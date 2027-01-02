//! Work done away from the interface: files, network, pictures. Each job sends its result back.
use lumo_core::agents::Agent;
use lumo_core::color::Color;
use lumo_core::date::{self, Date};
use lumo_core::feeds::{self, Town};
use lumo_core::i18n::tr;
use lumo_core::ics::{self, Event};
use lumo_core::removal::Remove;
use lumo_core::stash::{is_shot, Picture, StashKind};
use lumo_core::usage::{self, Plan};
use lumo_platform as os;
use lumo_platform::image::Pixels;
use lumo_platform::util::{data_dir, hwnd, thread, to_local};
use lumo_platform::Post;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Everything that arrives from other threads.
pub enum Msg {
    Key(os::keys::Key),
    Track(Option<os::media::Track>),
    Players(Vec<os::media::Player>),
    Levels([f32; os::audio::BANDS]),
    CallLevels(os::audio::CallLevels),
    Sound(os::audio::Sound),
    Net(os::net::Net),
    Screens(Vec<os::power::Screen>),
    Brightness(os::power::BrightnessChange),
    Schemes((Option<os::power::Mode>, Vec<os::power::Plan>)),
    InUse(os::privacy::InUse),
    Notes(os::notify::Event),
    Tray(os::tray::Event),
    Background(Vec<os::tray::BackgroundItem>),
    Mail(os::mail::Event),
    Windows(os::wins::Change),
    Stats(os::stats::Stats, Option<Vec<os::stats::Process>>, Option<Vec<os::stats::MemoryApp>>),
    StartupApps(Vec<os::startup::StartupApp>),
    DiskSummary(os::disk::DiskSummary),
    DiskCleaned(os::disk::CleanupReport),
    /// Complete fast storage breakdown + 9 cleanup targets + summary scanned off the UI thread.
    DiskBreakdown(os::disk::DiskBreakdown, Vec<os::disk::CleanupTarget>, os::disk::DiskSummary),
    /// Live cleanup progress callback `(fraction 0.0..=1.0, label)`.
    DiskCleanProgress(f32, String),
    /// Granular target-based disk cleanup finished.
    DiskCleanFinished(os::disk::CleanupReport),
    /// Enumerated WASAPI capture/render/virtual devices + active routable audio apps for Coda Voice Mixer.
    VoiceDevices(Vec<os::voice::AudioDevice>, Vec<os::voice::RoutableApp>),
    NightLight(bool),
    /// Off-UI-thread count of visible user apps currently open on a monitor (`What::Spaces`).
    OpenAppsCount(usize),
    /// Off-UI-thread Settings environment probes (`autostart`, `claude_ready`, `has_wallpaper_backup`).
    SettingsProbes {
        autostart: bool,
        claude_ready: bool,
        has_wallpaper_backup: bool,
    },
    /// Background atomic save completion report (`false` means retry later).
    Saved(bool),
    Copied(Copied),
    /// The pointer moves with something dragged out of the stash.
    Dragged,
    /// It has been let go; `true` when somebody took it.
    Taken(bool),
    Icon(String, Option<Pixels>),
    /// The id and the name of an app that is gone, or what went wrong.
    Uninstalled(String, String, Result<(), String>),
    /// Structured inspection / progress / completion events from the on-demand Uninstaller.
    Uninstall(os::uninstall::UninstallEvent),
    /// Async off-UI-thread Task Manager snapshot (`What::Tasks`).
    TasksSnapshot(os::taskmgr::TaskMgrSnapshot),
    Apps(Vec<os::apps::App>),
    /// Installed apps changed on this computer.
    AppsChanged,
    /// What is pinned to the Windows taskbar.
    Pins(Vec<lumo_core::tasks::Shortcut>),
    Name(String, String),
    Recent(Vec<(String, String)>),
    Files(String, Vec<os::files::Hit>),
    Weather(Option<(Town, os::weather::CurrentWeather)>),
    Towns(Vec<Town>),
    Events(Vec<Event>),
    Github(Vec<(Date, u8, u32)>),
    Limits(Vec<Plan>, Found),
    Release(crate::update::Answer),
    /// How much of the new version is here, 0–1.
    Fetched(f32),
    /// It is in place, or what went wrong.
    Updated(Result<(), String>),
    /// The threads of T3 Code, if they could be read.
    Agents(Option<Vec<Agent>>),
    /// Aggregated local AI agent activity & limits (Antigravity, Claude, Codex, T3 Code).
    AiStatus(os::agents::AiStatus),
    /// Unified multi-account AI poll result (`AccountStatus`, merged `Plan`s, `any_working`).
    AiAccountsPolled(Vec<os::ai_accounts::AccountStatus>, Vec<Plan>, bool),
    /// GitHub Copilot OAuth Device Flow start result.
    CopilotDeviceStarted {
        account_id: String,
        label: String,
        res: Result<os::ai_accounts::DeviceFlowStart, String>,
    },
    /// GitHub Copilot OAuth Device Flow poll step result.
    CopilotDevicePolled {
        account_id: String,
        label: String,
        status: os::ai_accounts::DevicePollStatus,
    },
    /// Async native Vault sync / unlock / import result (`account_id`, `items` or `VaultError`).
    VaultSynced {
        account_id: String,
        res: Result<Vec<os::vault::VaultItem>, os::vault::VaultError>,
    },
    /// Result of probing whether official Proton Pass CLI (`pass-cli.exe`) is installed.
    ProtonCliDetected(bool),
    /// Result of probing whether local Proton Mail Bridge (`127.0.0.1:1143`) is reachable.
    ProtonBridge(bool),
    /// Result of importing a Proton Pass JSON file (DPAPI-encrypted on disk).
    VaultImported {
        account_id: String,
        label: String,
        res: Result<Vec<os::vault::VaultItem>, os::vault::VaultError>,
    },
    /// Async synced/plain LRC lyrics fetch result for `What::Music`.
    Lyrics(os::lyrics::LyricsResult),
    /// A small picture of the desktop, its colour, and blurred ones for glass, by screen.
    Wallpaper(Pixels, Option<Color>, Vec<(isize, Pixels)>),
    Wallpapers(Vec<String>),
    /// Updated availability of the pre-Smooth desktop wallpaper backup (`"Put it back"`).
    WallpaperRestored(bool),
    /// Live browser download & Explorer file-copy snapshot from `TransferWatcher`.
    Transfers(Vec<os::downloads::LiveTransfer>),
    /// Bluetooth battery snapshot + newly fired Connect / LowBattery alerts.
    BtBattery(Vec<os::bt_battery::BtBatteryInfo>, Vec<os::bt_battery::BtBatteryEvent>),
    /// Completion of a background File Shelf Quick Action (WIC convert/compress/strip-EXIF or ZIP).
    ShelfOpDone {
        path: Option<PathBuf>,
        message: String,
        ok: bool,
    },
    /// Connected removable USB drives scan result.
    UsbDrives(Vec<os::usb::RemovableDrive>),
    /// Result of safely ejecting removable drive `letter`.
    UsbEjectDone(char, os::usb::EjectResult),
    /// Result of exporting a sanitized `.lumo` setup bundle via SaveFileDialog.
    BundleExported(Result<PathBuf, String>),
    /// Result of importing a `.lumo` setup bundle via OpenFileDialog (`None` = user cancelled).
    BundleImported(Option<Result<Box<lumo_core::config::Config>, String>>),
    /// Real-time local Wi-Fi Phone Drop event (`Incoming`, `Received`, `TextReceived`).
    Drop(os::airdrop::DropEvent),
    /// Native Lumo capture overlay result (`Shot`, `StartRecord`, or `Canceled`).
    CaptureDone(os::capture::CaptureResult),
    /// Native hardware screen recorder finished writing MP4 (or returned an error).
    RecordDone(Result<PathBuf, String>),
    ChosenIcon(String, String),
    /// Colour under the pointer while picking; `true` when it was clicked.
    Picked(Option<(Color, i32, i32, bool)>),
}

/// A way back to the interface's thread, which it wakes up.
#[derive(Clone)]
pub struct Link {
    tx: Sender<Msg>,
    host: isize,
    woken: Arc<AtomicBool>,
}
impl Link {
    pub fn new(host: isize) -> (Link, Receiver<Msg>) {
        let (tx, rx) = channel();
        (Link { tx, host, woken: Default::default() }, rx)
    }
    pub fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        // One wake-up is enough for any number of messages.
        if !self.woken.swap(true, SeqCst) {
            unsafe {
                let _ = PostMessageW(Some(hwnd(self.host)), crate::win::WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
    /// Call before reading the messages.
    pub fn awake(&self) {
        self.woken.store(false, SeqCst);
    }
    pub fn post<T: 'static>(&self, wrap: fn(T) -> Msg) -> Post<T> {
        let me = Mutex::new(self.clone());
        Arc::new(move |v| me.lock().unwrap().send(wrap(v)))
    }
}

type IconJob = (String, Option<isize>);

/// On-demand picture loader: spawns a single lightweight worker thread only while icons are queued
/// and exits cleanly after 10 seconds idle to keep thread count and RAM strictly minimal.
pub struct Loader {
    link: Link,
    tx: Mutex<Option<Sender<IconJob>>>,
}
impl Loader {
    pub fn new(link: &Link) -> Loader {
        Loader { link: link.clone(), tx: Mutex::new(None) }
    }
    pub fn load(&self, key: String, window: Option<isize>) {
        let mut slot = self.tx.lock().unwrap();
        if let Some(tx) = slot.as_ref() {
            if tx.send((key.clone(), window)).is_ok() {
                return;
            }
        }
        let (tx, rx) = channel::<(String, Option<isize>)>();
        let _ = tx.send((key, window));
        *slot = Some(tx);
        drop(slot);
        let link = self.link.clone();
        thread("pictures", move || {
            while let Ok((key, window)) = rx.recv_timeout(Duration::from_secs(10)) {
                let p = crate::icons::load(&key, window);
                link.send(Msg::Icon(key, p));
            }
        });
    }
}

/// Fast startup pins loader: reads only pinned taskbar `.lnk` files without touching WinRT PackageManager.
pub fn pins(link: &Link) {
    let link = link.clone();
    thread("pins", move || {
        link.send(Msg::Pins(os::apps::taskbar_pins()));
    });
}

/// Gather live tray/background process metadata off the UI thread (only called when `In background` opens).
pub fn background(link: &Link, icons: Vec<os::tray::Icon>) {
    let link = link.clone();
    thread("background", move || {
        let info = os::tray::background_info(&icons);
        link.send(Msg::Background(info));
    });
}

/// Enumerate Windows Startup Apps off the UI thread (filtering OS/updater noise by default).
pub fn startup(link: &Link) {
    let link = link.clone();
    thread("startup", move || {
        link.send(Msg::StartupApps(os::startup::list_all(false)));
    });
}

/// Sample the built-in Task Manager completely off the UI thread (0 blocking, instant open!).
pub fn tasks_sample(
    link: &Link,
    sampler: Arc<Mutex<Option<os::taskmgr::TaskMgrSampler>>>,
    include_services: bool,
    need_ports: bool,
    include_net: bool,
) {
    let link = link.clone();
    thread("tasks-sample", move || {
        let snap = {
            let Ok(mut guard) = sampler.lock() else { return };
            let s = guard.get_or_insert_with(os::taskmgr::TaskMgrSampler::new);
            s.sample(include_services, need_ports, include_net)
        };
        link.send(Msg::TasksSnapshot(snap));
    });
}

/// Scan safe disk cleanup categories off the UI thread (`What::Disk`).
pub fn disk_summary(link: &Link) {
    let link = link.clone();
    thread("disk-summary", move || {
        link.send(Msg::DiskSummary(os::disk::disk_summary()));
    });
}

/// Clean selected safe cache/temp categories off the UI thread (`What::Disk`).
pub fn disk_clean(link: &Link, kinds: Vec<os::disk::CleanupKind>) {
    let link = link.clone();
    thread("disk-clean", move || {
        let report = os::disk::clean_disk(&kinds);
        link.send(Msg::DiskCleaned(report));
        link.send(Msg::DiskSummary(os::disk::disk_summary()));
    });
}

/// Fast parallel `C:\` storage breakdown + complete 9-target cleanup scan off the UI thread.
pub fn disk_scan_all(link: &Link, force: bool) {
    let link = link.clone();
    thread("disk-scan-all", move || {
        if force {
            os::disk::invalidate_breakdown_cache();
        }
        let breakdown = os::disk::scan_disk_breakdown();
        let targets = os::disk::scan_cleanup_targets();
        let summary = os::disk::disk_summary();
        link.send(Msg::DiskBreakdown(breakdown, targets, summary));
    });
}

/// Clean selected cleanup target IDs with live progress callbacks off the UI thread.
pub fn disk_clean_targets(link: &Link, ids: Vec<String>) {
    let link = link.clone();
    thread("disk-clean-targets", move || {
        let prog_link = link.clone();
        let report = os::disk::run_cleanup(&ids, |frac, label| {
            prog_link.send(Msg::DiskCleanProgress(frac, label.to_string()));
        });
        link.send(Msg::DiskCleanFinished(report));
        os::disk::invalidate_breakdown_cache();
        let breakdown = os::disk::scan_disk_breakdown();
        let targets = os::disk::scan_cleanup_targets();
        let summary = os::disk::disk_summary();
        link.send(Msg::DiskBreakdown(breakdown, targets, summary));
    });
}

/// Enumerate WASAPI capture/render/virtual devices and active routable audio apps off the UI thread.
pub fn voice_devices(link: &Link) {
    let link = link.clone();
    thread("voice-devices", move || {
        let devices = os::voice::enumerate_devices();
        let apps = os::voice::enumerate_routable_apps();
        link.send(Msg::VoiceDevices(devices, apps));
    });
}

/// Query Windows Night Light state off the UI thread.
pub fn night_light(link: &Link) {
    let link = link.clone();
    thread("night-light", move || {
        link.send(Msg::NightLight(os::power::night_light()));
    });
}

/// Snapshot visible user apps on `monitor` off the UI thread so opening Spaces never blocks a frame.
pub fn open_apps_count(link: &Link, monitor: isize) {
    let link = link.clone();
    thread("open-apps-count", move || {
        let snap = os::wins::snapshot_open_apps(Some(monitor));
        let unique: std::collections::HashSet<String> = snap
            .iter()
            .map(|w| lumo_core::tasks::canonical_path(if !w.exe.is_empty() { &w.exe } else { &w.aumid }))
            .filter(|s| !s.is_empty())
            .collect();
        link.send(Msg::OpenAppsCount(unique.len()));
    });
}

/// Probe Settings registry/disk flags off the UI thread so opening Settings is instant.
pub fn settings_probes(link: &Link) {
    let link = link.clone();
    thread("settings-probes", move || {
        let autostart = crate::install::autostart();
        let claude_ready = crate::install::claude_ready();
        let has_wallpaper_backup = os::wallpaper::has_original_wallpaper();
        link.send(Msg::SettingsProbes { autostart, claude_ready, has_wallpaper_backup });
    });
}

/// Serialized atomic file writes queued off the UI thread so typing Notes or editing settings
/// NEVER causes a synchronous disk stall on the compositor thread.
#[derive(Default)]
pub struct SaveBatch {
    pub files: Vec<(PathBuf, Vec<u8>)>,
}

/// Coalesced background file persistence worker (spawns lazily and exits after 10s idle).
pub struct Saver {
    link: Link,
    tx: Mutex<Option<Sender<SaveBatch>>>,
}
impl Saver {
    pub fn new(link: &Link) -> Saver {
        Saver { link: link.clone(), tx: Mutex::new(None) }
    }
    pub fn push(&self, mut batch: SaveBatch) {
        if batch.files.is_empty() {
            return;
        }
        let mut slot = self.tx.lock().unwrap();
        if let Some(tx) = slot.as_ref() {
            match tx.send(batch) {
                Ok(()) => return,
                Err(e) => batch = e.0,
            }
        }
        let (tx, rx) = channel::<SaveBatch>();
        let _ = tx.send(batch);
        *slot = Some(tx);
        drop(slot);
        let link = self.link.clone();
        thread("save-worker", move || {
            while let Ok(first) = rx.recv_timeout(Duration::from_secs(10)) {
                // Coalesce queued batches so rapid edits write only the newest bytes per path.
                let mut latest = std::collections::HashMap::<PathBuf, Vec<u8>>::new();
                for (p, b) in first.files {
                    latest.insert(p, b);
                }
                while let Ok(more) = rx.try_recv() {
                    for (p, b) in more.files {
                        latest.insert(p, b);
                    }
                }
                let mut ok = true;
                for (path, bytes) in latest {
                    ok &= lumo_core::store::write_atomic(&path, &bytes).is_ok();
                }
                link.send(Msg::Saved(ok));
            }
        });
    }
}

pub struct Copied {
    pub kind: StashKind,
    pub picture: Option<Picture>,
    /// A small version of a screenshot, to show at once.
    pub small: Option<Pixels>,
    /// Desktop screen coordinates `(x, y)` of the copy caret or pointer captured at `WM_CLIPBOARDUPDATE`.
    pub origin: (i32, i32),
}

/// Reads what was copied, when told that something was. Programs may take their time to hand it over,
/// and a big picture takes a while to save.
pub fn clips(link: &Link) -> Sender<(i32, i32)> {
    let (tx, rx) = channel::<(i32, i32)>();
    let link = link.clone();
    thread("clipboard", move || {
        let mut sequence = 0;
        while let Ok(mut origin) = rx.recv() {
            // Of several in a row only the last is still there.
            while let Ok(next) = rx.try_recv() {
                origin = next;
            }
            // What we copied ourselves is already where it belongs.
            if os::clipboard::owner() == link.host {
                continue;
            }
            // Asked first: the program may be gone once its picture has been read.
            let from = os::clipboard::owner_program().unwrap_or_default();
            let plain = |kind| Some(Copied { kind, picture: None, small: None, origin });
            let c = os::clipboard::read_changed(0, &mut sequence).and_then(|c| match c {
                os::clipboard::Clip::Text(t) => plain(StashKind::Text(t)),
                os::clipboard::Clip::Files(f) => plain(StashKind::Files(f)),
                os::clipboard::Clip::Image(p) => keep_picture(&p, None, &from, origin),
                os::clipboard::Clip::Png(b) => keep_picture(&os::image::decode(&b, 0).ok()?, Some(&b), &from, origin),
            });
            if let Some(c) = c {
                link.send(Msg::Copied(c));
            }
        }
    });
    tx
}
/// The longer side of a picture that is looked at closely.
pub const BIG: u32 = 720;
/// Save a picture that was copied. It gets a name that says something wherever it is dragged to, in a
/// folder of its own.
fn keep_picture(p: &Pixels, png: Option<&[u8]>, from: &str, origin: (i32, i32)) -> Option<Copied> {
    let shot = is_shot(from, os::keys::since_snip());
    let dir = data_dir().join("stash");
    // The same picture gets the same name, so copying it twice keeps it once.
    let sum = p.bgra.as_chunks::<8>().0.iter().fold(p.w as u64 * 31 + p.h as u64, |h, c| (h.rotate_left(5) ^ u64::from_le_bytes(*c)).wrapping_mul(0x517c_c1b7_2722_0a95));
    let own = dir.join(format!("{sum:016x}"));
    // Versions before 0.4 had no folders.
    let old = own.with_extension("png");
    let there = || std::fs::read_dir(&own).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "png"));
    let path = match Some(old).filter(|o| o.exists()).or_else(there) {
        Some(p) => p,
        None => {
            std::fs::create_dir_all(&own).ok()?;
            let what = if shot { tr("Screenshot") } else { tr("Picture") };
            let path = own.join(format!("{what} {}.png", date::stamp(os::util::local_now())));
            match png {
                Some(b) => lumo_core::store::write_atomic(&path, b).ok()?,
                None => os::image::save_png(&path, p).ok()?,
            }
            path
        }
    };
    let k = (BIG as f32 / p.w.max(p.h) as f32).min(1.0);
    Some(Copied {
        picture: Some(Picture { w: p.w, h: p.h, bytes: path.metadata().map_or(0, |m| m.len()), shot }),
        small: shot.then(|| p.shrink((p.w as f32 * k) as u32, (p.h as f32 * k) as u32)),
        kind: StashKind::Image(path.to_string_lossy().into_owned()),
        origin,
    })
}

#[derive(Clone, Copy)]
pub struct StatsAsk {
    pub disks: bool,
    pub disk_activity: bool,
    pub top: Option<bool>,
}

/// Measures the computer when asked: `Some(true)` also lists what takes the most memory, `Some(false)` processor.
pub fn stats(link: &Link) -> Sender<StatsAsk> {
    let (tx, rx) = channel::<StatsAsk>();
    let link = link.clone();
    thread("stats", move || {
        let mut s = os::stats::Sampler::default();
        while let Ok(mut ask) = rx.recv() {
            while let Ok(next) = rx.try_recv() {
                ask = next;
            }
            let now = s.sample(ask.disks, ask.disk_activity);
            let (list, mem_apps) = match ask.top {
                Some(true) => {
                    let procs = s.top(40, true);
                    let apps = s.top_memory(40);
                    (Some(procs), Some(apps))
                }
                Some(false) => (Some(s.top(10, false)), None),
                None => {
                    s.clear_top();
                    (None, None)
                }
            };
            link.send(Msg::Stats(now, list, mem_apps));
        }
    });
    tx
}

static APPS: AtomicU64 = AtomicU64::new(0);
pub fn apps(link: &Link) {
    let link = link.clone();
    let turn = APPS.fetch_add(1, SeqCst) + 1;
    thread("apps", move || {
        // Quick to read, so the bar does not wait for the list of apps to have its pins.
        link.send(Msg::Pins(os::apps::taskbar_pins()));
        let mut v = os::apps::installed();
        for g in os::apps::steam() {
            // Keep the Start shortcut and let the manifest supply the game folder.
            if let Some(a) = v.iter_mut().find(|a| lumo_core::tasks::same_steam_game(&a.id, &a.name, &g.id, &g.name)) {
                if a.id == g.id && a.place.is_empty() {
                    a.place = g.place;
                }
            } else {
                v.push(g);
            }
        }
        v.sort_by_key(|a| a.name.chars().flat_map(|c| lumo_core::search::fold(c).to_lowercase()).collect::<String>());
        // A newer scan has started in the meantime.
        if APPS.load(SeqCst) == turn {
            link.send(Msg::Apps(v));
        }
    });
}
/// Remove an app, and tell when it is gone. An uninstaller asks questions and starts others to do the
/// work, so what counts is the list of Windows. After ten minutes nobody waits any more.
pub fn uninstall(link: &Link, a: os::apps::App) {
    let link = link.clone();
    thread("uninstall", move || {
        let there = || match &a.remove {
            Remove::Entry(e) => os::apps::listed(e),
            Remove::Steam(_) => os::apps::steam().iter().any(|g| g.id == a.id),
            _ => false,
        };
        let done = match os::apps::uninstall(&a.remove) {
            Ok(false) => return,
            Ok(true) => {
                let mut turns = 0;
                while there() {
                    turns += 1;
                    if turns > 300 {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
                Ok(())
            }
            Err(e) => Err(e),
        };
        link.send(Msg::Uninstalled(a.id, a.name, done));
    });
}
pub fn describe(link: &Link, exe: String) {
    let link = link.clone();
    thread("name", move || {
        let name = if exe.contains(":\\") || exe.starts_with("\\\\") {
            os::wins::describe(&exe)
        } else {
            os::apps::aumid_display_name(&exe).unwrap_or_default()
        };
        link.send(Msg::Name(exe, name));
    });
}
pub fn recent(link: &Link) {
    let link = link.clone();
    thread("recent", move || link.send(Msg::Recent(os::apps::recent(6))));
}
pub fn wallpapers(link: &Link) {
    let link = link.clone();
    thread("wallpapers", move || link.send(Msg::Wallpapers(os::wallpaper::choices(60))));
}

static QUERY: AtomicU64 = AtomicU64::new(0);
pub fn files(link: &Link, query: String) {
    let link = link.clone();
    let turn = QUERY.fetch_add(1, SeqCst) + 1;
    thread("files", move || {
        const MAX: usize = 8;
        // Something else may be typed in the meantime.
        let current = || QUERY.load(SeqCst) == turn;
        let mut hits = os::files::search(&query, MAX).unwrap_or_default();
        if current() {
            link.send(Msg::Files(query.clone(), hits.clone()));
        }
        if hits.len() < MAX && current() {
            let more = os::files::elsewhere(&query, MAX - hits.len());
            if !more.is_empty() && current() {
                hits.extend(more);
                link.send(Msg::Files(query, hits));
            }
        }
    });
}

pub fn weather(link: &Link, t: Option<&Town>) {
    let town = t.cloned();
    let link = link.clone();
    thread("weather", move || link.send(Msg::Weather(os::weather::fetch_or_detect(town.as_ref()))));
}
pub fn towns(link: &Link, name: &str) {
    let lang = lumo_core::i18n::language_code().to_string();
    let query = name.to_string();
    let link = link.clone();
    thread("towns", move || link.send(Msg::Towns(os::weather::search_towns(&query, &lang))));
}
/// Calendars from last year to next year; a calendar that cannot be fetched keeps its last copy.
pub fn calendars(link: &Link, urls: Vec<String>) {
    let link = link.clone();
    thread("calendars", move || {
        let today = Date::of(os::util::local_now());
        let dir = data_dir().join("calendars");
        let _ = std::fs::create_dir_all(&dir);
        let mut all = vec![];
        for u in &urls {
            let copy = dir.join(format!("{:016x}.ics", hash(u)));
            let text = match os::web::get(u) {
                Ok(t) if t.contains("BEGIN:VCALENDAR") => {
                    let _ = lumo_core::store::write_atomic(&copy, t.as_bytes());
                    t
                }
                _ => std::fs::read_to_string(&copy).unwrap_or_default(),
            };
            all.extend(ics::events(&text, today.add(-60), today.add(370), &to_local));
        }
        all.sort_by_key(|e| e.start);
        link.send(Msg::Events(all));
    });
}
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
pub fn github(link: &Link, user: &str) {
    if user.is_empty() || !user.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return;
    }
    let url = format!("https://github.com/users/{user}/contributions");
    let link = link.clone();
    thread("github", move || {
        if let Ok(t) = os::web::get(&url) {
            link.send(Msg::Github(feeds::contributions(&t)));
        }
    });
}

/// Where the status line command leaves what Claude Code told it.
pub fn claude_file() -> PathBuf {
    data_dir().join("claude.json")
}
fn age(p: &std::path::Path) -> Option<i64> {
    Some(p.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}
/// What the search for limits came upon.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// A change to local sign-in state can mean a different account.
    pub codex_since: Option<i64>,
    /// Accounts T3 Code knows; `None` when it is not on this PC.
    pub t3: Option<usize>,
    /// The Claude app writes its limits down here.
    pub claude: bool,
    /// Accounts in each source of one's own.
    pub own: Vec<usize>,
}

/// Where T3 Code keeps the state of its providers, one file for each.
fn t3_files() -> Option<Vec<PathBuf>> {
    let dir = std::fs::read_dir(os::agents::root()?.join("caches")).ok()?;
    let mut v: Vec<_> = dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    v.sort();
    Some(v)
}
pub fn agents(link: &Link) {
    let link = link.clone();
    thread("agents", move || {
        let rows = os::agents::root().and_then(|r| os::agents::read(&r));
        link.send(Msg::Agents(rows.map(|r| lumo_core::agents::agents(&r))));
    });
}
/// Poll local AI agent working status & limits (Antigravity, Claude, Codex, T3 Code) off the UI thread.
pub fn ai_status(link: &Link) {
    let link = link.clone();
    thread("ai-status", move || {
        link.send(Msg::AiStatus(os::agents::poll_status()));
    });
}
/// Reads the limits the tools left on this computer, and whatever else the settings name.
pub fn limits(link: &Link, cfg: &lumo_core::config::Ai) {
    let (link, cfg) = (link.clone(), cfg.clone());
    thread("limits", move || {
        let f = claude_file();
        let app = claude_app_file();
        let claude = app.is_some();
        let mut all = vec![];
        if cfg.antigravity {
            let status = os::agents::poll_status();
            for p in status.plans {
                if p.id == "antigravity" {
                    all.push(p);
                }
            }
        }
        if cfg.claude {
            all.extend(std::fs::read_to_string(&f).ok().and_then(|t| usage::claude(&t, age(&f)?)));
            all.extend(app.and_then(claude_app));
        }
        let home = cfg.codex.then(codex_home).flatten();
        let codex_since = home.as_ref().and_then(|p| age(&p.join("auth.json")));
        if let Some(home) = &home {
            all.extend(codex(home.join("sessions"), codex_since));
        }
        let files = t3_files();
        let mut t3: Vec<Plan> = files.iter().flatten().filter_map(|f| usage::t3(&std::fs::read_to_string(f).ok()?)).collect();
        // It reads all accounts together, so one that stayed behind was removed there.
        let newest = t3.iter().map(|p| p.seen).max().unwrap_or(0);
        t3.retain(|p| p.seen > newest - 86400);
        let mut found = Found { codex_since, t3: files.map(|_| t3.len()), claude, own: vec![] };
        if cfg.t3 {
            all.extend(t3);
        }
        for s in &cfg.sources {
            let own = match s.starts_with("https://") {
                true => usage::own(&fetched(s), s, os::util::now()),
                false => std::fs::read_to_string(s).map(|t| usage::own(&t, s, age(s.as_ref()).unwrap_or(0))).unwrap_or_default(),
            };
            found.own.push(own.len());
            all.extend(own);
        }
        all = usage::merge(all);
        // Antigravity, Claude, and Codex first, accounts of one service together.
        let maker: Vec<String> = all.iter().map(|p| p.maker.clone()).collect();
        all.sort_by_key(|p| match p.id.as_str() {
            "antigravity" => 0,
            "claude" => 1,
            "codex" => 2,
            _ => 3 + maker.iter().position(|m| *m == p.maker).unwrap_or(0),
        });
        // A slow custom source may have kept this worker alive across an account switch.
        if home.as_ref().and_then(|p| age(&p.join("auth.json"))) == codex_since {
            link.send(Msg::Limits(all, found));
        }
    });
}
/// A page, asked for at most every five minutes.
fn fetched(url: &str) -> String {
    static KEPT: Mutex<Vec<(String, Instant, String)>> = Mutex::new(vec![]);
    let mut kept = KEPT.lock().unwrap();
    if let Some(k) = kept.iter().find(|k| k.0 == url && k.1.elapsed().as_secs() < 290) {
        return k.2.clone();
    }
    let text = os::web::get(url).unwrap_or_default();
    kept.retain(|k| k.0 != url);
    kept.push((url.into(), Instant::now(), text.clone()));
    text
}
type Dated = (std::time::SystemTime, PathBuf);
/// In the folder of the Claude app: there is one for each edition of it.
fn claude_app_file() -> Option<Dated> {
    const NAME: &str = "plan-usage-history.json";
    let dir = |v: &str| std::env::var_os(v).map(PathBuf::from);
    let editions = std::fs::read_dir(dir("LOCALAPPDATA")?.join("Claude-Data")).into_iter().flatten().flatten().map(|e| e.path());
    let files = editions.chain(dir("APPDATA").map(|d| d.join("Claude"))).map(|d| d.join(NAME));
    files.filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f))).max_by_key(|f| f.0)
}
fn claude_app(f: Dated) -> Option<Plan> {
    // It is written a few times an hour and looked at more often.
    static KEPT: Mutex<Option<(Dated, String)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap();
    if kept.as_ref().is_none_or(|k| k.0 != f) {
        let text = std::fs::read_to_string(&f.1).ok()?;
        *kept = Some((f, text));
    }
    usage::claude_app(&kept.as_ref()?.1, os::util::now())
}
fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME").filter(|p| !p.is_empty()).map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".codex")))
}
fn codex(root: PathBuf, since: Option<i64>) -> Option<Plan> {
    use std::io::{Read, Seek, SeekFrom};
    // Year, month, day: the newest folders are the last ones by name.
    let newest = |p: &PathBuf| {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        v.reverse();
        v
    };
    let days = newest(&root).into_iter().take(2).flat_map(|y| newest(&y).into_iter().take(2)).flat_map(|m| newest(&m).into_iter().take(4));
    let mut files: Vec<_> = days.take(6).flat_map(|d| newest(&d)).filter_map(|f| Some((age(&f)?, f))).collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.truncate(5);
    usage::newest_codex(&files, since, |f| {
        // The limits are repeated all the time, so the end of the file is enough.
        let mut f = std::fs::File::open(f).ok()?;
        let len = f.metadata().ok()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(512 << 10))).ok()?;
        let mut b = vec![];
        f.read_to_end(&mut b).ok()?;
        Some(b)
    })
}

/// `screens`: the ones that need a blurred picture, as id, x, y, width, height.
pub fn wallpaper(link: &Link, main: (i32, i32), screens: Vec<(isize, i32, i32, i32, i32)>) {
    let link = link.clone();
    thread("wallpaper", move || {
        let small = os::wallpaper::pixels(&os::wallpaper::current(main.0, main.1), 320, 180);
        let accent = lumo_core::color::accent(&small.rgba());
        let blurred = screens
            .into_iter()
            .map(|(id, x, y, w, h)| {
                let mut p = os::wallpaper::pixels(&os::wallpaper::current(x + w / 2, y + h / 2), (w / 8).max(1) as u32, (h / 8).max(1) as u32);
                p.blur(lumo_compose::glass::WALLPAPER_BLUR_RADIUS);
                (id, p)
            })
            .collect();
        link.send(Msg::Wallpaper(small, accent, blurred));
    });
}

/// Let the user choose a picture for an app.
pub fn choose_icon(link: &Link, id: String) {
    let link = link.clone();
    thread("icon", move || {
        if let Some(p) = crate::pick::file() {
            link.send(Msg::ChosenIcon(id, p));
        }
    });
}

/// Poll all unified multi-account AI connections off the UI thread.
pub fn poll_ai_accounts(link: &Link, accounts: Vec<lumo_core::config::AiAccount>, fetch_remote: bool) {
    let link = link.clone();
    thread("ai-accounts", move || {
        let (statuses, plans, any_working) = os::ai_accounts::poll_all_accounts(&accounts, fetch_remote);
        link.send(Msg::AiAccountsPolled(statuses, plans, any_working));
    });
}

/// Start GitHub Copilot OAuth Device Flow off the UI thread.
pub fn copilot_device_start(link: &Link, account_id: String, label: String) {
    let link = link.clone();
    thread("copilot-device", move || {
        let res = os::ai_accounts::start_github_device_flow();
        link.send(Msg::CopilotDeviceStarted { account_id, label, res });
    });
}

/// Poll GitHub Copilot OAuth Device Flow token once off the UI thread.
pub fn copilot_device_poll(link: &Link, account_id: String, label: String, device_code: String) {
    let link = link.clone();
    thread("copilot-poll", move || {
        let status = os::ai_accounts::poll_github_device_token(&device_code);
        link.send(Msg::CopilotDevicePolled { account_id, label, status });
    });
}

/// Probe whether `pass-cli.exe` is available on this machine.
pub fn detect_proton_cli(link: &Link) {
    let link = link.clone();
    thread("proton-cli-check", move || {
        link.send(Msg::ProtonCliDetected(os::vault::detect_proton_pass_cli().is_some()));
    });
}

/// Login & sync a Bitwarden / Vaultwarden account off the UI thread (saves refresh token in Credential Manager).
pub fn vault_bitwarden_sync(link: &Link, account_id: String, server: String, auth: os::vault::BitwardenAuth) {
    let link = link.clone();
    thread("vault-bw", move || {
        let res = os::vault::bitwarden_login_and_sync(&server, &account_id, &auth).map(|r| {
            if let Some(rt) = &r.refresh_token {
                let _ = os::vault::save_secret(&account_id, &r.email, rt);
            }
            r.items
        });
        link.send(Msg::VaultSynced { account_id, res });
    });
}

/// Sync a Proton Pass account via official `pass-cli.exe` or DPAPI-encrypted local vault off the UI thread.
pub fn vault_proton_sync(link: &Link, account_id: String, email: String, use_cli: bool) {
    let link = link.clone();
    thread("vault-proton", move || {
        let res = if use_cli {
            os::vault::proton_pass_cli_sync(&account_id, &email)
        } else {
            os::vault::load_dpapi_vault(&account_id)
        };
        link.send(Msg::VaultSynced { account_id, res });
    });
}

/// Open native JSON file picker and import a Proton Pass export encrypted at rest with Windows DPAPI.
pub fn vault_import_proton_json(link: &Link, account_id: String, label: String) {
    let link = link.clone();
    thread("vault-import", move || {
        let Some(path) = crate::pick::json_file() else { return };
        let res = std::fs::read(&path)
            .map_err(|e| os::vault::VaultError::Io(e.to_string()))
            .and_then(|bytes| os::vault::import_proton_pass_export(&account_id, &bytes));
        link.send(Msg::VaultImported { account_id, label, res });
    });
}

fn fmt_bytes_short(b: u64) -> String {
    if b >= 1_048_576 {
        format!("{:.1} MB", b as f64 / 1_048_576.0)
    } else if b >= 1024 {
        format!("{} KB", (b + 512) / 1024)
    } else {
        format!("{b} B")
    }
}

/// Convert a Shelf image item to `fmt` via native Windows WIC off the UI thread.
pub fn shelf_convert(link: &Link, path: PathBuf, fmt: os::shelf_ops::ImageFormat) {
    let link = link.clone();
    thread("shelf-convert", move || match os::shelf_ops::convert_image(&path, fmt) {
        Ok(out) => {
            let ext = fmt.ext().to_ascii_uppercase();
            link.send(Msg::ShelfOpDone { path: Some(out), message: format!("Converted to {ext}"), ok: true });
        }
        Err(e) => link.send(Msg::ShelfOpDone { path: None, message: e, ok: false }),
    });
}

/// Resize & compress a Shelf image item (`max_dim: 1920, quality: 0.82`) off the UI thread.
pub fn shelf_compress(link: &Link, path: PathBuf) {
    let link = link.clone();
    thread("shelf-compress", move || match os::shelf_ops::compress_resize_image(&path, 1920, 0.82) {
        Ok((out, before, after)) => {
            let saved = if before > 0 && after < before {
                (((before - after) as f64 / before as f64) * 100.0).round() as u64
            } else {
                0
            };
            let msg = if saved > 0 {
                format!("Saved {saved}% · {}", fmt_bytes_short(after))
            } else {
                format!("Optimized · {}", fmt_bytes_short(after))
            };
            link.send(Msg::ShelfOpDone { path: Some(out), message: msg, ok: true });
        }
        Err(e) => link.send(Msg::ShelfOpDone { path: None, message: e, ok: false }),
    });
}

/// Strip EXIF/GPS/camera metadata from a Shelf image off the UI thread.
pub fn shelf_strip_exif(link: &Link, path: PathBuf) {
    let link = link.clone();
    thread("shelf-exif", move || match os::shelf_ops::strip_exif_image(&path) {
        Ok(out) => link.send(Msg::ShelfOpDone { path: Some(out), message: "EXIF removed".into(), ok: true }),
        Err(e) => link.send(Msg::ShelfOpDone { path: None, message: e, ok: false }),
    });
}

/// Compress all file items currently on the File Shelf into one `.zip` archive off the UI thread.
pub fn shelf_zip(link: &Link, paths: Vec<PathBuf>) {
    let link = link.clone();
    let count = paths.len();
    thread("shelf-zip", move || match os::shelf_ops::zip_files(&paths) {
        Ok((out, bytes)) => {
            let msg = format!("Zipped {count} {} · {}", if count == 1 { "item" } else { "items" }, fmt_bytes_short(bytes));
            link.send(Msg::ShelfOpDone { path: Some(out), message: msg, ok: true });
        }
        Err(e) => link.send(Msg::ShelfOpDone { path: None, message: e, ok: false }),
    });
}

/// Scan connected removable USB drives off the UI thread (event-driven on `WM_DEVICECHANGE` & Disk open).
pub fn usb_list(link: &Link) {
    let link = link.clone();
    thread("usb-list", move || {
        link.send(Msg::UsbDrives(os::usb::list_removable_drives()));
    });
}

/// Safely eject a removable drive off the UI thread (or inspect locking apps via Restart Manager).
pub fn usb_eject(link: &Link, letter: char) {
    let link = link.clone();
    thread("usb-eject", move || {
        let res = os::usb::eject_drive(letter);
        link.send(Msg::UsbEjectDone(letter, res));
    });
}

/// Poll Bluetooth PnP battery levels off the UI thread using the shared `BtBatteryTracker`.
pub fn bt_battery_poll(link: &Link, tracker: Arc<Mutex<os::bt_battery::BtBatteryTracker>>) {
    let link = link.clone();
    thread("bt-battery", move || {
        let (devs, events) = if let Ok(mut t) = tracker.lock() {
            let ev = t.poll();
            (t.devices().to_vec(), ev)
        } else {
            return;
        };
        link.send(Msg::BtBattery(devs, events));
    });
}

/// Open native Windows SaveFileDialog and write a sanitized `.lumo` setup bundle off the UI thread.
pub fn bundle_export(link: &Link, json: String) {
    let link = link.clone();
    thread("bundle-export", move || {
        let Some(path) = crate::pick::save_lumo_bundle() else { return };
        let pb = PathBuf::from(&path);
        match std::fs::write(&pb, json.as_bytes()) {
            Ok(()) => link.send(Msg::BundleExported(Ok(pb))),
            Err(e) => link.send(Msg::BundleExported(Err(e.to_string()))),
        }
    });
}

/// Open native Windows OpenFileDialog and import a `.lumo` setup bundle off the UI thread.
pub fn bundle_import(link: &Link, current: lumo_core::config::Config) {
    let link = link.clone();
    thread("bundle-import", move || {
        let Some(path) = crate::pick::open_lumo_bundle() else {
            link.send(Msg::BundleImported(None));
            return;
        };
        let res = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| lumo_core::bundle::import_bundle(&raw, &current).map(Box::new));
        link.send(Msg::BundleImported(Some(res)));
    });
}

/// Render a curated flagship studio `WallScene` at monitor resolution and apply it as static desktop wallpaper.
pub fn apply_static_wall(link: &Link, scene: lumo_compose::WallScene, w: u32, h: u32) {
    let link = link.clone();
    thread("wall-apply", move || {
        let _ = os::wallpaper::backup_original_wallpaper();
        let rw = w.clamp(640, 3840);
        let rh = h.clamp(360, 2160);
        let rgba = lumo_compose::render_wall_rgba(scene, rw, rh);
        let _ = os::wallpaper::save_rgba_as_wallpaper(&rgba, rw, rh, scene.id());
        link.send(Msg::WallpaperRestored(os::wallpaper::has_original_wallpaper()));
    });
}
