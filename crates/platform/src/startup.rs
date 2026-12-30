//! Windows Startup Apps enumeration and native `StartupApproved` toggle support.
//!
//! Reads the exact startup locations Windows Task Manager shows (`HKCU\...\Run`,
//! `HKLM\...\Run`, `HKLM\...\WOW6432Node\...\Run`, and the user Startup folder) and
//! persists enabled/disabled state via the 12-byte `Explorer\StartupApproved` binary
//! flags so changes stay in complete sync with Windows Settings and Task Manager.
use crate::util::{file_stem, reg_bytes};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32_KEY: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const APPROVED_RUN32: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32";
const APPROVED_FOLDER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupKind {
    /// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
    HkcuRun,
    /// `HKLM\Software\Microsoft\Windows\CurrentVersion\Run`
    HklmRun,
    /// `HKLM\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run`
    HklmRun32,
    /// `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup`
    UserFolder,
    /// Packaged MSIX/UWP StartupTask (`AppModel\SystemAppData\<Family>\StartupTask`)
    UwpPackage,
}

impl StartupKind {
    fn prefix(self) -> &'static str {
        match self {
            StartupKind::HkcuRun => "hkcu",
            StartupKind::HklmRun => "hklm",
            StartupKind::HklmRun32 => "hklm32",
            StartupKind::UserFolder => "folder",
            StartupKind::UwpPackage => "uwp",
        }
    }

    fn approved_location(self) -> (HKEY, &'static str) {
        match self {
            StartupKind::HkcuRun => (HKEY_CURRENT_USER, APPROVED_RUN),
            StartupKind::HklmRun => (HKEY_LOCAL_MACHINE, APPROVED_RUN),
            StartupKind::HklmRun32 => (HKEY_LOCAL_MACHINE, APPROVED_RUN32),
            StartupKind::UserFolder => (HKEY_CURRENT_USER, APPROVED_FOLDER),
            StartupKind::UwpPackage => (HKEY_CURRENT_USER, APPROVED_RUN),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupApp {
    /// Stable unique identifier across refreshes (e.g. `"hkcu:ZapFast"`).
    pub id: String,
    /// Raw registry value name or Startup folder filename (used as the `StartupApproved` key).
    pub entry_name: String,
    /// Clean human-readable display name (e.g. `"Canva"`, `"Hyperbox"`).
    pub name: String,
    /// Raw registry command line or Startup shortcut path.
    pub command: String,
    /// Resolved executable path for icon lookup and display description.
    pub exe: String,
    /// Best high-DPI icon key for `apps::icon()` (`.ico`/`.png`, UWP AUMID, sibling app `.exe`, or resolved `exe`).
    pub icon_key: String,
    pub kind: StartupKind,
    /// `true` = "Every time you sign in", `false` = "Only when you open it".
    pub enabled: bool,
    /// Whether the current user token can write the `StartupApproved` toggle without elevation.
    pub writable: bool,
}

/// Interpret a Windows `StartupApproved` binary value.
/// Missing or empty values default to enabled; bit 0 == 0 (`0x02`, `0x06`, `0x00`) is enabled,
/// bit 0 == 1 (`0x03`, `0x07`, `0x01`) is disabled.
pub fn parse_approved_bytes(bytes: Option<&[u8]>) -> bool {
    match bytes {
        Some([first, ..]) => (first & 1) == 0,
        _ => true,
    }
}

/// Build the canonical 12-byte `StartupApproved` binary payload matching Windows Task Manager.
pub fn build_approved_bytes(enabled: bool, filetime: u64) -> [u8; 12] {
    let mut out = [0u8; 12];
    if enabled {
        out[0] = 0x02;
    } else {
        out[0] = 0x03;
        out[4..12].copy_from_slice(&filetime.to_le_bytes());
    }
    out
}

fn current_filetime() -> u64 {
    let ft = unsafe { GetSystemTimeAsFileTime() };
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

fn expand_env(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_string();
    }
    let mut buf = vec![0u16; 4096];
    let n = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(raw), Some(&mut buf)) };
    if n == 0 || n as usize > buf.len() {
        raw.to_string()
    } else {
        crate::util::text(&buf)
    }
}

