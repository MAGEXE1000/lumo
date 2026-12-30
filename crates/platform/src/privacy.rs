//! Real-time live activity detection: voice/video calls, gaming parties (Xbox Party Chat Host,
//! Discord, Teams, Zoom, Slack, Telegram, WhatsApp, Steam Voice, browser WebRTC), active screen
//! recordings (OBS, Xbox Game Bar capture, Snipping Tool, NVIDIA Overlay, ShareX, Bandicam, etc.),
//! and camera usage — plus safe open / hang-up / stop-recording controls.
//!
//! Zero polling while idle (pure event-driven WASAPI + Registry notifications); active-only 1.5 s
//! safety watchdog while a live activity is on screen so nothing can ever get stuck.
use crate::audio::{CallTarget, CaptureSession, Ears};
use crate::util::{file_stem, process_alive, process_path};
use crate::Post;
use std::collections::HashSet;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount64};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityKind {
    Party,
    VoiceCall,
    VideoCall,
    Recording,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    /// Stable key for identity/dedup across updates.
    pub key: String,
    /// Best key to pass to `apps::icon()` for a high-quality icon (AUMID or full exe path).
    pub icon_key: String,
    /// Owning process id (0 if unknown).
    pub pid: u32,
    /// Full executable path, if known.
    pub exe: String,
    /// UWP AppUserModelId, if packaged.
    pub aumid: String,
    /// Human-friendly display name (e.g. `"Xbox Party Chat Host"`, `"Discord"`, `"Snipping Tool"`).
    pub name: String,
    pub kind: ActivityKind,
    pub camera: bool,
    pub screen: bool,
}

impl Activity {
    pub fn call_target(&self) -> CallTarget {
        CallTarget { pid: self.pid, exe: self.exe.clone(), aumid: self.aumid.clone() }
    }

    pub fn is_call(&self) -> bool {
        matches!(self.kind, ActivityKind::Party | ActivityKind::VoiceCall | ActivityKind::VideoCall)
    }

    pub fn is_recording(&self) -> bool {
        self.kind == ActivityKind::Recording
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct InUse {
    /// Program paths or app ids actively capturing the microphone (pure music players excluded).
    pub microphone: Vec<String>,
    /// Program paths or app ids actively using the camera (verified running).
    pub camera: Vec<String>,
    /// Program paths or app ids actively capturing/recording the screen (verified running).
    pub screen: Vec<String>,
    /// Structured live activities (calls/parties and screen recordings), highest priority first.
    pub activities: Vec<Activity>,
}

const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

const MUSIC_PLAYERS: &[&str] = &[
    "spotify",
    "applemusic",
    "itunes",
    "sona",
    "vlc",
    "foobar2000",
    "musicbee",
    "tidal",
    "amazon music",
    "youtubemusic",
    "zunemusic",
    "mediaplayer",
    "audacious",
    "aimp",
    "winamp",
    "cider",
    "deezer",
    "qobuz",
    "soundcloud",
    "plexamp",
    "wmplayer",
    "groove",
];

const BROWSERS: &[&str] = &["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "arc.exe", "zen.exe"];

struct CallRule {
    needles: &'static [&'static str],
    name: &'static str,
    kind: ActivityKind,
    priority: u8,
}

const CALL_RULES: &[CallRule] = &[
    CallRule {
        needles: &["xboxgamingoverlay", "gamebarftserver", "gamebar.exe", "xboxpartychat", "xboxpcapp", "microsoft.gamingapp", "xboxapp", "xboxlive"],
        name: "Xbox Party",
        kind: ActivityKind::Party,
        priority: 100,
    },
    CallRule {
        needles: &["yapfast"],
        name: "Yapfast",
        kind: ActivityKind::VoiceCall,
        priority: 96,
    },
    CallRule {
        needles: &[
            "discord.exe",
            "discordptb",
            "discordcanary",
            "discorddevelopment",
            "\\discord\\",
            "vesktop",
            "equibop",
            "armcord",
            "legcord",
            "dorion",
            "ripcord",
            "dissent",
            "abaddon",
            "vencord",
            "webcord",
        ],
        name: "Discord",
        kind: ActivityKind::VoiceCall,
        priority: 96,
    },
    CallRule {
        needles: &["ms-teams", "msteams", "teams.exe"],
        name: "Microsoft Teams",
        kind: ActivityKind::VoiceCall,
        priority: 94,
    },
    CallRule {
        needles: &["zoom.exe", "cpthost"],
        name: "Zoom",
        kind: ActivityKind::VoiceCall,
        priority: 94,
    },
    CallRule {
        needles: &["slack.exe"],
        name: "Slack Huddle",
        kind: ActivityKind::VoiceCall,
        priority: 90,
    },
    CallRule {
        needles: &["whatsapp"],
        name: "WhatsApp",
        kind: ActivityKind::VoiceCall,
        priority: 90,
    },
    CallRule {
        needles: &["telegram", "unigram"],
        name: "Telegram",
        kind: ActivityKind::VoiceCall,
        priority: 88,
    },
    CallRule {
        needles: &["skype"],
        name: "Skype",
        kind: ActivityKind::VoiceCall,
        priority: 88,
    },
    CallRule {
        needles: &["steam.exe", "steamwebhelper"],
        name: "Steam Voice",
        kind: ActivityKind::Party,
        priority: 86,
    },
    CallRule {
        needles: &["messenger", "facebook.messenger"],
        name: "Messenger",
        kind: ActivityKind::VoiceCall,
        priority: 84,
    },
    CallRule {
        needles: &["teamspeak", "ts3client", "mumble", "guilded", "revolt", "signal", "viber", "webex", "facetime", "element"],
        name: "Voice Call",
        kind: ActivityKind::VoiceCall,
        priority: 82,
    },
    CallRule {
        needles: &["riotclient", "valorant", "leagueclient", "battle.net", "epicgameslauncher", "fortnite"],
        name: "Party Chat",
        kind: ActivityKind::Party,
        priority: 76,
    },
];

/// Virtual audio routers, mixers, voice changers, noise suppressors, voice-to-text dictation tools,
/// DAWs, and audio utilities that continuously hold an active microphone stream and must NEVER be
/// classified as an active voice/video call!
const NON_CALL_AUDIO_APPS: &[&str] = &[
    "voicemeeter",
    "voicemod",
    "voxmix",
    "coda",
    "vbcable",
    "vb-cable",
    "vbaudio",
    "steelseries",
    "sonar",
    "nvidiabroadcast",
    "nvidia broadcast",
    "krisp",
    "wavelink",
    "wave link",
    "elgato",
    "obs64",
    "obs32",
    "streamlabs",
    "audacity",
    "reaper",
    "ableton",
    "fl64",
    "fl.exe",
    "adobe audition",
    "audition.exe",
    "eartrumpet",
    "fxsound",
    "equalizerapo",
    "peace",
    "nahimic",
    "realtek",
    "dolby",
    "razer",
    "logi",
    "ghub",
    "lghub",
    "icue",
    "armourycrate",
    "soundpad",
    "clownfish",
    "virtualaudio",
    "virtual audio",
    "wispr",
    "superwhisper",
    "talon",
    "voiceaccess",
    "dictation",
    "speechruntime",
    "sapisvr",
    "copilot",
    "cortana",
    "alexa",
];

pub fn is_non_call_audio_app(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    let stem = crate::apps::exe_stem(&low);
    if matches!(stem.as_str(), "gg" | "fl" | "fl64" | "coda" | "voxmix") {
        return true;
    }
    NON_CALL_AUDIO_APPS.iter().any(|k| low.contains(k))
}

struct RecorderRule {
    needles: &'static [&'static str],
    name: &'static str,
    priority: u8,
}

const RECORDER_RULES: &[RecorderRule] = &[
    RecorderRule { needles: &["screensketch", "snippingtool"], name: "Snipping Tool", priority: 95 },
    RecorderRule { needles: &["obs64", "obs32", "obs-ffmpeg-mux"], name: "OBS Studio", priority: 95 },
    RecorderRule { needles: &["streamlabs"], name: "Streamlabs", priority: 92 },
    RecorderRule { needles: &["xboxgamingoverlay", "gamebarftserver", "gamebar.exe"], name: "Xbox Game Bar", priority: 92 },
    RecorderRule { needles: &["nvidia overlay", "nvidia share", "nvcontainer", "shadowplay"], name: "NVIDIA Overlay", priority: 90 },
    RecorderRule { needles: &["sharex"], name: "ShareX", priority: 90 },
    RecorderRule { needles: &["bandicam", "bdcam"], name: "Bandicam", priority: 90 },
    RecorderRule { needles: &["medal", "medalencoder"], name: "Medal", priority: 88 },
    RecorderRule { needles: &["camtasia", "camrecorder"], name: "Camtasia", priority: 88 },
    RecorderRule { needles: &["loom"], name: "Loom", priority: 88 },
    RecorderRule { needles: &["action.exe", "action_x64"], name: "Action!", priority: 86 },
    RecorderRule { needles: &["fraps", "dxtory"], name: "Screen Recorder", priority: 84 },
];

fn is_self(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    low.ends_with("\\lumo.exe") || low == "lumo.exe" || low.ends_with("\\smooth.exe") || low == "smooth.exe"
}

fn is_music_player(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    MUSIC_PLAYERS.iter().any(|m| low.contains(m))
}

fn is_system_noise(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    if low.contains("xbox") || low.contains("gamebar") || low.contains("screensketch") || low.contains("snippingtool") {
        return false;
    }
    low.contains("\\windows\\system32\\")
        || low.contains("\\windows\\explorer.exe")
        || low.contains("startmenuexperiencehost")
        || low.contains("shellexperiencehost")
        || low.contains("searchhost")
        || low.contains("lockapp")
}

fn is_idle_studio_recorder(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    ["obs64.exe", "obs32.exe", "streamlabs obs.exe", "streamlabs desktop.exe"]
        .iter()
        .any(|r| low.ends_with(r))
}

fn is_browser(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    BROWSERS.iter().any(|b| low.ends_with(b))
}

fn pretty_name(exe: &str, aumid: &str, display_name: &str) -> String {
    let dn = display_name.trim();
    if !dn.is_empty() && !dn.starts_with('@') && !dn.starts_with("ms-resource:") {
        return dn.to_string();
    }
    if !aumid.is_empty() {
        let sender = crate::apps::sender_name(aumid);
        if !sender.is_empty() {
            return sender;
        }
    }
    if !exe.is_empty() {
        let desc = crate::wins::describe(exe);
        if !desc.is_empty() {
            return desc;
        }
        return file_stem(exe);
    }
    "App".into()
}

fn browser_call_name(titles: &[String]) -> Option<&'static str> {
    for title in titles {
        let low = title.to_ascii_lowercase();
        if low.contains("meet -") || low.contains("google meet") {
            return Some("Google Meet");
        }
        if low.contains("discord") {
            return Some("Discord");
        }
        if low.contains("xbox") && low.contains("party") {
            return Some("Xbox Party");
        }
        if low.contains("microsoft teams") || low.contains("teams") {
            return Some("Microsoft Teams");
        }
        if low.contains("zoom") {
            return Some("Zoom");
        }
        if low.contains("huddle") || low.contains("slack") {
            return Some("Slack Huddle");
        }
        if low.contains("whatsapp") {
            return Some("WhatsApp");
        }
    }
    None
}

