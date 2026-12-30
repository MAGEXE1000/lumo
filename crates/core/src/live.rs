//! Live call & gaming party detection (Xbox Party, Discord, Teams, Zoom, Steam Voice, browser
//! calls, and active voice/camera sessions) plus live notification badge classification. No OS code.
use crate::color::{rgb, Color};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallKind {
    Party,
    VoiceCall,
    VideoCall,
    MicActive,
    Recording,
}

impl CallKind {
    pub const fn tag(self) -> &'static str {
        match self {
            CallKind::Party => "PARTY",
            CallKind::VoiceCall => "CALL",
            CallKind::VideoCall => "VIDEO",
            CallKind::MicActive => "LIVE",
            CallKind::Recording => "REC",
        }
    }

    pub const fn status_label(self) -> &'static str {
        match self {
            CallKind::Party => "In party",
            CallKind::VoiceCall => "In voice call",
            CallKind::VideoCall => "In video call",
            CallKind::MicActive => "Mic active",
            CallKind::Recording => "Recording screen",
        }
    }
}

/// Brand accent color for a live call, gaming party, or screen recording activity.
pub fn activity_color(key: &str, name: &str, is_recording: bool) -> Color {
    if is_recording {
        return rgb(0xef4444);
    }
    let hay = format!("{key} {name}").to_ascii_lowercase();
    if let Some(rule) = RULES.iter().find(|r| r.needles.iter().any(|n| hay.contains(n))) {
        return rule.color;
    }
    if hay.contains("meet") {
        rgb(0x34d399)
    } else {
        rgb(0x22c55e)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CallInfo {
    /// Original app path or AUMID (for activating the window or loading the app icon).
    pub key: String,
    /// Human-friendly display name (e.g. "Xbox Party", "Discord", "Teams").
    pub app: String,
    /// Contextual subtitle (e.g. channel/meeting name or "In party").
    pub detail: String,
    pub kind: CallKind,
    /// Signature brand accent color for the live pill & banner.
    pub color: Color,
    pub camera: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotificationBadge {
    pub tag: &'static str,
    pub color: Color,
    pub live: bool,
}

struct AppRule {
    needles: &'static [&'static str],
    name: &'static str,
    kind: CallKind,
    color: Color,
    priority: u8,
}

const RULES: &[AppRule] = &[
    AppRule {
        needles: &["xboxgamingoverlay", "gamebar", "xboxpcapp", "xboxapp", "microsoft.gamingapp", "xboxlive"],
        name: "Xbox Party",
        kind: CallKind::Party,
        color: rgb(0x2ed573),
        priority: 100,
    },
    AppRule {
        needles: &["discord", "vesktop", "armcord", "legcord", "dorion"],
        name: "Discord",
        kind: CallKind::VoiceCall,
        color: rgb(0x5865f2),
        priority: 95,
    },
    AppRule {
        needles: &["ms-teams", "teams.exe", "msteams"],
        name: "Teams",
        kind: CallKind::VoiceCall,
        color: rgb(0x7b83eb),
        priority: 92,
    },
    AppRule {
        needles: &["zoom.exe", "cpthost"],
        name: "Zoom",
        kind: CallKind::VoiceCall,
        color: rgb(0x2d8cff),
        priority: 92,
    },
    AppRule {
        needles: &["steam.exe", "steamwebhelper"],
        name: "Steam Party",
        kind: CallKind::Party,
        color: rgb(0x38bdf8),
        priority: 88,
    },
    AppRule {
        needles: &["slack.exe"],
        name: "Slack Huddle",
        kind: CallKind::VoiceCall,
        color: rgb(0x4ade80),
        priority: 86,
    },
    AppRule {
        needles: &["whatsapp"],
        name: "WhatsApp",
        kind: CallKind::VoiceCall,
        color: rgb(0x25d366),
        priority: 86,
    },
    AppRule {
        needles: &["telegram"],
        name: "Telegram",
        kind: CallKind::VoiceCall,
        color: rgb(0x38bdf8),
        priority: 84,
    },
    AppRule {
        needles: &["messenger", "facebook.messenger"],
        name: "Messenger",
        kind: CallKind::VoiceCall,
        color: rgb(0x60a5fa),
        priority: 82,
    },
    AppRule {
        needles: &["skype", "teamspeak", "ts3client", "mumble", "guilded", "revolt", "signal", "viber", "webex", "facetime"],
        name: "Voice Call",
        kind: CallKind::VoiceCall,
        color: rgb(0x2ed573),
        priority: 80,
    },
    AppRule {
        needles: &["riotclient", "valorant", "leagueclient", "battle.net", "epicgameslauncher", "fortnite"],
        name: "Party Chat",
        kind: CallKind::Party,
        color: rgb(0x2ed573),
        priority: 75,
    },
];

const BROWSERS: &[&str] = &["chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe", "arc.exe", "zen.exe"];

fn stem_of(raw: &str) -> String {
    let base = raw.rsplit(['\\', '/']).next().unwrap_or(raw);
    let base = base.split('!').next().unwrap_or(base);
    let base = base.strip_suffix(".exe").or_else(|| base.strip_suffix(".EXE")).unwrap_or(base);
    let mut chars = base.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Voice".into(),
    }
}

fn is_self(entry: &str) -> bool {
    let low = entry.to_ascii_lowercase();
    low.ends_with("\\smooth.exe") || low == "smooth.exe"
}

fn browser_call_from_title(title: &str, camera: bool) -> Option<(&'static str, String, CallKind, Color)> {
    let low = title.to_ascii_lowercase();
    if low.contains("meet -") || low.contains("google meet") {
        let room = title.split(" - ").next().unwrap_or("Google Meet").trim().to_string();
        return Some(("Google Meet", room, if camera { CallKind::VideoCall } else { CallKind::VoiceCall }, rgb(0x34d399)));
    }
    if low.contains("discord") {
        let room = title.split(" - Discord").next().unwrap_or("Voice channel").trim().to_string();
        return Some(("Discord", room, CallKind::VoiceCall, rgb(0x5865f2)));
    }
    if low.contains("xbox") && low.contains("party") {
        return Some(("Xbox Party", "In party".into(), CallKind::Party, rgb(0x2ed573)));
    }
    if low.contains("teams") {
        return Some(("Teams", "In call".into(), if camera { CallKind::VideoCall } else { CallKind::VoiceCall }, rgb(0x7b83eb)));
    }
    if low.contains("zoom") {
        return Some(("Zoom", "In meeting".into(), if camera { CallKind::VideoCall } else { CallKind::VoiceCall }, rgb(0x2d8cff)));
    }
    if low.contains("huddle") || low.contains("slack") {
        return Some(("Slack Huddle", "In huddle".into(), CallKind::VoiceCall, rgb(0x4ade80)));
    }
    if low.contains("whatsapp") {
        return Some(("WhatsApp", "In call".into(), if camera { CallKind::VideoCall } else { CallKind::VoiceCall }, rgb(0x25d366)));
    }
    None
}

fn clean_window_detail(app: &str, title: &str) -> Option<String> {
    let t = title.trim();
    if t.is_empty() {
        return None;
    }
    let cleaned = t
        .strip_suffix(&format!(" - {app}"))
        .or_else(|| t.strip_suffix(" - Discord"))
        .or_else(|| t.strip_suffix(" | Microsoft Teams"))
        .or_else(|| t.strip_suffix(" - Google Chrome"))
        .or_else(|| t.strip_suffix(" - Microsoft\u{200B} Edge"))
        .or_else(|| t.strip_suffix(" - Microsoft Edge"))
        .unwrap_or(t)
        .trim();
    if cleaned.is_empty() || cleaned.eq_ignore_ascii_case(app) || cleaned.len() > 48 {
        None
    } else {
        Some(cleaned.to_string())
    }
}

/// Inspect active microphone/camera users plus open `(exe, aumid, title)` windows and identify
/// the highest-priority active call, party, or live voice session.
pub fn detect_call(mic_apps: &[String], cam_apps: &[String], windows: &[(String, String, String)]) -> Option<CallInfo> {
    let mut candidates: Vec<(u8, CallInfo)> = vec![];
    let cam_lower: Vec<String> = cam_apps.iter().map(|s| s.to_ascii_lowercase()).collect();

    let mut all: Vec<String> = mic_apps.to_vec();
    for c in cam_apps {
        if !all.iter().any(|m| m.eq_ignore_ascii_case(c)) {
            all.push(c.clone());
        }
    }

    for entry in all {
        if entry.trim().is_empty() || is_self(&entry) {
            continue;
        }
        let low = entry.to_ascii_lowercase();
        let camera = cam_lower.iter().any(|c| c == &low);
        let matching_title = windows
            .iter()
            .find(|(exe, aumid, title)| {
                !title.is_empty()
                    && ((!exe.is_empty() && (exe.eq_ignore_ascii_case(&entry) || low.contains(&exe.to_ascii_lowercase())))
                        || (!aumid.is_empty() && low.contains(&aumid.to_ascii_lowercase())))
            })
            .map(|(_, _, t)| t.as_str());

        if let Some(rule) = RULES.iter().find(|r| r.needles.iter().any(|n| low.contains(n))) {
            let kind = if camera && rule.kind == CallKind::VoiceCall { CallKind::VideoCall } else { rule.kind };
            let detail = matching_title.and_then(|t| clean_window_detail(rule.name, t)).unwrap_or_else(|| kind.status_label().into());
            candidates.push((
                rule.priority + camera as u8,
                CallInfo { key: entry, app: rule.name.into(), detail, kind, color: rule.color, camera },
            ));
            continue;
        }

        if BROWSERS.iter().any(|b| low.ends_with(b)) {
            if let Some((name, detail, kind, color)) = matching_title.and_then(|t| browser_call_from_title(t, camera)) {
                candidates.push((
                    90 + camera as u8,
                    CallInfo { key: entry, app: name.into(), detail, kind, color, camera },
                ));
                continue;
            }
            let kind = if camera { CallKind::VideoCall } else { CallKind::VoiceCall };
            let detail = matching_title.and_then(|t| clean_window_detail("Browser", t)).unwrap_or_else(|| kind.status_label().into());
            let app = stem_of(&entry);
            candidates.push((
                60 + camera as u8,
                CallInfo { key: entry, app, detail, kind, color: rgb(0x2ed573), camera },
            ));
            continue;
        }

        // Generic active microphone / camera app (in-game voice chat, OBS, voice recorder, etc.).
        let app = stem_of(&entry);
        let kind = if camera { CallKind::VideoCall } else { CallKind::MicActive };
        let detail = if camera { "Camera & Mic".into() } else { kind.status_label().into() };
        candidates.push((
            40 + camera as u8,
            CallInfo { key: entry, app, detail, kind, color: rgb(0x2ed573), camera },
        ));
    }

    candidates.into_iter().max_by_key(|(p, _)| *p).map(|(_, info)| info)
}

/// Detect call/party/gaming notifications so they appear with vivid Xbox/Dynamic-Island live styling.
pub fn classify_notification(app: &str, aumid: &str, title: &str, body: &str) -> Option<NotificationBadge> {
    let hay = format!("{app} {aumid} {title} {body}").to_ascii_lowercase();
    let is_xbox = hay.contains("xbox") || hay.contains("gamebar") || hay.contains("xboxgamingoverlay");
    let is_party = hay.contains("party") || hay.contains("lobby") || hay.contains("squad") || hay.contains("voice channel");
    let is_call = hay.contains("incoming call") || hay.contains("calling") || hay.contains("joined call") || hay.contains("in call") || hay.contains("huddle") || hay.contains("voice call");

    if is_xbox && (is_party || hay.contains("invited") || hay.contains("joined")) {
        return Some(NotificationBadge { tag: "XBOX PARTY", color: rgb(0x2ed573), live: true });
    }
    if is_xbox {
        return Some(NotificationBadge { tag: "XBOX", color: rgb(0x2ed573), live: false });
    }
    if hay.contains("discord") && (is_call || is_party) {
        return Some(NotificationBadge { tag: if is_party { "VOICE" } else { "CALL" }, color: rgb(0x5865f2), live: true });
    }
    if hay.contains("steam") && (is_party || hay.contains("invited") || hay.contains("voice")) {
        return Some(NotificationBadge { tag: "PARTY", color: rgb(0x38bdf8), live: true });
    }
    if is_party {
        return Some(NotificationBadge { tag: "PARTY", color: rgb(0x2ed573), live: true });
    }
    if is_call {
        let color = if hay.contains("teams") {
            rgb(0x7b83eb)
        } else if hay.contains("zoom") {
            rgb(0x2d8cff)
        } else {
            rgb(0x2ed573)
        };
        return Some(NotificationBadge { tag: "LIVE CALL", color, live: true });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_xbox_party_and_prioritizes_over_generic_mic() {
        let mic = vec![
            r"C:\Program Files\OBS\obs64.exe".into(),
            r"C:\Program Files\WindowsApps\Microsoft.XboxGamingOverlay_7.0\GameBar.exe".into(),
        ];
        let info = detect_call(&mic, &[], &[]).unwrap();
        assert_eq!(info.app, "Xbox Party");
        assert_eq!(info.kind, CallKind::Party);
        assert_eq!(info.kind.tag(), "PARTY");
    }

    #[test]
    fn detects_discord_and_extracts_clean_channel_subtitle() {
        let mic: Vec<String> = vec![r"C:\Users\Ada\AppData\Local\Discord\app-1.0\Discord.exe".into()];
        let wins = vec![(mic[0].clone(), String::new(), "# squad-voice - Discord".into())];
        let info = detect_call(&mic, &[], &wins).unwrap();
        assert_eq!(info.app, "Discord");
        assert_eq!(info.detail, "# squad-voice");
        assert_eq!(info.kind, CallKind::VoiceCall);
    }

    #[test]
    fn detects_browser_google_meet_with_camera() {
        let mic: Vec<String> = vec![r"C:\Program Files\Google\Chrome\Application\chrome.exe".into()];
        let cam = mic.clone();
        let wins = vec![(mic[0].clone(), String::new(), "Meet - Daily Standup - Google Chrome".into())];
        let info = detect_call(&mic, &cam, &wins).unwrap();
        assert_eq!(info.app, "Google Meet");
        assert_eq!(info.kind, CallKind::VideoCall);
        assert!(info.camera);
    }

    #[test]
    fn ignores_empty_and_self_process() {
        assert!(detect_call(&[], &[], &[]).is_none());
        assert!(detect_call(&[r"C:\Users\Ada\smooth.exe".into()], &[], &[]).is_none());
    }

    #[test]
    fn classifies_xbox_party_and_call_notifications() {
        let b = classify_notification("Xbox", "Microsoft.XboxGamingOverlay", "Party invite", "Alex invited you to a party").unwrap();
        assert_eq!(b.tag, "XBOX PARTY");
        assert!(b.live);
        let d = classify_notification("Discord", "Discord", "Alex", "Incoming call").unwrap();
        assert_eq!(d.tag, "CALL");
        assert!(d.live);
        assert!(classify_notification("Mail", "Mail", "Olek", "Are we still on for lunch?").is_none());
    }
}