/// Extract the executable path from a Windows Run command line (quoted or unquoted, with or without args).
pub fn extract_command_exe(command: &str) -> String {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return rest[..end].trim().to_string();
        }
        return rest.trim().to_string();
    }
    // Unquoted paths may still contain spaces (e.g. `C:\Program Files\OpenVPN\bin\openvpn-gui.exe --arg`).
    let low = trimmed.to_ascii_lowercase();
    for ext in [".exe", ".com", ".bat", ".cmd", ".msc", ".lnk"] {
        let mut start = 0;
        while let Some(idx) = low[start..].find(ext) {
            let end = start + idx + ext.len();
            let boundary = trimmed.as_bytes().get(end).is_none_or(|b| b.is_ascii_whitespace());
            if boundary {
                return trimmed[..end].trim().to_string();
            }
            start = end;
        }
    }
    trimmed.split_whitespace().next().unwrap_or("").to_string()
}

fn can_write_key(root: HKEY, path: &str) -> bool {
    if root == HKEY_CURRENT_USER {
        return true;
    }
    unsafe {
        let mut h = HKEY::default();
        let ok = RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_SET_VALUE, &mut h) == ERROR_SUCCESS;
        if ok {
            let _ = RegCloseKey(h);
        }
        ok
    }
}

/// Resolve the registry key where a `StartupApproved` override is stored.
/// For `HklmRun` / `HklmRun32`, Windows Task Manager stores per-user overrides under
/// `HKCU\...\StartupApproved\Run` / `Run32` when the user isn't elevated (falling back to HKLM
/// when elevated or when no HKCU override exists).
fn read_enabled(kind: StartupKind, entry_name: &str) -> bool {
    match kind {
        StartupKind::HklmRun => {
            if let Some(bytes) = reg_bytes(HKEY_CURRENT_USER, APPROVED_RUN, entry_name) {
                return parse_approved_bytes(Some(&bytes));
            }
            parse_approved_bytes(reg_bytes(HKEY_LOCAL_MACHINE, APPROVED_RUN, entry_name).as_deref())
        }
        StartupKind::HklmRun32 => {
            if let Some(bytes) = reg_bytes(HKEY_CURRENT_USER, APPROVED_RUN32, entry_name) {
                return parse_approved_bytes(Some(&bytes));
            }
            parse_approved_bytes(reg_bytes(HKEY_LOCAL_MACHINE, APPROVED_RUN32, entry_name).as_deref())
        }
        _ => {
            let (root, path) = kind.approved_location();
            parse_approved_bytes(reg_bytes(root, path, entry_name).as_deref())
        }
    }
}

fn write_approved(root: HKEY, path: &str, entry_name: &str, enabled: bool) -> bool {
    let payload = build_approved_bytes(enabled, current_filetime());
    let ok = unsafe {
        RegSetKeyValueW(
            root,
            &HSTRING::from(path),
            &HSTRING::from(entry_name),
            REG_BINARY.0,
            Some(payload.as_ptr() as *const _),
            payload.len() as u32,
        ) == ERROR_SUCCESS
    };
    if !ok {
        return false;
    }
    // Verify readback matches the requested enabled/disabled state.
    parse_approved_bytes(reg_bytes(root, path, entry_name).as_deref()) == enabled
}