fn children(path: &str) -> Vec<String> {
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_READ, &mut k).is_err() {
            return vec![];
        }
        let mut out = vec![];
        for i in 0.. {
            let (mut b, mut n) = ([0u16; 256], 256u32);
            if RegEnumKeyExW(k, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        let _ = RegCloseKey(k);
        out
    }
}

/// Returns Windows startup time as a file time.
fn boot() -> u64 {
    let now = unsafe { GetSystemTimeAsFileTime() };
    ((now.dwHighDateTime as u64) << 32 | now.dwLowDateTime as u64).saturating_sub(unsafe { GetTickCount64() } * 10_000)
}

/// If a computer goes down while a program is watching, the end is never written.
fn open(start: Option<u64>, stop: Option<u64>, boot: u64) -> bool {
    start.is_some_and(|v| v > boot) && stop == Some(0)
}

fn consent_entries(what: &str) -> Vec<String> {
    let boot = boot();
    let base = format!("{STORE}\\{what}");
    let active = |p: &str| {
        let q = |n: &str| crate::util::reg_bytes(HKEY_CURRENT_USER, p, n).filter(|b| b.len() == 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
        open(q("LastUsedTimeStart"), q("LastUsedTimeStop"), boot)
    };
    let mut out: Vec<String> = children(&base).into_iter().filter(|c| c != "NonPackaged" && active(&format!("{base}\\{c}"))).collect();
    let desktop = format!("{base}\\NonPackaged");
    out.extend(children(&desktop).into_iter().filter(|c| active(&format!("{desktop}\\{c}"))).map(|c| c.replace('#', "\\")));
    out
}

#[derive(Clone, Debug)]
struct RunningProc {
    pid: u32,
    exe: String,
    aumid: String,
}

fn snapshot_running() -> Vec<RunningProc> {
    let mut out = Vec::new();
    let self_pid = unsafe { GetCurrentProcessId() };
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut entry).is_ok();
        while more {
            let pid = entry.th32ProcessID;
            if pid > 4 && pid != self_pid {
                if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let mut buf = [0u16; 1024];
                    let mut n = buf.len() as u32;
                    let exe = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
                        .map(|_| String::from_utf16_lossy(&buf[..n as usize]))
                        .unwrap_or_default();
                    let mut abuf = [0u16; 256];
                    let mut an = abuf.len() as u32;
                    let aumid = if GetApplicationUserModelId(p, &mut an, Some(PWSTR(abuf.as_mut_ptr()))).is_ok() {
                        crate::util::text(&abuf)
                    } else {
                        String::new()
                    };
                    let _ = CloseHandle(p);
                    if !exe.is_empty() || !aumid.is_empty() {
                        out.push(RunningProc { pid, exe, aumid });
                    }
                }
            }
            more = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

fn find_running<'a>(entry: &str, procs: &'a [RunningProc]) -> Option<&'a RunningProc> {
    let low = entry.to_ascii_lowercase();
    let pkg_prefix = low.split('!').next().unwrap_or(&low);
    procs.iter().find(|p| {
        (!p.exe.is_empty() && p.exe.eq_ignore_ascii_case(entry))
            || (!p.aumid.is_empty() && p.aumid.to_ascii_lowercase().starts_with(pkg_prefix))
            || (pkg_prefix.contains('_') && !p.exe.is_empty() && p.exe.to_ascii_lowercase().contains(pkg_prefix.split('_').next().unwrap_or("")))
    })
}

