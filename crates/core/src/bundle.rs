//! Sanitized `.lumo` setup export/import bundle (`Settings -> Backup & Share`).
//!
//! Exports look, themes, wallpaper preferences, bar & islands, bar/start groups, spaces,
//! keyboard shortcuts, Voice Mixer presets & DSP, cursors, alerts preferences, and home layout
//! as clean pretty-printed JSON — while strictly stripping every account, email, token handle,
//! server URL, machine-local audio device ID, and personal filesystem path.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::{Alerts, Bar, Config, CursorConfig, Home, KeysConfig, Look, SpacesCfg, VoiceMixerConfig};

/// Current `.lumo` bundle schema version.
pub const BUNDLE_VERSION: u32 = 1;

/// Portable, privacy-sanitized `.lumo` setup bundle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LumoBundle {
    pub version: u32,
    pub app_version: String,
    pub exported_at: String,
    pub look: Look,
    pub bar: Bar,
    pub spaces: SpacesCfg,
    pub keys: KeysConfig,
    pub voice: VoiceMixerConfig,
    pub cursors: CursorConfig,
    pub alerts: Alerts,
    pub home: Home,
}

impl Default for LumoBundle {
    fn default() -> Self {
        Self {
            version: BUNDLE_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            exported_at: String::new(),
            look: Look::default(),
            bar: Bar::default(),
            spaces: SpacesCfg::default(),
            keys: KeysConfig::default(),
            voice: VoiceMixerConfig::default(),
            cursors: CursorConfig::default(),
            alerts: Alerts::default(),
            home: Home::default(),
        }
    }
}