fn enum_reg_strings(root: HKEY, path: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return out;
        }
        let mut name_buf = vec![0u16; 512];
        let mut data_buf = vec![0u8; 4096];
        for idx in 0u32.. {
            let mut name_len = name_buf.len() as u32;
            let mut data_len = data_buf.len() as u32;
            let mut val_type = 0u32;
            let status = RegEnumValueW(
                key,
                idx,
                Some(PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                Some(&mut val_type),
                Some(data_buf.as_mut_ptr()),
                Some(&mut data_len),
            );
            if status != ERROR_SUCCESS {
                break;
            }
            if val_type != REG_SZ.0 && val_type != REG_EXPAND_SZ.0 {
                continue;
            }
            let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let bytes = &data_buf[..(data_len as usize).min(data_buf.len())];
            let wide: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            let val = crate::util::text(&wide);
            if !name.is_empty() && !val.is_empty() {
                out.push((name, val));
            }
        }
        let _ = RegCloseKey(key);
    }
    out
}

fn clean_display_name(entry_name: &str, exe: &str) -> String {
    if !exe.is_empty() && Path::new(exe).is_file() {
        let raw_desc = crate::wins::describe(exe);
        // Strip appended marketing URLs from FileDescription (e.g. `"Discord - https://discord.com/"`).
        let desc = raw_desc
            .split(" - http://")
            .next()
            .and_then(|s| s.split(" - https://").next())
            .unwrap_or(&raw_desc)
            .trim();
        let dlow = desc.to_ascii_lowercase();
        if !desc.is_empty() && !matches!(dlow.as_str(), "application" | "launcher" | "bootstrapper" | "host process" | "update" | "updater") {
            return desc.to_string();
        }
        let stem = file_stem(exe);
        if !stem.is_empty() {
            return stem;
        }
    }
    let trimmed = Path::new(entry_name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| entry_name.to_string());
    if trimmed.is_empty() { entry_name.to_string() } else { trimmed }
}

fn is_self_startup(entry_name: &str, exe: &str) -> bool {
    let e = exe.to_ascii_lowercase();
    entry_name.eq_ignore_ascii_case("Lumo")
        || entry_name.eq_ignore_ascii_case("Smooth")
        || e.ends_with("\\lumo.exe")
        || e.ends_with("\\smooth.exe")
}

/// Filter out irrelevant OS / background helper / updater clutter from the user-facing
/// Start with Windows list (`SecurityHealth`, `OneDriveSetup`, Edge auto-launchers, generic
/// Squirrel/Google/Electron updater stubs, etc.).
pub fn is_startup_noise(entry_name: &str, name: &str, exe: &str) -> bool {
    let en = entry_name.trim().to_ascii_lowercase();
    let nm = name.trim().to_ascii_lowercase();
    let ex = exe.trim().to_ascii_lowercase();
    let stem = crate::apps::exe_stem(&ex);

    if is_self_startup(entry_name, exe) {
        return true;
    }
    if matches!(
        en.as_str(),
        "securityhealth" | "onedrivesetup" | "onedrive" | "rtkauduservice" | "realtek hd audio universal service"
    ) || en.starts_with("microsoftedgeautolaunch")
        || en.starts_with("googleupdatertask")
        || en.starts_with("electron.app.") && en.contains("updater")
    {
        return true;
    }
    if matches!(
        stem.as_str(),
        "securityhealthsystray" | "onedrivesetup" | "msedgewebview2" | "updater" | "googleupdate" | "jusched" | "ctfmon" | "taskhostw"
    ) {
        return true;
    }
    if ex.contains("\\windows\\system32\\") && matches!(stem.as_str(), "securityhealthsystray" | "rundll32" | "cmd" | "conhost" | "wscript" | "cscript") {
        return true;
    }
    nm.contains("windows security notification") || nm.starts_with("google updater")
}