fn visible_titles_for_exe(exe: &str) -> Vec<String> {
    if exe.is_empty() {
        return vec![];
    }
    let lister = crate::wins::Lister::default();
    lister
        .list()
        .into_iter()
        .filter(|w| w.exe.eq_ignore_ascii_case(exe) && !w.title.is_empty())
        .map(|w| w.title)
        .collect()
}

/// Check if Xbox Game Bar's `"Capture Status"` recording widget is currently visible.
fn gamebar_recording_window_open() -> bool {
    unsafe extern "system" fn check(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            if !IsWindowVisible(h).as_bool() {
                return true.into();
            }
            let mut b = [0u16; 128];
            let n = GetWindowTextW(h, &mut b);
            if n > 0 {
                let t = String::from_utf16_lossy(&b[..n as usize]).to_ascii_lowercase();
                if t == "capture status" || t.contains("game bar capture") {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(h, Some(&mut pid));
                    if process_path(pid).is_some_and(|p| p.to_ascii_lowercase().contains("gamebar")) {
                        *(l.0 as *mut bool) = true;
                        return false.into();
                    }
                }
            }
            true.into()
        }
    }
    let mut found = false;
    unsafe {
        let _ = EnumWindows(Some(check), LPARAM(&mut found as *mut bool as isize));
    }
    found
}

fn best_xbox_icon_key(fallback: &str) -> String {
    const XBOX_APP: &str = "Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.App";
    const GAME_BAR: &str = "Microsoft.XboxGamingOverlay_8wekyb3d8bbwe!App";
    if crate::apps::package_root(XBOX_APP).is_some() {
        XBOX_APP.into()
    } else if crate::apps::package_root(GAME_BAR).is_some() {
        GAME_BAR.into()
    } else {
        fallback.into()
    }
}