/// Returns `true` when `raw` looks like a machine-local or user-profile filesystem path
/// (e.g. `C:\Users\Alice\...`, `\\server\share`, `/Users/...`, `/home/...`, `~/...`, `file://...`)
/// that must never be exported inside a shareable `.lumo` bundle.
pub fn is_personal_path(raw: &str) -> bool {
    let s = raw.trim();
    if s.is_empty() {
        return false;
    }
    let bytes = s.as_bytes();
    let has_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    if has_drive || s.starts_with("\\\\") || s.starts_with("~/") || s.starts_with("~\\") {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    lower.starts_with("file://")
        || lower.starts_with("/users/")
        || lower.starts_with("/home/")
        || lower.contains("\\users\\")
        || lower.contains("/users/")
        || lower.contains("%userprofile%")
        || lower.contains("%appdata%")
        || lower.contains("%localappdata%")
}

fn sanitize_bar(bar: &mut Bar) {
    // Custom icon overrides always point to local disk images.
    bar.icons = BTreeMap::new();
    if let Some(pins) = &mut bar.pins {
        pins.retain(|p| !is_personal_path(p));
    }
    if let Some(start_pins) = &mut bar.start_pins {
        start_pins.retain(|p| !is_personal_path(p));
    }
    bar.hidden_apps.retain(|p| !is_personal_path(p));
    bar.tray_pins.retain(|p| !is_personal_path(p));
    bar.hidden_tray.retain(|p| !is_personal_path(p));
    for g in &mut bar.bar_groups {
        g.apps.retain(|a| !is_personal_path(a));
    }
    bar.bar_groups.retain(|g| !g.apps.is_empty());
    for g in &mut bar.start_groups {
        g.apps.retain(|a| !is_personal_path(a));
    }
    bar.start_groups.retain(|g| !g.apps.is_empty());
}

fn sanitize_spaces(spaces: &mut SpacesCfg) {
    for sp in &mut spaces.items {
        sp.apps.retain(|app| !is_personal_path(&app.target));
    }
}

fn sanitize_voice(voice: &mut VoiceMixerConfig) {
    // Strip machine-specific WASAPI hardware endpoint GUIDs while keeping presets, DSP & mix settings.
    voice.input_device.clear();
    voice.out_a1_device.clear();
    voice.out_a2_device.clear();
    voice.out_b1_device.clear();
    voice.out_b2_device.clear();
    if voice.routed_app.as_deref().is_some_and(is_personal_path) {
        voice.routed_app = None;
    }
}

fn sanitize_alerts(alerts: &mut Alerts) {
    alerts.muted.retain(|m| !is_personal_path(m));
}

fn utc_now_iso8601() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    // Howard Hinnant's civil-from-days algorithm (UTC Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

/// Build a strictly sanitized `LumoBundle` from `cfg`.
///
/// Mail accounts, Password Vault accounts, AI accounts/handles/endpoints/custom URLs,
/// Weather town/coordinates, Feeds (GitHub/calendars/mail), General display name,
/// WASAPI endpoint GUIDs, and local personal paths are NEVER included.
pub fn build_bundle(cfg: &Config) -> LumoBundle {
    let mut bar = cfg.bar.clone();
    sanitize_bar(&mut bar);
    let mut spaces = cfg.spaces.clone();
    sanitize_spaces(&mut spaces);
    let mut voice = cfg.voice.clone();
    sanitize_voice(&mut voice);
    let mut alerts = cfg.alerts.clone();
    sanitize_alerts(&mut alerts);

    LumoBundle {
        version: BUNDLE_VERSION,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        exported_at: utc_now_iso8601(),
        look: cfg.look.clone(),
        bar,
        spaces,
        keys: cfg.keys.clone(),
        voice,
        cursors: cfg.cursors,
        alerts,
        home: cfg.home.clone(),
    }
}

/// Export `cfg` as a pretty-printed, privacy-sanitized `.lumo` JSON setup bundle.
pub fn export_bundle(cfg: &Config) -> String {
    let bundle = build_bundle(cfg);
    serde_json::to_string_pretty(&bundle).unwrap_or_else(|_| "{}".to_string())
}

/// Parse & validate a `.lumo` JSON setup bundle and merge it cleanly onto `current`.
///
/// Preserves `current`'s connected `mail`, `vault`, `ai` (including `ai.connections`),
/// `feeds`, `weather`, `general`, `search`, `games`, local `bar.icons`, and local audio
/// device endpoint IDs so importing a friend's `.lumo` setup NEVER wipes your accounts!
pub fn import_bundle(json: &str, current: &Config) -> Result<Config, String> {
    let trimmed = json.trim();
    if trimmed.is_empty() {
        return Err("Bundle file is empty".into());
    }
    let raw: serde_json::Value = serde_json::from_str(trimmed).map_err(|e| format!("Invalid .lumo JSON: {e}"))?;
    let Some(obj) = raw.as_object() else {
        return Err("Bundle root must be a JSON object".into());
    };
    let ver = obj.get("version").and_then(|v| v.as_u64()).unwrap_or(0);
    if ver == 0 || ver > u64::from(BUNDLE_VERSION) {
        return Err(format!("Unsupported .lumo bundle version {ver} (supported: 1..={BUNDLE_VERSION})"));
    }
    let mut bundle: LumoBundle = serde_json::from_value(raw).map_err(|e| format!("Could not read .lumo bundle: {e}"))?;
    sanitize_bar(&mut bundle.bar);
    sanitize_spaces(&mut bundle.spaces);
    sanitize_voice(&mut bundle.voice);
    sanitize_alerts(&mut bundle.alerts);

    let mut merged = current.clone();
    merged.look = bundle.look;
    merged.bar = bundle.bar;
    // Keep the user's own local custom icon file overrides.
    merged.bar.icons = current.bar.icons.clone();
    merged.spaces = bundle.spaces;
    merged.keys = bundle.keys;
    merged.voice = bundle.voice;
    // Keep the user's own local audio hardware endpoint bindings.
    merged.voice.input_device = current.voice.input_device.clone();
    merged.voice.out_a1_device = current.voice.out_a1_device.clone();
    merged.voice.out_a2_device = current.voice.out_a2_device.clone();
    merged.voice.out_b1_device = current.voice.out_b1_device.clone();
    merged.voice.out_b2_device = current.voice.out_b2_device.clone();
    merged.cursors = bundle.cursors;
    merged.alerts = bundle.alerts;
    merged.home = bundle.home;
    // Explicitly preserve personal/account sections from `current` untouched:
    // `general`, `weather`, `search`, `games`, `feeds`, `ai`, `vault`, `mail`.
    merged.repair();
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::*;
    use crate::feeds::Town;

    fn populated_config() -> Config {
        let mut c = Config::default();
        // Shareable setup sections:
        c.look.color_theme = ColorTheme::Aurora;
        c.look.set_theme(ThemePart::Start, ColorTheme::Ocean);
        c.look.wallpaper = WallpaperCfg {
            preset: WallpaperPreset::DeepCaustics,
            color: Some("#38bdf8".into()),
            live: true,
            live_speed: 1.4,
            pause_when_covered: false,
        };
        c.bar.height = 48.0;
        c.bar.order = vec![Island::Apps, Island::Pill, Island::Clock, Island::Status];
        c.bar.bar_groups.push(BarGroup {
            id: "grp-work".into(),
            name: "Work".into(),
            apps: vec!["Code".into(), "C:\\Users\\Alice\\secret-tool.exe".into(), "Terminal".into()],
        });
        c.bar.icons.insert("Code".into(), "C:\\Users\\Alice\\Pictures\\my-icon.png".into());
        c.spaces.items.push(Space {
            id: "sp-code".into(),
            name: "Code".into(),
            icon: SpaceIcon::Code,
            apps: vec![
                SpaceApp { target: "https://docs.rs".into(), name: "Docs".into(), bounds: None },
                SpaceApp { target: "C:\\Users\\Alice\\Private\\notes.exe".into(), name: "Private".into(), bounds: None },
            ],
            layout: SpaceLayout::Halves,
            dnd: true,
            all_at_once: true,
            keep_open: true,
        });
        c.keys.commands.set(ShortcutCmd::MuteMic, KeyBinding::new(MOD_CTRL | MOD_ALT, 0x4D));
        c.voice.active_preset = "broadcast-warm".into();
        c.voice.input_gain_db = 4.5;
        c.voice.ptt_enabled = true;
        c.voice.ptt_vk = 0x54;
        c.voice.ptt_release_ms = 220;
        c.voice.dsp.tone_x = -0.45;
        c.voice.dsp.tone_y = 0.65;
        c.voice.dsp.fun_fx.ear_destroyer = true;
        c.voice.dsp.fun_fx.ear_destroyer_amt = 0.92;
        c.voice.dsp.fun_fx.autotune = true;
        c.voice.dsp.fun_fx.autotune_key = 9;
        c.voice.dsp.fun_fx.autotune_scale = 2;
        c.voice.dsp.fun_fx.pitch_semitones = -36.0;
        c.voice.dsp.fun_fx.bitcrush = true;
        c.voice.dsp.fun_fx.bitcrush_amt = 0.90;
        c.voice.dsp.fun_fx.chopper = true;
        c.voice.dsp.fun_fx.chopper_rate = 24.0;
        c.voice.dsp.fun_fx.chorus = true;
        c.voice.dsp.fun_fx.flanger = true;
        c.voice.dsp.fun_fx.alien_wah = true;
        c.voice.input_device = "{0.0.1.00000000}.{secret-mic-guid}".into();
        c.voice.out_a1_device = "{0.0.0.00000000}.{secret-spk-guid}".into();
        c.cursors = CursorConfig { style: CursorStyle::AccentGlow, cursor_problem: true };
        c.alerts.bt_battery_alerts = false;
        c.alerts.live_transfers = true;
        c.alerts.muted.push("C:\\Users\\Alice\\AppData\\Local\\PrivateApp\\app.exe".into());
        c.alerts.muted.push("Microsoft.Windows.Explorer".into());
        c.home.focus_minutes = 45;

        // Sensitive / personal sections that MUST NEVER be exported:
        c.general.name = "Alice PrivateName".into();
        c.weather.town = Some(Town { name: "SecretCity".into(), region: "XX".into(), lat: 12.34, lon: 56.78 });
        c.feeds.github = "alice-secret-gh".into();
        c.feeds.calendars.push("https://calendar.private.example/secret-ics-token.ics".into());
        c.mail.accounts.push(MailAccount {
            id: "mail:alice@secret.io".into(),
            provider: "fastmail".into(),
            label: "Alice Work".into(),
            email: "alice@secret.io".into(),
            imap_host: "imap.secret.io".into(),
            imap_port: 993,
            smtp_host: "smtp.secret.io".into(),
            smtp_port: 587,
            enabled: true,
        });
        c.vault.accounts.push(VaultAccount {
            id: "vault:bw:alice".into(),
            provider: VaultProvider::Bitwarden,
            label: "Alice Vault".into(),
            email: "alice.vault@secret.io".into(),
            server_url: "https://vault.internal.alice.corp".into(),
            auth: VaultAuthKind::BitwardenPassword,
            enabled: true,
        });
        c.ai.connections.push(AiAccount {
            id: "ai:claude:alice".into(),
            provider: AiProvider::Claude,
            label: "Alice Claude".into(),
            handle: "alice@anthropic.secret".into(),
            auth: AiAuthKind::ApiKey,
            endpoint: "https://ai-proxy.alice.corp/v1".into(),
            enabled: true,
        });
        c.ai.sources.push("https://private-quota.alice.corp/usage.json".into());
        c
    }

    #[test]
    fn export_strictly_strips_all_accounts_secrets_and_personal_paths() {
        let src = populated_config();
        let json = export_bundle(&src);

        // Must be valid JSON with expected header fields.
        let bundle: LumoBundle = serde_json::from_str(&json).unwrap();
        assert_eq!(bundle.version, BUNDLE_VERSION);
        assert_eq!(bundle.app_version, env!("CARGO_PKG_VERSION"));
        assert!(bundle.exported_at.ends_with('Z') && bundle.exported_at.len() == 20);

        // ZERO personal / account / path strings may appear anywhere in the exported bundle!
        for forbidden in [
            "alice@secret.io",
            "imap.secret.io",
            "alice.vault@secret.io",
            "vault.internal.alice.corp",
            "alice@anthropic.secret",
            "ai-proxy.alice.corp",
            "private-quota.alice.corp",
            "Alice PrivateName",
            "SecretCity",
            "alice-secret-gh",
            "secret-ics-token",
            "C:\\Users\\Alice",
            "my-icon.png",
            "secret-tool.exe",
            "notes.exe",
            "secret-mic-guid",
            "secret-spk-guid",
            "PrivateApp",
        ] {
            assert!(!json.contains(forbidden), "exported bundle leaked forbidden string: {forbidden}\n{json}");
        }

        // Safe setup data survived cleanly.
        assert_eq!(bundle.look.color_theme, ColorTheme::Aurora);
        assert_eq!(bundle.look.wallpaper.preset, WallpaperPreset::DeepCaustics);
        assert!(bundle.look.wallpaper.live);
        assert_eq!(bundle.bar.bar_groups[0].apps, vec!["Code", "Terminal"]);
        assert_eq!(bundle.spaces.items.last().unwrap().apps.len(), 1);
        assert_eq!(bundle.spaces.items.last().unwrap().apps[0].target, "https://docs.rs");
        assert_eq!(bundle.alerts.muted, vec!["Microsoft.Windows.Explorer"]);
    }

    #[test]
    fn import_round_trip_preserves_receiver_accounts_and_repairs_values() {
        let friend = populated_config();
        let json = export_bundle(&friend);

        let mut mine = Config::default();
        mine.general.name = "Bob".into();
        mine.bar.icons.insert("MyApp".into(), "C:\\Users\\Bob\\icon.ico".into());
        mine.voice.input_device = "{bob-mic-endpoint}".into();
        mine.voice.out_a1_device = "{bob-speaker-endpoint}".into();
        mine.mail.accounts.push(MailAccount {
            id: "mail:bob@me.com".into(),
            provider: "icloud".into(),
            label: "Bob Mail".into(),
            email: "bob@me.com".into(),
            imap_host: "imap.mail.me.com".into(),
            imap_port: 993,
            smtp_host: "smtp.mail.me.com".into(),
            smtp_port: 587,
            enabled: true,
        });
        mine.vault.accounts.push(VaultAccount {
            id: "vault:pp:bob".into(),
            provider: VaultProvider::ProtonPass,
            label: "Bob Proton".into(),
            email: "bob@proton.me".into(),
            server_url: String::new(),
            auth: VaultAuthKind::ProtonPassCli,
            enabled: true,
        });
        mine.ai.connections.push(AiAccount {
            id: "ai:codex:bob".into(),
            provider: AiProvider::Codex,
            label: "Bob Codex".into(),
            handle: "@bob".into(),
            auth: AiAuthKind::OAuthToken,
            endpoint: String::new(),
            enabled: true,
        });

        let imported = import_bundle(&json, &mine).expect("valid bundle must import");

        // Imported visual & workflow setup applied cleanly.
        assert_eq!(imported.look.color_theme, ColorTheme::Aurora);
        assert_eq!(imported.look.theme_for(ThemePart::Start), ColorTheme::Ocean);
        assert_eq!(imported.look.wallpaper.preset, WallpaperPreset::DeepCaustics);
        assert!(imported.look.wallpaper.live);
        assert!((imported.look.wallpaper.live_speed - 1.4).abs() < 1e-4);
        assert_eq!(imported.bar.height, 48.0);
        assert_eq!(imported.bar.bar_groups[0].apps, vec!["Code", "Terminal"]);
        assert_eq!(imported.keys.commands.get(ShortcutCmd::MuteMic), KeyBinding::new(MOD_CTRL | MOD_ALT, 0x4D));
        assert_eq!(imported.voice.active_preset, "broadcast-warm");
        assert!((imported.voice.input_gain_db - 4.5).abs() < 1e-4);
        assert!(imported.voice.ptt_enabled);
        assert_eq!(imported.voice.ptt_vk, 0x54);
        assert_eq!(imported.voice.ptt_release_ms, 220);
        assert!((imported.voice.dsp.tone_x - (-0.45)).abs() < 1e-4);
        assert!((imported.voice.dsp.tone_y - 0.65).abs() < 1e-4);
        assert!(imported.voice.dsp.fun_fx.ear_destroyer);
        assert!(imported.voice.dsp.fun_fx.autotune);
        assert_eq!(imported.voice.dsp.fun_fx.autotune_key, 9);
        assert_eq!(imported.voice.dsp.fun_fx.autotune_scale, 2);
        assert!((imported.voice.dsp.fun_fx.pitch_semitones - (-36.0)).abs() < 1e-4);
        assert!(imported.voice.dsp.fun_fx.bitcrush);
        assert!(imported.voice.dsp.fun_fx.chopper);
        assert!((imported.voice.dsp.fun_fx.chopper_rate - 24.0).abs() < 1e-4);
        assert!(imported.voice.dsp.fun_fx.chorus);
        assert!(imported.voice.dsp.fun_fx.flanger);
        assert!(imported.voice.dsp.fun_fx.alien_wah);
        assert_eq!(imported.cursors, CursorConfig { style: CursorStyle::AccentGlow, cursor_problem: true });
        assert!(!imported.alerts.bt_battery_alerts);
        assert!(imported.alerts.live_transfers);
        assert_eq!(imported.home.focus_minutes, 45);

        // Receiver's own accounts, name, icon overrides, and audio endpoints are 100% preserved!
        assert_eq!(imported.general.name, "Bob");
        assert_eq!(imported.bar.icons, mine.bar.icons);
        assert_eq!(imported.voice.input_device, "{bob-mic-endpoint}");
        assert_eq!(imported.voice.out_a1_device, "{bob-speaker-endpoint}");
        assert_eq!(imported.mail.accounts, mine.mail.accounts);
        assert_eq!(imported.vault.accounts, mine.vault.accounts);
        assert_eq!(imported.ai.connections, mine.ai.connections);
    }

    #[test]
    fn import_rejects_invalid_and_future_versions_and_repairs_clamps() {
        let cur = Config::default();
        assert!(import_bundle("", &cur).is_err());
        assert!(import_bundle("not json", &cur).is_err());
        assert!(import_bundle("[]", &cur).is_err());
        assert!(import_bundle(r#"{"version": 0}"#, &cur).is_err());
        assert!(import_bundle(r#"{"version": 99}"#, &cur).is_err());

        // Out-of-range values inside a valid v1 bundle are safely repaired.
        let extreme = r#"{
            "version": 1,
            "look": { "tint": 99.0, "wallpaper": { "preset": "dunes", "live_speed": 42.0, "color": "bad" } },
            "bar": { "height": 5.0, "order": [] },
            "alerts": { "seconds": 999 }
        }"#;
        let repaired = import_bundle(extreme, &cur).unwrap();
        assert_eq!(repaired.look.tint, 0.95);
        assert_eq!(repaired.look.wallpaper.preset, WallpaperPreset::AmberHorizon);
        assert_eq!(repaired.look.wallpaper.live_speed, WallpaperCfg::LIVE_SPEED_MAX);
        assert_eq!(repaired.look.wallpaper.color, None);
        assert_eq!(repaired.bar.height, Bar::HEIGHT_MIN);
        assert_eq!(repaired.bar.order, vec![Island::Pill]);
        assert_eq!(repaired.alerts.seconds, 60);
    }
}