/// Resolve the crispest icon key for a startup entry:
/// 1. Explicit `.lnk` `IconLocation` if present (and valid file),
/// 2. The resolved `exe` itself when it carries an embedded icon or belongs to a UWP package,
/// 3. For helper/launcher exes without an icon (e.g. `nearby_share_launcher.exe`, `Update.exe`),
///    a sibling main `.exe` in the same folder or `current\` subfolder that has a real icon!
fn resolve_icon_key(exe: &str, shortcut_lnk: Option<&str>) -> String {
    if let Some(lnk) = shortcut_lnk {
        if let Some(ico) = crate::apps::shortcut_icon_path(lnk) {
            if !ico.is_empty() {
                return ico;
            }
        }
    }
    if exe.is_empty() {
        return String::new();
    }
    if crate::apps::package_root(exe).is_some() || crate::apps::has_icon(exe) {
        return exe.to_string();
    }
    // Check sibling `.exe` files in the same folder or `current\` (e.g. `nearby_share_launcher.exe` -> `nearby_share.exe`).
    let path = Path::new(exe);
    let stem_low = crate::apps::exe_stem(exe);
    let base_stem = stem_low
        .trim_end_matches("_launcher")
        .trim_end_matches("launcher")
        .trim_end_matches("_tray")
        .trim_end_matches("tray")
        .trim_end_matches(['-', '_', '.']);
    if let Some(dir) = path.parent() {
        for search_dir in [dir.to_path_buf(), dir.join("current")] {
            let mut fallback = None;
            for entry in std::fs::read_dir(&search_dir).into_iter().flatten().flatten() {
                let cand = entry.path();
                if !cand.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
                    continue;
                }
                let s = cand.to_string_lossy().into_owned();
                if s.eq_ignore_ascii_case(exe) || !crate::apps::has_icon(&s) {
                    continue;
                }
                let cs = crate::apps::exe_stem(&s);
                if cs.contains("unins") || cs == "update" || cs.contains("crashpad") {
                    continue;
                }
                if !base_stem.is_empty() && cs.starts_with(base_stem) {
                    return s;
                }
                if fallback.is_none() {
                    fallback = Some(s);
                }
            }
            if let Some(f) = fallback {
                return f;
            }
        }
    }
    exe.to_string()
}

/// Load a high-DPI icon directly for a `StartupApp` (`64px` default).
pub fn icon(item: &StartupApp, px: i32) -> Option<crate::image::Pixels> {
    let key = if !item.icon_key.is_empty() { item.icon_key.as_str() } else { item.exe.as_str() };
    if key.is_empty() {
        return None;
    }
    crate::apps::icon(key, px)
}

fn user_startup_folder() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs\Startup"))
}

/// Enumerate real user-facing Windows Startup apps (filtering out OS/updater noise by default).
pub fn list() -> Vec<StartupApp> {
    list_all(false)
}