/// Pure classifier turning verified WASAPI captures, active camera/screen-capture entries, and
/// active encoder processes into a clean, deduplicated `InUse` snapshot.
fn classify(
    captures: &[CaptureSession],
    cam_entries: &[String],
    screen_entries: &[String],
    running_encoders: &[(&str, &str, u32)],
    active_render_stems: &HashSet<String>,
    browser_titles: &dyn Fn(&str) -> Vec<String>,
    xbox_icon: &dyn Fn(&str) -> String,
) -> InUse {
    let cam_lower: Vec<String> = cam_entries.iter().map(|s| s.to_ascii_lowercase()).collect();
    let scr_lower: Vec<String> = screen_entries.iter().map(|s| s.to_ascii_lowercase()).collect();
    let has_match = |list: &[String], exe: &str, aumid: &str| {
        let exe_low = exe.to_ascii_lowercase();
        let fam = aumid.split('!').next().unwrap_or("").to_ascii_lowercase();
        list.iter().any(|x| (!exe_low.is_empty() && *x == exe_low) || (!fam.is_empty() && x.starts_with(&fam)))
    };

    let mut ranked: Vec<(u8, Activity)> = Vec::new();
    let mut mic_paths: Vec<String> = Vec::new();

    // 1. Authoritative WASAPI capture sessions -> ONLY verified Calls, Parties & Recorders.
    for cap in captures {
        let hay = format!("{} {} {} {}", cap.exe, cap.aumid, cap.display_name, cap.session_id).to_ascii_lowercase();
        if is_self(&cap.exe)
            || is_music_player(&hay)
            || is_non_call_audio_app(&hay)
            || (is_system_noise(&cap.exe) && !hay.contains("xbox") && !hay.contains("party"))
        {
            continue;
        }
        // OBS / Streamlabs keep mic capture open while sitting idle; only treat them as Recording
        // when actually encoding/capturing screen (handled below).
        if is_idle_studio_recorder(&cap.exe) {
            continue;
        }
        let key_raw = if !cap.aumid.is_empty() { cap.aumid.clone() } else { cap.exe.clone() };
        if !key_raw.is_empty() && !mic_paths.iter().any(|m| m.eq_ignore_ascii_case(&key_raw)) {
            mic_paths.push(key_raw.clone());
        }
        let camera = has_match(&cam_lower, &cap.exe, &cap.aumid);
        let screen = has_match(&scr_lower, &cap.exe, &cap.aumid);

        if let Some(rule) = CALL_RULES.iter().find(|r| r.needles.iter().any(|n| hay.contains(n))) {
            let kind = if camera && rule.kind == ActivityKind::VoiceCall { ActivityKind::VideoCall } else { rule.kind };
            let icon_key = if rule.name == "Xbox Party" {
                xbox_icon(&key_raw)
            } else {
                key_raw.clone()
            };
            // Normalize dedup key by rule + normalized executable stem so multi-PID apps (e.g.
            // Discord's voice subprocess vs main renderer) never duplicate or overwrite each other.
            let norm_key = if !cap.aumid.is_empty() {
                cap.aumid.to_ascii_lowercase()
            } else if !cap.exe.is_empty() {
                format!("call:{}", crate::apps::exe_stem(&cap.exe))
            } else {
                key_raw.to_ascii_lowercase()
            };
            ranked.push((
                rule.priority + camera as u8,
                Activity {
                    key: norm_key,
                    icon_key,
                    pid: cap.pid,
                    exe: cap.exe.clone(),
                    aumid: cap.aumid.clone(),
                    name: rule.name.into(),
                    kind,
                    camera,
                    screen,
                },
            ));
            continue;
        }

        // Dedicated screen recorder using mic (e.g. Snipping Tool / ShareX / Bandicam recording with mic).
        if let Some(rec) = RECORDER_RULES.iter().find(|r| r.needles.iter().any(|n| hay.contains(n))) {
            ranked.push((
                rec.priority,
                Activity {
                    key: format!("rec:{}", key_raw.to_ascii_lowercase()),
                    icon_key: key_raw,
                    pid: cap.pid,
                    exe: cap.exe.clone(),
                    aumid: cap.aumid.clone(),
                    name: rec.name.into(),
                    kind: ActivityKind::Recording,
                    camera,
                    screen: true,
                },
            ));
            continue;
        }

        // Browser calls: classify as a call when (a) a visible browser tab explicitly indicates
        // a call/meeting/huddle (Meet, Zoom, Teams, Discord, Slack Huddle, WhatsApp, Xbox Party),
        // (b) the browser is using BOTH mic AND camera, OR (c) the browser has bidirectional voice
        // audio (both active `eCapture` mic AND active `eRender` playback — covers background tabs!).
        if is_browser(&cap.exe) {
            let titles = browser_titles(&cap.exe);
            let detected = browser_call_name(&titles);
            let stem = crate::apps::exe_stem(&cap.exe);
            let bidirectional = !stem.is_empty() && active_render_stems.contains(&stem);
            if detected.is_none() && !camera && !bidirectional {
                continue;
            }
            let name = detected.unwrap_or("Browser Call");
            let kind = if name == "Xbox Party" {
                ActivityKind::Party
            } else if camera {
                ActivityKind::VideoCall
            } else {
                ActivityKind::VoiceCall
            };
            ranked.push((
                if detected.is_some() { 92 } else { 78 } + camera as u8,
                Activity {
                    key: format!("browser:{stem}"),
                    icon_key: key_raw,
                    pid: cap.pid,
                    exe: cap.exe.clone(),
                    aumid: cap.aumid.clone(),
                    name: name.into(),
                    kind,
                    camera,
                    screen,
                },
            ));
            continue;
        }

        // Unrecognized desktop apps holding mic alone (e.g. custom mixers, dictation tools, audio
        // monitors) are NOT calls unless they ALSO have an active camera stream (video call).
        if camera {
            let name = pretty_name(&cap.exe, &cap.aumid, &cap.display_name);
            ranked.push((
                60,
                Activity {
                    key: key_raw.to_ascii_lowercase(),
                    icon_key: key_raw,
                    pid: cap.pid,
                    exe: cap.exe.clone(),
                    aumid: cap.aumid.clone(),
                    name,
                    kind: ActivityKind::VideoCall,
                    camera: true,
                    screen,
                },
            ));
        }
    }

    // 2. Active screen recordings from Windows Graphics Capture ConsentStore.
    let mut clean_screen: Vec<String> = Vec::new();
    for entry in screen_entries {
        if entry.is_empty() || is_self(entry) || is_system_noise(entry) {
            continue;
        }
        clean_screen.push(entry.clone());
        let low = entry.to_ascii_lowercase();
        let fam = low.split('!').next().unwrap_or(&low);
        // If this app is already represented as an active Call (e.g. Discord screen share while in voice),
        // keep it as a Call with `screen = true` instead of duplicating it.
        if ranked.iter().any(|(_, a)| a.is_call() && (a.exe.eq_ignore_ascii_case(entry) || (!a.aumid.is_empty() && a.aumid.to_ascii_lowercase().starts_with(fam)))) {
            continue;
        }
        let rec_key = format!("rec:{low}");
        if ranked.iter().any(|(_, a)| a.key == rec_key) {
            continue;
        }
        let name = RECORDER_RULES
            .iter()
            .find(|r| r.needles.iter().any(|n| low.contains(n)))
            .map(|r| r.name.to_string())
            .unwrap_or_else(|| {
                if entry.contains(":\\") {
                    pretty_name(entry, "", "")
                } else {
                    pretty_name("", entry, "")
                }
            });
        let icon_key = if low.contains("xboxgamingoverlay") {
            xbox_icon(entry)
        } else {
            entry.clone()
        };
        let is_path = entry.contains(":\\");
        ranked.push((
            90,
            Activity {
                key: rec_key,
                icon_key,
                pid: 0,
                exe: if is_path { entry.clone() } else { String::new() },
                aumid: if is_path { String::new() } else { entry.clone() },
                name,
                kind: ActivityKind::Recording,
                camera: false,
                screen: true,
            },
        ));
    }

    // 3. Active encoder helpers (e.g. `obs-ffmpeg-mux.exe`, `MedalEncoder.exe`, Game Bar Capture Status).
    for (name, icon_key, pid) in running_encoders {
        let rec_key = format!("rec:{}", icon_key.to_ascii_lowercase());
        if ranked.iter().any(|(_, a)| a.is_recording() && (a.name.eq_ignore_ascii_case(name) || a.key == rec_key)) {
            continue;
        }
        let is_path = icon_key.contains(":\\");
        ranked.push((
            92,
            Activity {
                key: rec_key,
                icon_key: (*icon_key).to_string(),
                pid: *pid,
                exe: if is_path { (*icon_key).to_string() } else { String::new() },
                aumid: if is_path { String::new() } else { (*icon_key).to_string() },
                name: (*name).to_string(),
                kind: ActivityKind::Recording,
                camera: false,
                screen: true,
            },
        ));
    }

    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.name.cmp(&b.1.name)));
    let mut seen_keys = HashSet::new();
    let activities: Vec<Activity> = ranked.into_iter().map(|(_, a)| a).filter(|a| seen_keys.insert(a.key.clone())).collect();

    let camera: Vec<String> = cam_entries.iter().filter(|c| !is_self(c) && !is_system_noise(c)).cloned().collect();
    InUse { microphone: mic_paths, camera, screen: clean_screen, activities }
}

fn is_xbox_party_capture(cap: &CaptureSession) -> bool {
    let exe_low = cap.exe.to_ascii_lowercase();
    let aumid_low = cap.aumid.to_ascii_lowercase();
    let sid_low = cap.session_id.to_ascii_lowercase();
    exe_low.ends_with("\\xboxpartychathost.exe")
        || exe_low.ends_with("\\xboxgamebarwidgets.exe")
        || exe_low.ends_with("\\gamebar.exe")
        || exe_low.ends_with("\\gamebarftserver.exe")
        || aumid_low.contains("xboxgamingoverlay")
        || sid_low.contains("xboxpartychat")
}

fn consent_stopped(start: Option<u64>, stop: Option<u64>, boot: u64) -> bool {
    match (start, stop) {
        (Some(s), Some(e)) => s > boot && e > 0 && e >= s,
        _ => false,
    }
}