/// Enumerate Windows Startup apps from HKCU/HKLM/WOW6432Node Run, User Startup folder, and UWP
/// StartupTasks. When `include_noise == false`, hides OS/updater clutter (`SecurityHealth`, etc.).
pub fn list_all(include_noise: bool) -> Vec<StartupApp> {
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();

    for (root, run_path, kind) in [
        (HKEY_CURRENT_USER, RUN_KEY, StartupKind::HkcuRun),
        (HKEY_LOCAL_MACHINE, RUN_KEY, StartupKind::HklmRun),
        (HKEY_LOCAL_MACHINE, RUN32_KEY, StartupKind::HklmRun32),
    ] {
        let (app_root, app_path) = kind.approved_location();
        // HKLM Run entries can be toggled either directly in HKLM (if elevated) OR via Windows's
        // per-user `HKCU\...\StartupApproved\Run[32]` override — so every entry is cleanly writable!
        let writable = can_write_key(app_root, app_path) || matches!(kind, StartupKind::HklmRun | StartupKind::HklmRun32);
        for (entry_name, raw_cmd) in enum_reg_strings(root, run_path) {
            let expanded = expand_env(&raw_cmd);
            let mut exe = extract_command_exe(&expanded);
            let mut lnk_src = None;
            if exe.to_ascii_lowercase().ends_with(".lnk") {
                lnk_src = Some(exe.clone());
                if let Some(s) = crate::apps::resolve_shortcut(&exe) {
                    if !s.program.is_empty() {
                        exe = s.program;
                    }
                }
            }
            if is_self_startup(&entry_name, &exe) {
                continue;
            }
            if !exe.is_empty() && exe.contains(":\\") && !Path::new(&exe).exists() {
                continue;
            }
            let name = clean_display_name(&entry_name, &exe);
            if !include_noise && is_startup_noise(&entry_name, &name, &exe) {
                continue;
            }
            let id = format!("{}:{}", kind.prefix(), entry_name);
            if !seen_ids.insert(id.to_ascii_lowercase()) {
                continue;
            }
            let enabled = read_enabled(kind, &entry_name);
            let icon_key = resolve_icon_key(&exe, lnk_src.as_deref());
            out.push(StartupApp { id, entry_name, name, command: raw_cmd, exe, icon_key, kind, enabled, writable });
        }
    }

    if let Some(folder) = user_startup_folder() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let entry_name = entry.file_name().to_string_lossy().into_owned();
            if entry_name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let full = path.to_string_lossy().into_owned();
            let is_lnk = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
            let exe = if is_lnk {
                crate::apps::resolve_shortcut(&full).map(|s| s.program).filter(|p| !p.is_empty()).unwrap_or_else(|| full.clone())
            } else {
                full.clone()
            };
            let name = clean_display_name(&entry_name, &exe);
            if !include_noise && is_startup_noise(&entry_name, &name, &exe) {
                continue;
            }
            let id = format!("{}:{entry_name}", StartupKind::UserFolder.prefix());
            if !seen_ids.insert(id.to_ascii_lowercase()) {
                continue;
            }
            let enabled = read_enabled(StartupKind::UserFolder, &entry_name);
            let icon_key = resolve_icon_key(&exe, is_lnk.then_some(full.as_str()));
            out.push(StartupApp {
                id,
                entry_name,
                name,
                command: full,
                exe,
                icon_key,
                kind: StartupKind::UserFolder,
                enabled,
                writable: true,
            });
        }
    }

    // Also include packaged UWP/MSIX apps with declared StartupTasks.
    const SYS_APP_DATA: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
    for family in crate::util::reg_keys(HKEY_CURRENT_USER, SYS_APP_DATA) {
        let base = format!("{SYS_APP_DATA}\\{family}");
        let mut family_added = false;
        for sub in crate::util::reg_keys(HKEY_CURRENT_USER, &base) {
            let task_key = format!("{base}\\{sub}");
            let Some(state) = crate::util::reg_u32(HKEY_CURRENT_USER, &task_key, "State") else { continue };
            // Valid StartupTask states: 0=Disabled, 1=DisabledByUser, 2=Enabled, 3=DisabledByPolicy, 4=EnabledByPolicy
            if state > 4 {
                continue;
            }
            // Skip duplicate sub-agents from the same UWP package (e.g. AsusMouseAgent + AsusPenAgent).
            if family_added {
                continue;
            }
            let aumid = format!("{family}!App");
            let name = {
                let s = crate::apps::sender_name(&aumid);
                if !s.is_empty() {
                    s
                } else if let Some(m) = crate::apps::package_display_name(&aumid) {
                    m
                } else {
                    let raw = family.split('_').next().unwrap_or(&family);
                    raw.rsplit('.').next().unwrap_or(raw).to_string()
                }
            };
            if !include_noise && is_startup_noise(&sub, &name, &family) {
                continue;
            }
            let entry_name = format!("{family}\\{sub}");
            let id = format!("{}:{entry_name}", StartupKind::UwpPackage.prefix());
            if !seen_ids.insert(id.to_ascii_lowercase()) {
                continue;
            }
            family_added = true;
            let enabled = state == 2 || state == 4;
            let writable = state != 3 && state != 4;
            out.push(StartupApp {
                id,
                entry_name,
                name,
                command: task_key,
                exe: String::new(),
                icon_key: aumid,
                kind: StartupKind::UwpPackage,
                enabled,
                writable,
            });
        }
    }

    out.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()).then(a.id.cmp(&b.id)));
    out
}

/// Enable (`02 00 ...`) or disable (`03 00 ...`) a startup entry in Windows `StartupApproved`
/// (or update `State` DWORD for UWP StartupTask entries: `2` = Enabled, `0` = DisabledByUser).
/// Verifies readback after writing so callers get an honest `bool`.
pub fn set_enabled(item: &StartupApp, enabled: bool) -> bool {
    if item.entry_name.is_empty() {
        return false;
    }
    if item.kind == StartupKind::UwpPackage {
        if item.command.is_empty() {
            return false;
        }
        // Windows UWP StartupTask states:
        // 0 = Disabled, 1 = DisabledByUser, 2 = Enabled, 3 = DisabledByPolicy, 4 = EnabledByPolicy.
        // Windows Settings & Task Manager write `State = 2` (Enabled) or `0` (Disabled) and
        // `UserEnabledStartupOnce = 1` when enabled.
        let state = if enabled { 2u32 } else { 0u32 };
        if crate::util::reg_set_u32(HKEY_CURRENT_USER, &item.command, "State", state).is_err() {
            return false;
        }
        if enabled {
            let _ = crate::util::reg_set_u32(HKEY_CURRENT_USER, &item.command, "UserEnabledStartupOnce", 1);
        }
        return crate::util::reg_u32(HKEY_CURRENT_USER, &item.command, "State") == Some(state);
    }
    let (root, path) = item.kind.approved_location();
    if write_approved(root, path, &item.entry_name, enabled) {
        // If HKLM succeeded, clear any stale HKCU override so readback stays consistent.
        if root == HKEY_LOCAL_MACHINE {
            crate::util::reg_delete(HKEY_CURRENT_USER, path, &item.entry_name);
        }
        return true;
    }
    // Unelevated fallback for HKLM Run / Run32: write per-user override under HKCU StartupApproved.
    if root == HKEY_LOCAL_MACHINE {
        return write_approved(HKEY_CURRENT_USER, path, &item.entry_name, enabled);
    }
    false
}

/// Open Windows Settings -> Apps -> Startup.
pub fn open_startup_settings() -> bool {
    crate::util::open("ms-settings:startupapps")
}