/// True when Windows `ConsentStore\microphone` has explicitly recorded a stop timestamp
/// (`LastUsedTimeStop >= LastUsedTimeStart > 0`) for Xbox/Game Bar mic usage AND no Xbox/Game Bar
/// consent entry is still open (`LastUsedTimeStop == 0`). Catches stale WASAPI handles immediately
/// when leaving an Xbox Party in Game Bar.
fn xbox_mic_consent_explicitly_stopped() -> bool {
    let boot = boot();
    let base = format!("{STORE}\\microphone");
    let read_pair = |p: &str| {
        let q = |n: &str| crate::util::reg_bytes(HKEY_CURRENT_USER, p, n).filter(|b| b.len() == 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()));
        (q("LastUsedTimeStart"), q("LastUsedTimeStop"))
    };
    let is_xbox_key = |name: &str| {
        let low = name.to_ascii_lowercase();
        low.contains("xboxgamingoverlay") || low.contains("xboxpartychat") || low.contains("gamebar") || low.contains("microsoft.gamingapp")
    };
    let mut saw_stopped = false;
    for c in children(&base) {
        if c == "NonPackaged" || !is_xbox_key(&c) {
            continue;
        }
        let (st, sp) = read_pair(&format!("{base}\\{c}"));
        if open(st, sp, boot) {
            return false;
        }
        if consent_stopped(st, sp, boot) {
            saw_stopped = true;
        }
    }
    let desktop = format!("{base}\\NonPackaged");
    for c in children(&desktop) {
        if !is_xbox_key(&c) {
            continue;
        }
        let (st, sp) = read_pair(&format!("{desktop}\\{c}"));
        if open(st, sp, boot) {
            return false;
        }
        if consent_stopped(st, sp, boot) {
            saw_stopped = true;
        }
    }
    saw_stopped
}

/// Whether an Xbox Party capture session is still genuinely in a live party.
/// On Windows 11, `XboxPartyChatHost.exe` stays resident after leaving a party and can hold a stale
/// `eCapture` session while either (a) its `eRender` voice playback graph has stopped OR (b) Windows
/// `ConsentStore\microphone` has explicitly recorded `LastUsedTimeStop >= LastUsedTimeStart`.
fn xbox_party_capture_live(cap: &CaptureSession, active_render_pids: &HashSet<u32>, party_host_render: bool, consent_stopped_flag: bool) -> bool {
    if !is_xbox_party_capture(cap) {
        return true;
    }
    if consent_stopped_flag {
        return false;
    }
    party_host_render || (cap.pid != 0 && active_render_pids.contains(&cap.pid))
}

fn is_xbox_party_activity(a: &Activity) -> bool {
    let exe_low = a.exe.to_ascii_lowercase();
    let key_low = a.key.to_ascii_lowercase();
    let aumid_low = a.aumid.to_ascii_lowercase();
    exe_low.ends_with("\\xboxpartychathost.exe")
        || exe_low.ends_with("\\xboxgamebarwidgets.exe")
        || exe_low.ends_with("\\gamebar.exe")
        || exe_low.ends_with("\\gamebarftserver.exe")
        || aumid_low.contains("xboxgamingoverlay")
        || (a.kind == ActivityKind::Party && (key_low.contains("xbox") || aumid_low.contains("gamingapp")))
}