/// Open Windows Task Manager.
pub fn open_task_manager() -> bool {
    crate::util::open("taskmgr.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_startup_approved_flags_accurately() {
        assert!(parse_approved_bytes(None));
        assert!(parse_approved_bytes(Some(&[])));
        assert!(parse_approved_bytes(Some(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        assert!(parse_approved_bytes(Some(&[0x06, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        assert!(!parse_approved_bytes(Some(&[0x03, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8])));
        assert!(!parse_approved_bytes(Some(&[0x07, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        assert!(!parse_approved_bytes(Some(&[0x01, 0, 0, 0])));
    }

    #[test]
    fn builds_valid_twelve_byte_approved_payloads() {
        let on = build_approved_bytes(true, 0x1234_5678_9ABC_DEF0);
        assert_eq!(on, [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(parse_approved_bytes(Some(&on)));

        let off = build_approved_bytes(false, 0x01DB_1234_5678_9ABC);
        assert_eq!(&off[..4], &[0x03, 0, 0, 0]);
        assert_eq!(u64::from_le_bytes(off[4..12].try_into().unwrap()), 0x01DB_1234_5678_9ABC);
        assert!(!parse_approved_bytes(Some(&off)));
    }

    #[test]
    fn extracts_exe_from_quoted_and_unquoted_run_commands() {
        assert_eq!(
            extract_command_exe(r#""C:\Users\Mauren\AppData\Local\Programs\Canva\Canva.exe" --start-availability-check-agent"#),
            r"C:\Users\Mauren\AppData\Local\Programs\Canva\Canva.exe"
        );
        assert_eq!(
            extract_command_exe(r"C:\Program Files\OpenVPN\bin\openvpn-gui.exe"),
            r"C:\Program Files\OpenVPN\bin\openvpn-gui.exe"
        );
        assert_eq!(
            extract_command_exe(r"C:\Program Files\Cloudflare\Cloudflare WARP\Cloudflare WARP.exe --minimized"),
            r"C:\Program Files\Cloudflare\Cloudflare WARP\Cloudflare WARP.exe"
        );
        assert_eq!(extract_command_exe(""), "");
    }

    #[test]
    fn skips_smooth_self_startup_entries() {
        assert!(is_self_startup("Smooth", r"C:\Users\Me\AppData\Local\Smooth\smooth.exe"));
        assert!(is_self_startup("CustomName", r"C:\Apps\Smooth\Smooth.exe"));
        assert!(!is_self_startup("Hyperbox", r"C:\Users\Me\AppData\Local\Hyperbox\current\hyperbox.exe"));
        assert!(is_startup_noise("SecurityHealth", "Windows Security notification icon", r"C:\Windows\System32\SecurityHealthSystray.exe"));
        assert!(is_startup_noise("OneDriveSetup", "OneDrive Setup", r"C:\Windows\SysWOW64\OneDriveSetup.exe"));
        assert!(is_startup_noise("MicrosoftEdgeAutoLaunch_ABC", "Microsoft Edge", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"));
        assert!(is_startup_noise("GoogleUpdaterTaskUser160", "Google Updater (x64)", r"C:\Users\Me\AppData\Local\Google\GoogleUpdater\updater.exe"));
        assert!(!is_startup_noise("email.hyperbox.Hyperbox", "Hyperbox", r"C:\Users\Me\AppData\Local\Hyperbox\current\hyperbox.exe"));
        assert!(!is_startup_noise("ZapFast", "ZapFast", r"C:\Users\Me\AppData\Local\Programs\ZapFast\zapfast.exe"));
    }

    #[test]
    fn set_enabled_roundtrips_uwp_and_approved_registry_keys_cleanly() {
        let test_sub = format!(r"Software\SmoothStartupTest_{}", std::process::id());
        // Clean up before & after to leave zero registry traces.
        crate::util::reg_delete_tree(HKEY_CURRENT_USER, &test_sub);

        // 1. Test UWP StartupTask state roundtrip (`2` = Enabled, `0` = Disabled).
        let uwp_item = StartupApp {
            id: "uwp:TestPkg\\Task".into(),
            entry_name: "TestPkg\\Task".into(),
            name: "Test UWP".into(),
            command: test_sub.clone(),
            exe: String::new(),
            icon_key: String::new(),
            kind: StartupKind::UwpPackage,
            enabled: false,
            writable: true,
        };
        assert!(set_enabled(&uwp_item, true));
        assert_eq!(crate::util::reg_u32(HKEY_CURRENT_USER, &test_sub, "State"), Some(2));
        assert!(set_enabled(&uwp_item, false));
        assert_eq!(crate::util::reg_u32(HKEY_CURRENT_USER, &test_sub, "State"), Some(0));

        // 2. Test 12-byte StartupApproved write + readback helper on isolated key.
        assert!(write_approved(HKEY_CURRENT_USER, &test_sub, "DemoEntry", false));
        assert!(!parse_approved_bytes(reg_bytes(HKEY_CURRENT_USER, &test_sub, "DemoEntry").as_deref()));
        assert!(write_approved(HKEY_CURRENT_USER, &test_sub, "DemoEntry", true));
        assert!(parse_approved_bytes(reg_bytes(HKEY_CURRENT_USER, &test_sub, "DemoEntry").as_deref()));

        crate::util::reg_delete_tree(HKEY_CURRENT_USER, &test_sub);
    }
}