fn collect(ears: &mut Option<Ears>) -> InUse {
    let mut captures = ears.as_mut().map(|e| e.active_captures()).unwrap_or_default();

    let raw_cam = consent_entries("webcam");
    let mut raw_screen = consent_entries("graphicsCaptureWithoutBorder");
    for s in consent_entries("graphicsCaptureProgrammatic") {
        if !raw_screen.iter().any(|e| e.eq_ignore_ascii_case(&s)) {
            raw_screen.push(s);
        }
    }
    // Always check `ConsentStore\microphone` too: apps like Discord that capture via a virtual
    // mixer device or multi-process Electron voice helper still appear in ConsentStore even when
    // WASAPI reports another endpoint or an inactive state.
    let raw_mic_consent = consent_entries("microphone");

    // Only take a lightweight process snapshot when ConsentStore has candidates or an active recorder
    // (like OBS / ShareX) is capturing audio, keeping idle overhead at zero.
    let need_procs = !raw_cam.is_empty()
        || !raw_screen.is_empty()
        || !raw_mic_consent.is_empty()
        || captures.iter().any(|c| is_idle_studio_recorder(&c.exe) || c.exe.to_ascii_lowercase().contains("sharex"));
    let procs = if need_procs { snapshot_running() } else { vec![] };

    // Enrich captures from `ConsentStore\microphone` for verified running known call apps (e.g.
    // multi-PID Discord, Teams, Zoom, Xbox Party) whose capture session is routed through a virtual
    // audio device or helper PID. Non-call audio apps are never injected.
    if !raw_mic_consent.is_empty() {
        for entry in &raw_mic_consent {
            if is_non_call_audio_app(entry) {
                continue;
            }
            let entry_low = entry.to_ascii_lowercase();
            let is_known_call = CALL_RULES.iter().any(|r| r.needles.iter().any(|n| entry_low.contains(n)));
            if !is_known_call && captures.is_empty() {
                continue;
            }
            if let Some(p) = find_running(entry, &procs) {
                let p_stem = crate::apps::exe_stem(&p.exe);
                let already = captures.iter().any(|c| {
                    c.pid == p.pid
                        || (!p.exe.is_empty() && c.exe.eq_ignore_ascii_case(&p.exe))
                        || (!p_stem.is_empty() && crate::apps::exe_stem(&c.exe) == p_stem)
                });
                if !already {
                    captures.push(CaptureSession {
                        pid: p.pid,
                        exe: p.exe.clone(),
                        aumid: if p.aumid.is_empty() && !entry.contains(":\\") { entry.clone() } else { p.aumid.clone() },
                        display_name: String::new(),
                        session_id: String::new(),
                    });
                }
            }
        }
    }

    // For Xbox Party / Game Bar captures, cross-check against BOTH active party-host `eRender`
    // sessions AND Windows `ConsentStore\microphone` stop timestamps so leaving an Xbox party drops
    // the live notification immediately (and unrelated Xbox App audio cannot keep it stuck).
    if captures.iter().any(is_xbox_party_capture) {
        let watch_pids: Vec<u32> = captures.iter().map(|c| c.pid).filter(|&p| p != 0).collect();
        let mic_stopped = xbox_mic_consent_explicitly_stopped();
        if let Some(e) = ears.as_mut() {
            let (render_pids, party_host_render) = e.active_renders(&watch_pids);
            captures.retain(|c| xbox_party_capture_live(c, &render_pids, party_host_render, mic_stopped));
        } else if mic_stopped {
            captures.retain(|c| !is_xbox_party_capture(c));
        }
    }

    // Filter camera and screen ConsentStore entries strictly against live processes (never stuck!).
    let cam_verified: Vec<String> = raw_cam
        .into_iter()
        .filter(|e| find_running(e, &procs).is_some())
        .collect();
    let mut screen_verified: Vec<String> = Vec::new();
    let mut screen_pids: Vec<(String, u32, String)> = Vec::new();
    for entry in raw_screen {
        if let Some(p) = find_running(&entry, &procs) {
            let best = if !p.aumid.is_empty() { p.aumid.clone() } else if !p.exe.is_empty() { p.exe.clone() } else { entry.clone() };
            if !screen_verified.iter().any(|s| s.eq_ignore_ascii_case(&best)) {
                screen_verified.push(best.clone());
                screen_pids.push((best, p.pid, p.exe.clone()));
            }
        }
    }

    // Active encoder helpers (OBS `obs-ffmpeg-mux.exe`, Medal `MedalEncoder.exe`, Game Bar Capture Status).
    let mut encoders_owned: Vec<(&'static str, String, u32)> = Vec::new();
    if let Some(mux) = procs.iter().find(|p| p.exe.to_ascii_lowercase().ends_with("\\obs-ffmpeg-mux.exe")) {
        let obs_exe = procs
            .iter()
            .find(|p| {
                let l = p.exe.to_ascii_lowercase();
                l.ends_with("\\obs64.exe") || l.ends_with("\\obs32.exe")
            })
            .map(|p| (p.exe.clone(), p.pid))
            .unwrap_or_else(|| (mux.exe.clone(), mux.pid));
        encoders_owned.push(("OBS Studio", obs_exe.0, obs_exe.1));
    }
    if let Some(m) = procs.iter().find(|p| p.exe.to_ascii_lowercase().ends_with("\\medalencoder.exe")) {
        encoders_owned.push(("Medal", m.exe.clone(), m.pid));
    }
    if gamebar_recording_window_open() {
        encoders_owned.push(("Xbox Game Bar", best_xbox_icon_key("Microsoft.XboxGamingOverlay_8wekyb3d8bbwe!App"), 0));
    }
    let encoder_refs: Vec<(&str, &str, u32)> = encoders_owned.iter().map(|(n, k, pid)| (*n, k.as_str(), *pid)).collect();

    let active_render_stems = if captures.iter().any(|c| is_browser(&c.exe)) {
        ears.as_mut().map(|e| e.active_render_stems()).unwrap_or_default()
    } else {
        HashSet::new()
    };

    let mut out = classify(&captures, &cam_verified, &screen_verified, &encoder_refs, &active_render_stems, &visible_titles_for_exe, &best_xbox_icon_key);
    // Attach verified PIDs/exes to screen-recording activities so Open / Stop work accurately.
    for a in &mut out.activities {
        if a.is_recording() && a.pid == 0 {
            if let Some((_, pid, exe)) = screen_pids.iter().find(|(best, _, _)| best.eq_ignore_ascii_case(&a.icon_key) || (!a.aumid.is_empty() && best.eq_ignore_ascii_case(&a.aumid))) {
                a.pid = *pid;
                if a.exe.is_empty() {
                    a.exe = exe.clone();
                }
            }
        }
    }
    out
}

/// Reports live activity changes immediately; sleeps with zero CPU while idle, and runs a
/// zero-allocation liveness check while a live activity is active so nothing ever gets stuck
/// and WASAPI COM proxies are never churned on a timer.
pub fn watch(post: Post<InUse>) {
    crate::util::thread("privacy", move || unsafe {
        let mut k = HKEY::default();
        let has_reg = RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(STORE), None, KEY_NOTIFY | KEY_READ, &mut k).is_ok();
        let Ok(mic) = CreateEventW(None, false, false, None) else { return };
        let reg_ev = if has_reg { CreateEventW(None, false, false, None).ok() } else { None };
        let mut ears = Ears::new(move || drop(SetEvent(mic))).ok();
        let mut last = InUse::default();
        let mut rearm_reg = true;
        let mut need_collect = true;
        loop {
            if rearm_reg {
                if let Some(ev) = reg_ev {
                    let _ = RegNotifyChangeKeyValue(k, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, Some(ev), true);
                }
            }
            if need_collect {
                let now = collect(&mut ears);
                if now != last {
                    last = now.clone();
                    post(now);
                }
            }
            let active = !last.activities.is_empty() || !last.microphone.is_empty() || !last.camera.is_empty() || !last.screen.is_empty();
            let needs_poll = last.activities.iter().any(|a| is_xbox_party_activity(a) || a.is_recording())
                || !last.camera.is_empty()
                || !last.screen.is_empty();
            // Zero polling when idle; 1.5s watchdog for Xbox Party / recordings; 2.5s zero-COM
            // liveness check for normal calls (WASAPI callbacks already wake immediately on change).
            let timeout = if needs_poll {
                1500
            } else if active {
                2500
            } else {
                INFINITE
            };
            let woke = match reg_ev {
                Some(ev) => WaitForMultipleObjects(&[ev, mic], false, timeout),
                None => WaitForSingleObject(mic, timeout),
            };
            if woke == WAIT_FAILED {
                break;
            }
            rearm_reg = reg_ev.is_some() && woke == WAIT_OBJECT_0;
            if woke == WAIT_TIMEOUT && !needs_poll {
                let pids: Vec<u32> = last.activities.iter().map(|a| a.pid).filter(|&p| p != 0).collect();
                if !pids.is_empty() && ears.as_ref().is_some_and(|e| e.held_captures_still_live(&pids)) {
                    need_collect = false;
                    continue;
                }
            }
            need_collect = true;
        }
        if let Some(ev) = reg_ev {
            let _ = CloseHandle(ev);
        }
        let _ = CloseHandle(mic);
        if has_reg {
            let _ = RegCloseKey(k);
        }
    });
}

// ---------------------------------------------------------------------------
// Live Activity Actions: Open, Hang up / Leave, Stop Recording.
// ---------------------------------------------------------------------------

fn send_chord(keys: &[VIRTUAL_KEY]) {
    let mut inputs = Vec::with_capacity(keys.len() * 2);
    for &vk in keys {
        inputs.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, ..Default::default() } } });
    }
    for &vk in keys.iter().rev() {
        inputs.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: KEYEVENTF_KEYUP, ..Default::default() } } });
    }
    unsafe {
        let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
    }
}

fn app_windows(a: &Activity) -> Vec<crate::wins::Win> {
    let lister = crate::wins::Lister::default();
    let fam = a.aumid.split('!').next().unwrap_or("").to_ascii_lowercase();
    lister
        .list()
        .into_iter()
        .filter(|w| {
            (a.pid != 0 && w.pid == a.pid)
                || (!a.exe.is_empty() && w.exe.eq_ignore_ascii_case(&a.exe))
                || (!fam.is_empty() && fam.contains('_') && w.aumid.to_ascii_lowercase().starts_with(&fam))
        })
        .collect()
}

/// Bring the active call, party, or recording app to the foreground.
pub fn open_activity(a: &Activity) -> bool {
    let wins = app_windows(a);
    if let Some(w) = wins.first() {
        crate::wins::activate(w.hwnd);
        return true;
    }
    let low = format!("{} {} {}", a.key, a.exe, a.aumid).to_ascii_lowercase();
    if low.contains("xboxgamingoverlay") || low.contains("gamebar") {
        // Xbox Game Bar is toggled with Win+G.
        send_chord(&[VK_LWIN, VK_G]);
        return true;
    }
    if !a.icon_key.is_empty() {
        return crate::apps::launch(&a.icon_key, false);
    }
    false
}

/// Safely hang up / leave an active call or party without crashing unrelated desktop apps.
/// Returns `true` if a call/party window or dedicated party host was closed cleanly.
pub fn hang_up(a: &Activity) -> bool {
    if a.is_recording() {
        return stop_recording(a);
    }

    // 1. Dedicated Xbox Party / Game Bar voice host: leave the party DIRECTLY without opening
    //    the Xbox App by terminating the headless `XboxPartyChatHost.exe` / party voice host
    //    worker process (keeping Game Bar itself alive whenever possible).
    if is_xbox_party_activity(a) {
        let procs = snapshot_running();
        let mut ended = false;
        for p in procs.iter().filter(|p| {
            let low = p.exe.to_ascii_lowercase();
            low.ends_with("\\xboxpartychathost.exe") || low.contains("partychathost") || low.contains("xboxpartychat")
        }) {
            ended |= crate::wins::end_task(p.pid);
        }
        if !ended && a.pid != 0 && process_alive(a.pid) {
            let exe_low = process_path(a.pid).unwrap_or_default().to_ascii_lowercase();
            if exe_low.ends_with("\\xboxpartychathost.exe")
                || exe_low.contains("partychat")
                || exe_low.ends_with("\\xboxgamebarwidgets.exe")
                || exe_low.ends_with("\\gamebarftserver.exe")
                || exe_low.ends_with("\\gamebar.exe")
            {
                ended = crate::wins::end_task(a.pid);
            }
        }
        // Never fall through to `open_activity(a)` for Xbox Parties (do NOT launch Xbox App!).
        return ended || a.pid == 0;
    }

    let exe_low = a.exe.to_ascii_lowercase();

    // 2. Look for a dedicated call/meeting/huddle popup window belonging to the app and close ONLY that.
    let wins = app_windows(a);
    if let Some(call_win) = wins.iter().find(|w| {
        let t = w.title.to_ascii_lowercase();
        t.contains("zoom meeting") || t.contains("meeting") || t.contains("huddle") || t.contains("call") || t.contains("party")
    }) {
        // Never close a main browser window just because a tab title mentions "Meet" or "Call".
        if !is_browser(&call_win.exe) {
            crate::wins::close(call_win.hwnd);
            return true;
        }
    }
    // Zoom dedicated meeting host process (`cpthost.exe`) only exists during a meeting.
    if exe_low.ends_with("\\cpthost.exe") && a.pid != 0 {
        return crate::wins::end_task(a.pid);
    }

    // 3. Single-window apps (Discord main app, browser tab): never terminate the user's app!
    //    Bring it forward so the user can leave if desired (caller may also mute mic + deafen).
    open_activity(a);
    false
}

/// Safely stop an active screen recording without corrupting output video files.
pub fn stop_recording(a: &Activity) -> bool {
    let low = format!("{} {} {}", a.key, a.exe, a.aumid).to_ascii_lowercase();
    // Xbox Game Bar recording: official Windows Win+Alt+R hotkey cleanly saves and stops.
    if low.contains("xboxgamingoverlay") || low.contains("gamebar") {
        send_chord(&[VK_LWIN, VK_LMENU, VK_R]);
        return true;
    }
    // Snipping Tool recording: closing the recording toolbar stops and opens the saved clip.
    if low.contains("screensketch") || low.contains("snippingtool") {
        let wins = app_windows(a);
        if let Some(w) = wins.first() {
            crate::wins::close(w.hwnd);
            return true;
        }
    }
    // OBS / ShareX / Bandicam / NVIDIA / Loom: bring the recorder to front so video finalizes safely.
    open_activity(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(pid: u32, exe: &str, aumid: &str, display_name: &str) -> CaptureSession {
        CaptureSession {
            pid,
            exe: exe.into(),
            aumid: aumid.into(),
            display_name: display_name.into(),
            session_id: String::new(),
        }
    }

    #[test]
    fn what_was_open_before_the_start_is_not_in_use() {
        assert!(open(Some(200), Some(0), 100));
        assert!(!open(Some(200), Some(300), 100));
        assert!(!open(Some(50), Some(0), 100));
        assert!(!open(None, Some(0), 100));
    }

    #[test]
    fn detects_xbox_party_and_discord_and_clears_when_empty() {
        let empty = HashSet::new();
        let caps = vec![cap(
            42,
            r"C:\Program Files\WindowsApps\Microsoft.XboxGamingOverlay_7.0\GameBar.exe",
            "Microsoft.XboxGamingOverlay_8wekyb3d8bbwe!App",
            "Xbox Party Chat Host",
        )];
        let res = classify(&caps, &[], &[], &[], &empty, &|_| vec![], &|_| "Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.App".into());
        assert_eq!(res.activities.len(), 1);
        assert_eq!(res.activities[0].name, "Xbox Party");
        assert_eq!(res.activities[0].kind, ActivityKind::Party);
        assert_eq!(res.activities[0].icon_key, "Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.App");

        // When WASAPI capture ends, activities immediately clear (never stuck).
        let cleared = classify(&[], &[], &[], &[], &empty, &|_| vec![], &|s| s.into());
        assert!(cleared.activities.is_empty());
    }

    #[test]
    fn never_misclassifies_music_players_or_idle_obs_as_a_call() {
        let empty = HashSet::new();
        let caps = vec![
            cap(10, r"C:\Apps\Spotify\Spotify.exe", "", "Spotify"),
            cap(11, r"C:\Apps\AppleMusic\AppleMusic.exe", "", "Apple Music"),
            cap(12, r"C:\Apps\Sona\Sona.exe", "", "Sona"),
            cap(13, r"C:\Program Files\obs-studio\bin\64bit\obs64.exe", "", "OBS"),
            cap(14, r"C:\Users\Ada\smooth.exe", "", "Smooth"),
            cap(15, r"C:\Users\Ada\Documents\VoxMix\Release\VoxMix.App.exe", "", "VoxMix.App"),
            cap(17, r"C:\Program Files (x86)\VB\Voicemeeter\voicemeeter8x64.exe", "", "VoiceMeeter"),
            cap(18, r"C:\Program Files\Voicemod Desktop\VoicemodDesktop.exe", "", "Voicemod"),
            cap(19, r"C:\Users\Ada\Apps\Coda\Coda.exe", "", "Coda"),
            cap(20, r"C:\Program Files\NVIDIA Corporation\NVIDIA Broadcast\NVIDIA Broadcast.exe", "", "NVIDIA Broadcast"),
            cap(21, r"C:\Program Files\SomeRandomUtility\MicMonitor.exe", "", "MicMonitor"),
        ];
        let res = classify(&caps, &[], &[], &[], &empty, &|_| vec![], &|s| s.into());
        assert!(res.activities.is_empty(), "mixers, voice changers, music players, and unknown mic apps must never trigger calls: {:?}", res.activities);
    }

    #[test]
    fn detects_multi_pid_discord_and_yapfast_calls_while_excluding_voxmix() {
        let empty = HashSet::new();
        // 1. Standard multi-PID Discord call alongside VoxMix/Coda -> 1 Discord call, 0 VoxMix.
        let discord_caps = vec![
            cap(9988, r"C:\Users\Ada\Documents\VoxMix\Release\VoxMix.App.exe", "", "VoxMix.App"),
            cap(4102, r"C:\Users\Ada\AppData\Local\Discord\app-1.0.9165\Discord.exe", "", ""),
            cap(4199, r"C:\Users\Ada\AppData\Local\Discord\app-1.0.9165\Discord.exe", "", "Discord Voice"),
        ];
        let res = classify(&discord_caps, &[], &[], &[], &empty, &|_| vec![], &|s| s.into());
        assert_eq!(res.activities.len(), 1, "expected exactly 1 deduplicated Discord call, got: {:?}", res.activities);
        assert_eq!(res.activities[0].name, "Discord");
        assert_eq!(res.activities[0].kind, ActivityKind::VoiceCall);

        // 2. Native Discord client Yapfast group call alongside VoxMix/Coda -> 1 Yapfast call, 0 VoxMix.
        let yap_caps = vec![
            cap(2400, r"C:\Users\Ada\Documents\VoxMix\Release\VoxMix.App.exe", "", "Coda"),
            cap(8160, r"C:\Users\Ada\AppData\Local\Programs\Yapfast\yapfast.exe", "", "Yapfast"),
        ];
        let res2 = classify(&yap_caps, &[], &[], &[], &empty, &|_| vec![], &|s| s.into());
        assert_eq!(res2.activities.len(), 1, "expected Yapfast Discord client call, got: {:?}", res2.activities);
        assert_eq!(res2.activities[0].name, "Yapfast");
        assert_eq!(res2.activities[0].kind, ActivityKind::VoiceCall);
    }

    #[test]
    fn detects_snipping_tool_and_obs_recordings_cleanly() {
        let empty = HashSet::new();
        let screen = vec!["Microsoft.ScreenSketch_8wekyb3d8bbwe".to_string()];
        let encoders = vec![("OBS Studio", r"C:\Program Files\obs-studio\bin\64bit\obs64.exe", 99)];
        let res = classify(&[], &[], &screen, &encoders, &empty, &|_| vec![], &|s| s.into());
        assert_eq!(res.activities.len(), 2);
        assert!(res.activities.iter().all(|a| a.kind == ActivityKind::Recording));
        assert!(res.activities.iter().any(|a| a.name == "Snipping Tool"));
        assert!(res.activities.iter().any(|a| a.name == "OBS Studio"));
    }

    #[test]
    fn detects_browser_webrtc_call_with_camera_or_background_bidirectional_audio() {
        let empty = HashSet::new();
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let caps = vec![cap(77, chrome, "", "")];
        let cam = vec![chrome.to_string()];
        let res = classify(&caps, &cam, &[], &[], &empty, &|_| vec!["Meet - Weekly Sync - Google Chrome".into()], &|s| s.into());
        assert_eq!(res.activities.len(), 1);
        assert_eq!(res.activities[0].name, "Google Meet");
        assert_eq!(res.activities[0].kind, ActivityKind::VideoCall);
        assert!(res.activities[0].camera);

        // Background-tab browser call (user switched tabs to X/Twitter, but browser has both mic + playback active).
        let brave = r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe";
        let b_caps = vec![cap(88, brave, "", "")];
        let mut renders = HashSet::new();
        renders.insert("brave".to_string());
        let bg = classify(&b_caps, &[], &[], &[], &renders, &|_| vec!["Home / X - Brave".into()], &|s| s.into());
        assert_eq!(bg.activities.len(), 1);
        assert_eq!(bg.activities[0].name, "Browser Call");
        assert_eq!(bg.activities[0].kind, ActivityKind::VoiceCall);
        // One-way mic tap in browser with NO playback & non-call tab must NOT trigger a call.
        let one_way = classify(&b_caps, &[], &[], &[], &empty, &|_| vec!["Google Search - Brave".into()], &|s| s.into());
        assert!(one_way.activities.is_empty());
    }

    #[test]
    fn xbox_party_host_leave_detection_and_direct_hangup_matching() {
        let host_exe = r"C:\Program Files\WindowsApps\Microsoft.GamingApp_2702.1002.25.0_x64__8wekyb3d8bbwe\XboxPartyChatHost.exe";
        let host_aumid = "Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.Xbox.AppL";
        let host_cap = cap(22940, host_exe, host_aumid, "");

        // Live while party host render voice graph is active AND consent has not explicitly stopped.
        let mut active_pids = HashSet::new();
        active_pids.insert(22940);
        assert!(xbox_party_capture_live(&host_cap, &active_pids, true, false));
        assert!(xbox_party_capture_live(&host_cap, &HashSet::new(), true, false));
        assert!(!xbox_party_capture_live(&host_cap, &HashSet::new(), false, false));
        // Even if a render handle lingers, explicit ConsentStore stop immediately drops the party.
        assert!(!xbox_party_capture_live(&host_cap, &active_pids, true, true));
        assert!(consent_stopped(Some(200), Some(250), 100));
        assert!(!consent_stopped(Some(200), Some(0), 100));
        assert!(!consent_stopped(Some(50), Some(80), 100));

        // Non-Xbox apps (e.g. Discord) are unaffected by Xbox render/consent cross-check.
        let discord_cap = cap(500, r"C:\Users\Ada\AppData\Local\Discord\Discord.exe", "", "Discord");
        assert!(xbox_party_capture_live(&discord_cap, &HashSet::new(), false, true));

        // Direct Game Bar party host detection must match even when AUMID is appended (regression test!).
        let act = Activity {
            key: "xboxpartychathost".into(),
            icon_key: host_aumid.into(),
            pid: 22940,
            exe: host_exe.into(),
            aumid: host_aumid.into(),
            name: "Xbox Party".into(),
            kind: ActivityKind::Party,
            camera: false,
            screen: false,
        };
        assert!(is_xbox_party_activity(&act));
        let discord_act = Activity {
            key: "discord".into(),
            icon_key: r"C:\Discord\Discord.exe".into(),
            pid: 500,
            exe: r"C:\Discord\Discord.exe".into(),
            aumid: String::new(),
            name: "Discord".into(),
            kind: ActivityKind::VoiceCall,
            camera: false,
            screen: false,
        };
        assert!(!is_xbox_party_activity(&discord_act));
    }
}
