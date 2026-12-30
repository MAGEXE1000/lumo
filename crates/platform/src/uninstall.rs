//! On-demand App Uninstaller & Force Uninstaller with Restart Manager lock detection,
//! strict app-owned remnant scanning, Recycle Bin default deletion, and one-shot UAC
//! `--uninstall-helper <job.json>` elevation so `smooth.exe` stays unelevated, 1 process,
//! and `< 20 MB` at idle.
use crate::apps::{self, App};
use crate::util::{process_path, reg_delete, reg_delete_tree, reg_text, text};
use crate::Post;
use lumo_core::removal::{self, Entry, Remove};
use std::collections::HashSet;
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_MORE_DATA, FILETIME, HWND, LPARAM, MAX_PATH, WPARAM};
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
use windows::Win32::System::Registry::{RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};
use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::Shell::{ShellExecuteExW, SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_HIDE, WM_CLOSE};

// ---------------------------------------------------------------------------
// Restart Manager FFI (`rstrtmgr.dll`) — zero extra crate deps.
// ---------------------------------------------------------------------------

const CCH_RM_MAX_APP_NAME: usize = 255;
const CCH_RM_MAX_SVC_NAME: usize = 63;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct RmUniqueProcess {
    pub(crate) dw_process_id: u32,
    pub(crate) process_start_time: FILETIME,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct RmProcessInfo {
    pub(crate) process: RmUniqueProcess,
    pub(crate) str_app_name: [u16; CCH_RM_MAX_APP_NAME + 1],
    pub(crate) str_service_short_name: [u16; CCH_RM_MAX_SVC_NAME + 1],
    pub(crate) application_type: u32,
    pub(crate) app_status: u32,
    pub(crate) ts_session_id: u32,
    pub(crate) b_restartable: i32,
}

impl Default for RmProcessInfo {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[link(name = "rstrtmgr", kind = "raw-dylib")]
extern "system" {
    pub(crate) fn RmStartSession(session_handle: *mut u32, session_flags: u32, session_key: *mut u16) -> u32;
    pub(crate) fn RmRegisterResources(
        session_handle: u32,
        n_files: u32,
        rgs_file_names: *const *const u16,
        n_applications: u32,
        rg_applications: *const c_void,
        n_services: u32,
        rgs_service_names: *const *const u16,
    ) -> u32;
    pub(crate) fn RmGetList(
        session_handle: u32,
        pn_proc_info_needed: *mut u32,
        pn_proc_info: *mut u32,
        rg_affected_apps: *mut RmProcessInfo,
        lpdw_reboot_reasons: *mut u32,
    ) -> u32;
    pub(crate) fn RmEndSession(session_handle: u32) -> u32;
}

// ---------------------------------------------------------------------------
// Public Types
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemnantKind {
    InstallDir,
    AppData,
    ProgramData,
    Shortcut,
    RegistryKey,
    StartupValue,
}

impl RemnantKind {
    fn as_str(self) -> &'static str {
        match self {
            RemnantKind::InstallDir => "install_dir",
            RemnantKind::AppData => "app_data",
            RemnantKind::ProgramData => "program_data",
            RemnantKind::Shortcut => "shortcut",
            RemnantKind::RegistryKey => "registry_key",
            RemnantKind::StartupValue => "startup_value",
        }
    }

    fn from_str(s: &str) -> Option<Self> {
        match s {
            "install_dir" => Some(RemnantKind::InstallDir),
            "app_data" => Some(RemnantKind::AppData),
            "program_data" => Some(RemnantKind::ProgramData),
            "shortcut" => Some(RemnantKind::Shortcut),
            "registry_key" => Some(RemnantKind::RegistryKey),
            "startup_value" => Some(RemnantKind::StartupValue),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remnant {
    pub kind: RemnantKind,
    /// Filesystem path OR registry descriptor (`HKCU\...`, `HKLM\...`, or `HKCU\...::ValueName`).
    pub path: String,
    pub bytes: u64,
    pub selected: bool,
    pub needs_elevation: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockingProcess {
    pub pid: u32,
    pub name: String,
    pub exe: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UninstallPlan {
    pub app_id: String,
    pub app_name: String,
    pub remove: Remove,
    /// Quiet/silent command derived from `QuietUninstallString` or MSI/NSIS/Inno heuristics.
    pub quiet_command: Option<String>,
    pub install_dir: Option<String>,
    pub locking_procs: Vec<LockingProcess>,
    pub remnants: Vec<Remnant>,
    pub total_bytes: u64,
    pub needs_elevation: bool,
    pub is_protected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UninstallJob {
    pub app_id: String,
    pub app_name: String,
    pub remove: Remove,
    pub quiet_command: Option<String>,
    /// `true` = Force Uninstall (kill locking procs + direct removal fallback if native uninstaller fails).
    pub force: bool,
    /// `true` = move file remnants to Windows Recycle Bin (`FOF_ALLOWUNDO`, default); `false` = permanent delete.
    pub recycle_bin: bool,
    pub locking_pids: Vec<u32>,
    pub remnants: Vec<Remnant>,
    pub needs_elevation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UninstallStage {
    Inspecting,
    ClosingProcesses,
    RunningUninstaller,
    CleaningRemnants,
    Elevating,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UninstallReport {
    pub app_id: String,
    pub ok: bool,
    pub removed_count: usize,
    pub freed_bytes: u64,
    pub scheduled_reboot: usize,
    pub cancelled: bool,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UninstallEvent {
    Plan(UninstallPlan),
    Progress { app_id: String, stage: UninstallStage, detail: String },
    Finished(UninstallReport),
}

// ---------------------------------------------------------------------------
// Ironclad Safety Denylist — NEVER delete system, root, user profile, or Smooth dirs.
// ---------------------------------------------------------------------------

fn norm(p: &str) -> String {
    apps::normalize_path(p)
}

/// Returns `true` ONLY when `path` is a strictly safe, app-owned deletion target.
/// Rejects drive roots, `Windows`, `System32`, `Program Files`, `ProgramData`, `Users`,
/// `%USERPROFILE%`, `%APPDATA%`, `%LOCALAPPDATA%`, Desktop/Documents/Downloads, Start Menu roots,
/// and Smooth's own executable or data directory.
pub fn is_safe_delete_path(path: &str) -> bool {
    let n = norm(path);
    if n.len() < 4 || n.as_bytes().get(1) != Some(&b':') || n.as_bytes().get(2) != Some(&b'\\') {
        return false;
    }
    if n.contains("..\\") || n.contains("\\..") || n.ends_with("\\..") {
        return false;
    }

    // Never touch Smooth itself or Smooth's data directory.
    let smooth_data = norm(&crate::util::data_dir().to_string_lossy());
    if !smooth_data.is_empty() && (n == smooth_data || n.starts_with(&format!("{smooth_data}\\")) || smooth_data.starts_with(&format!("{n}\\"))) {
        return false;
    }
    if let Ok(exe) = std::env::current_exe() {
        let exe_n = norm(&exe.to_string_lossy());
        if n == exe_n {
            return false;
        }
        if let Some(dir) = exe.parent() {
            let dir_n = norm(&dir.to_string_lossy());
            if !dir_n.is_empty() && (n == dir_n || dir_n.starts_with(&format!("{n}\\"))) {
                return false;
            }
        }
    }

    let parts: Vec<&str> = n.split('\\').filter(|s| !s.is_empty()).collect();
    // Drive root (`c:`) or single top-level dir (`c:\windows`, `c:\users`, `c:\program files`, etc.)
    if parts.len() < 3 {
        return false;
    }

    let top = parts[1];
    if matches!(
        top,
        "windows" | "$recycle.bin" | "system volume information" | "recovery" | "perflogs" | "boot" | "efi"
    ) {
        return false;
    }

    // Exact shared roots that must NEVER be deleted themselves:
    const FORBIDDEN_EXACT_SUFFIXES: &[&str] = &[
        "\\program files",
        "\\program files (x86)",
        "\\program files\\common files",
        "\\program files (x86)\\common files",
        "\\program files\\windowsapps",
        "\\programdata",
        "\\programdata\\microsoft",
        "\\programdata\\microsoft\\windows",
        "\\programdata\\microsoft\\windows\\start menu",
        "\\programdata\\microsoft\\windows\\start menu\\programs",
        "\\users",
        "\\users\\public",
        "\\users\\public\\desktop",
        "\\users\\default",
    ];
    let after_drive = &n[2..];
    if FORBIDDEN_EXACT_SUFFIXES.contains(&after_drive) {
        return false;
    }

    // Protect user profile roots & standard user folders (`C:\Users\<name>`, AppData, Local, Roaming, Desktop, Documents, Downloads, etc.).
    if top == "users" {
        if parts.len() <= 3 {
            // `C:\Users\<name>`
            return false;
        }
        if parts.len() == 4 {
            // `C:\Users\<name>\<Desktop|Documents|Downloads|AppData|Pictures|Videos|Music|OneDrive|...>`
            if matches!(
                parts[3],
                "appdata"
                    | "desktop"
                    | "documents"
                    | "downloads"
                    | "pictures"
                    | "videos"
                    | "music"
                    | "favorites"
                    | "contacts"
                    | "links"
                    | "searches"
                    | "saved games"
                    | "onedrive"
                    | ".ssh"
                    | ".config"
                    | ".cargo"
                    | ".rustup"
            ) {
                return false;
            }
        }
        if parts.len() >= 5 && parts[3] == "appdata" {
            if parts.len() == 5 {
                // `AppData\Local`, `AppData\Roaming`, `AppData\LocalLow`
                return false;
            }
            // Protect `AppData\Local\Programs`, `AppData\Local\Temp`, `AppData\Local\Microsoft`, `AppData\Roaming\Microsoft`, Start Menu roots.
            if parts.len() == 6
                && matches!(
                    parts[5],
                    "programs" | "temp" | "microsoft" | "packages" | "windows" | "common"
                )
            {
                return false;
            }
            if after_drive.ends_with("\\start menu")
                || after_drive.ends_with("\\start menu\\programs")
                || after_drive.ends_with("\\start menu\\programs\\startup")
            {
                return false;
            }
        }
    }

    // Protect top-level shared folders directly under Program Files (`Microsoft`, `WindowsPowerShell`, `Common Files`, etc.).
    if matches!(top, "program files" | "program files (x86)")
        && parts.len() == 3
        && matches!(
            parts[2],
            "common files"
                | "windowsapps"
                | "windows defender"
                | "windows defender advanced threat protection"
                | "windows mail"
                | "windows media player"
                | "windows nt"
                | "windows photo viewer"
                | "windows portable devices"
                | "windows security"
                | "windowspowershell"
                | "internet explorer"
                | "msbuild"
                | "dotnet"
                | "microsoft"
                | "microsoft.net"
                | "reference assemblies"
        )
    {
        return false;
    }

    // Protect top-level `ProgramData\Microsoft` / `Package Cache` / `Windows`.
    if top == "programdata"
        && parts.len() == 3
        && matches!(parts[2], "microsoft" | "package cache" | "windows" | "regid.1991-06.com.microsoft")
    {
        return false;
    }

    // Never allow deleting a `.exe` inside `Windows` or top-level system dirs.
    if n.contains("\\windows\\system32\\") || n.contains("\\windows\\syswow64\\") {
        return false;
    }

    true
}

/// Returns `true` ONLY when `reg_spec` points to a specific app Uninstall subkey or Run value
/// (never an entire root like `...\Uninstall` or `...\Run`).
pub fn is_safe_registry_target(reg_spec: &str) -> bool {
    let low = reg_spec.trim().to_ascii_lowercase();
    if let Some((key, val)) = low.split_once("::") {
        if val.trim().is_empty() {
            return false;
        }
        return key.ends_with(r"\software\microsoft\windows\currentversion\run")
            || key.ends_with(r"\software\wow6432node\microsoft\windows\currentversion\run")
            || key.ends_with(r"\software\microsoft\windows\currentversion\explorer\startupapproved\run")
            || key.ends_with(r"\software\microsoft\windows\currentversion\explorer\startupapproved\run32");
    }
    for prefix in [
        r"hkcu\software\microsoft\windows\currentversion\uninstall\",
        r"hklm\software\microsoft\windows\currentversion\uninstall\",
        r"hklm\software\wow6432node\microsoft\windows\currentversion\uninstall\",
    ] {
        if let Some(sub) = low.strip_prefix(prefix) {
            return !sub.is_empty() && !sub.contains('\\');
        }
    }
    false
}

fn path_needs_elevation(path: &str) -> bool {
    let n = norm(path);
    n.contains("\\program files\\")
        || n.contains("\\program files (x86)\\")
        || n.contains("\\programdata\\")
        || n.starts_with("hklm\\")
}

// ---------------------------------------------------------------------------
// Quiet / Silent Uninstall Command Builder (MSI, NSIS, Inno, Squirrel, WiX)
// ---------------------------------------------------------------------------

const UNINSTALL_ROOTS: [(HKEY, &str, &str); 3] = [
    (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", "HKLM"),
    (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall", "HKLM"),
    (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", "HKCU"),
];

fn entry_registry_info(e: &Entry) -> Option<(HKEY, String, String)> {
    let idx: usize = e.key.get(..1)?.parse().ok()?;
    let (root, base, hive_name) = UNINSTALL_ROOTS.get(idx)?;
    let sub = &e.key[1..];
    Some((*root, format!("{base}\\{sub}"), format!("{hive_name}\\{base}\\{sub}")))
}

/// Derive a clean silent uninstall command from `QuietUninstallString` or `UninstallString`
/// covering MSI (`msiexec /x {GUID} /qn /norestart`), Inno Setup (`/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`),
/// NSIS (`/S`), Squirrel (`--uninstall -s`), and WiX Burn (`/uninstall /quiet /norestart`).
pub fn build_quiet_command(quiet_str: &str, uninstall_str: &str) -> Option<String> {
    let q = quiet_str.trim();
    if !q.is_empty() {
        let low = q.to_ascii_lowercase();
        if low.contains("msiexec") {
            let mut cmd = removal::msi(q);
            if !low.contains("/qn") && !low.contains("/quiet") {
                cmd.push_str(" /qn /norestart");
            }
            return Some(cmd);
        }
        return Some(q.to_string());
    }
    let u = uninstall_str.trim();
    if u.is_empty() {
        return None;
    }
    let low = u.to_ascii_lowercase();
    if low.contains("msiexec") {
        let mut cmd = removal::msi(u);
        if !low.contains("/qn") && !low.contains("/quiet") {
            cmd.push_str(" /qn /norestart");
        }
        return Some(cmd);
    }
    if low.contains("unins00") {
        // Inno Setup
        return Some(format!("{u} /VERYSILENT /SUPPRESSMSGBOXES /NORESTART"));
    }
    if low.contains("update.exe") && low.contains("--uninstall") {
        // Squirrel / Electron (Discord, Slack, etc.)
        if low.contains(" -s") || low.ends_with("-s") {
            return Some(u.to_string());
        }
        return Some(format!("{u} -s"));
    }
    if low.contains("uninstall.exe") || low.contains("uninst.exe") {
        // NSIS standard uninstaller
        if low.contains(" /s") {
            return Some(u.to_string());
        }
        return Some(format!("{u} /S"));
    }
    None
}

// ---------------------------------------------------------------------------
// Restart Manager Lock Detection
// ---------------------------------------------------------------------------

/// Detect running processes currently locking files inside `dir` (up to 64 files sampled).
pub fn find_locking_processes(dir: &Path, target_exe: &str) -> Vec<LockingProcess> {
    let mut files: Vec<Vec<u16>> = Vec::new();
    let self_pid = unsafe { GetCurrentProcessId() };

    if !target_exe.is_empty() && Path::new(target_exe).is_file() {
        files.push(target_exe.encode_utf16().chain([0]).collect());
    }
    if dir.is_dir() {
        collect_sample_files(dir, &mut files, 64, 3);
    }

    let mut found: Vec<LockingProcess> = Vec::new();
    let mut seen_pids: HashSet<u32> = HashSet::new();

    if !files.is_empty() {
        let mut session = 0u32;
        let mut key = [0u16; 64];
        let st = unsafe { RmStartSession(&mut session, 0, key.as_mut_ptr()) };
        if st == 0 {
            let ptrs: Vec<*const u16> = files.iter().map(|w| w.as_ptr()).collect();
            let reg_st = unsafe {
                RmRegisterResources(
                    session,
                    ptrs.len() as u32,
                    ptrs.as_ptr(),
                    0,
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                )
            };
            if reg_st == 0 {
                let mut needed = 0u32;
                let mut count = 0u32;
                let mut reboot = 0u32;
                let st1 = unsafe { RmGetList(session, &mut needed, &mut count, std::ptr::null_mut(), &mut reboot) };
                if (st1 == ERROR_MORE_DATA.0 || st1 == 0) && needed > 0 {
                    let mut infos = vec![RmProcessInfo::default(); needed.min(64) as usize];
                    count = infos.len() as u32;
                    let st2 = unsafe { RmGetList(session, &mut needed, &mut count, infos.as_mut_ptr(), &mut reboot) };
                    if st2 == 0 {
                        for info in &infos[..count as usize] {
                            let pid = info.process.dw_process_id;
                            if pid == 0 || pid == self_pid || crate::wins::is_shell(pid) || !seen_pids.insert(pid) {
                                continue;
                            }
                            let exe = process_path(pid).unwrap_or_default();
                            let name = text(&info.str_app_name);
                            let display = if name.is_empty() { apps::exe_stem(&exe) } else { name };
                            found.push(LockingProcess { pid, name: display, exe });
                        }
                    }
                }
            }
            unsafe {
                let _ = RmEndSession(session);
            }
        }
    }

    // Also include any open user window whose executable lives inside `dir` or matches `target_exe`.
    let dir_norm = norm(&dir.to_string_lossy());
    let target_norm = norm(target_exe);
    for w in crate::wins::Lister::default().list() {
        if w.pid == 0 || w.pid == self_pid || crate::wins::is_shell(w.pid) || !seen_pids.insert(w.pid) {
            continue;
        }
        let we = norm(&w.exe);
        let in_dir = !dir_norm.is_empty() && we.starts_with(&format!("{dir_norm}\\"));
        let same_exe = !target_norm.is_empty() && we == target_norm;
        if in_dir || same_exe {
            found.push(LockingProcess {
                pid: w.pid,
                name: apps::exe_stem(&w.exe),
                exe: w.exe,
            });
        }
    }

    found
}

fn collect_sample_files(dir: &Path, out: &mut Vec<Vec<u16>>, cap: usize, depth: u8) {
    if depth == 0 || out.len() >= cap {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        if out.len() >= cap {
            break;
        }
        let p = entry.path();
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
                if matches!(ext.as_str(), "exe" | "dll" | "pak" | "asar" | "db" | "sqlite" | "node" | "pyd") {
                    out.push(p.to_string_lossy().encode_utf16().chain([0]).collect());
                }
            } else if meta.is_dir() && depth > 1 {
                collect_sample_files(&p, out, cap, depth - 1);
            }
        }
    }
}

fn dir_size_capped(path: &Path, max_entries: usize) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return 0;
    }
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    let mut visited = 0usize;
    while let Some(cur) = stack.pop() {
        let Ok(rd) = fs::read_dir(cur) else { continue };
        for entry in rd.flatten() {
            visited += 1;
            if visited > max_entries {
                return total;
            }
            let Ok(m) = entry.metadata() else { continue };
            if m.is_file() {
                total = total.saturating_add(m.len());
            } else if m.is_dir() && !m.file_type().is_symlink() {
                stack.push(entry.path());
            }
        }
    }
    total
}

// ---------------------------------------------------------------------------
// Strict App-Owned Remnant Scanner
// ---------------------------------------------------------------------------

fn app_folder_candidates(app: &App, install_dir: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut push_name = |raw: &str| {
        let trimmed = raw.trim();
        if trimmed.len() >= 3
            && !matches!(
                trimmed.to_ascii_lowercase().as_str(),
                "app" | "bin" | "win" | "data" | "temp" | "local" | "roaming" | "common" | "windows" | "microsoft" | "programs" | "application" | "update"
            )
            && !names.iter().any(|n| n.eq_ignore_ascii_case(trimmed))
        {
            names.push(trimmed.to_string());
        }
    };

    push_name(&app.name);
    if !app.target.is_empty() {
        let stem = apps::exe_stem(&app.target);
        if stem.len() >= 3 {
            push_name(&stem);
        }
    }
    if let Some(dir) = install_dir {
        if let Some(leaf) = Path::new(dir).file_name().and_then(|s| s.to_str()) {
            push_name(leaf);
        }
    }
    names
}

fn resolve_install_dir(app: &App) -> Option<String> {
    if let Remove::Entry(e) = &app.remove {
        let p = e.place.trim().trim_matches('"');
        if !p.is_empty() && is_safe_delete_path(p) && Path::new(p).is_dir() {
            return Some(p.to_string());
        }
    }
    if !app.place.trim().is_empty() && is_safe_delete_path(&app.place) && Path::new(&app.place).is_dir() {
        return Some(app.place.clone());
    }
    if !app.target.trim().is_empty() {
        if let Some(parent) = Path::new(&app.target).parent() {
            let mut dir = parent.to_path_buf();
            // Electron/Squirrel apps live in `<AppDir>\app-1.0.x\App.exe` or `<AppDir>\Application\app.exe`.
            if let Some(leaf) = dir.file_name().and_then(|s| s.to_str()) {
                let low = leaf.to_ascii_lowercase();
                if low == "bin" || low == "application" || low.starts_with("app-") {
                    if let Some(up) = dir.parent() {
                        let up_s = up.to_string_lossy().into_owned();
                        if is_safe_delete_path(&up_s) {
                            dir = up.to_path_buf();
                        }
                    }
                }
            }
            let s = dir.to_string_lossy().into_owned();
            if is_safe_delete_path(&s) && dir.is_dir() {
                return Some(s);
            }
        }
    }
    None
}

fn scan_shortcuts_for_app(app: &App, install_dir: Option<&str>) -> Vec<String> {
    let mut dirs = Vec::new();
    if let Some(ad) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(&ad).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Some(pd) = std::env::var_os("ProgramData") {
        dirs.push(PathBuf::from(&pd).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Some(up) = std::env::var_os("USERPROFILE") {
        dirs.push(PathBuf::from(&up).join("Desktop"));
    }
    if let Some(pub_dir) = std::env::var_os("PUBLIC") {
        dirs.push(PathBuf::from(&pub_dir).join("Desktop"));
    }

    let target_norm = norm(&app.target);
    let dir_norm = install_dir.map(norm).unwrap_or_default();
    let mut hits = Vec::new();

    for root in dirs {
        scan_lnk_dir(&root, 2, &target_norm, &dir_norm, &app.id, &mut hits);
    }
    hits
}

fn scan_lnk_dir(dir: &Path, depth: u8, target_norm: &str, dir_norm: &str, app_id: &str, out: &mut Vec<String>) {
    if depth == 0 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(m) = entry.metadata() else { continue };
        if m.is_dir() && depth > 1 {
            scan_lnk_dir(&p, depth - 1, target_norm, dir_norm, app_id, out);
        } else if m.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            let p_str = p.to_string_lossy().into_owned();
            if let Some(sc) = apps::resolve_shortcut(&p_str) {
                let sc_target = norm(&sc.program);
                let target_match = !target_norm.is_empty() && sc_target == target_norm;
                let dir_match = !dir_norm.is_empty() && sc_target.starts_with(&format!("{dir_norm}\\"));
                let aumid_match = !app_id.is_empty() && !sc.id.is_empty() && sc.id.eq_ignore_ascii_case(app_id);
                if (target_match || dir_match || aumid_match) && is_safe_delete_path(&p_str) {
                    out.push(p_str);
                }
            }
        }
    }
}

fn scan_startup_values_for_app(app: &App, install_dir: Option<&str>) -> Vec<(String, bool)> {
    let target_norm = norm(&app.target);
    let dir_norm = install_dir.map(norm).unwrap_or_default();
    let stem = apps::exe_stem(&app.target);
    let mut out = Vec::new();
    let roots = [
        (HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run", "HKCU", false),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", "HKLM", true),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", "HKLM", true),
    ];
    for (root, path, hive, elevated) in roots {
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key).is_err() {
                continue;
            }
            let mut idx = 0u32;
            loop {
                let mut name_buf = [0u16; MAX_PATH as usize];
                let mut name_len = name_buf.len() as u32;
                let mut data_buf = [0u8; 2048];
                let mut data_len = data_buf.len() as u32;
                let mut kind = 0u32;
                let st = RegEnumValueW(
                    key,
                    idx,
                    Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
                    &mut name_len,
                    None,
                    Some(&mut kind),
                    Some(data_buf.as_mut_ptr()),
                    Some(&mut data_len),
                );
                if st.is_err() {
                    break;
                }
                idx += 1;
                let val_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                let raw_cmd = if data_len >= 2 {
                    let words: Vec<u16> = data_buf[..data_len as usize].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
                    text(&words)
                } else {
                    String::new()
                };
                let cmd_norm = norm(&raw_cmd);
                let hit = (!target_norm.is_empty() && cmd_norm.contains(&target_norm))
                    || (!dir_norm.is_empty() && cmd_norm.contains(&dir_norm))
                    || (stem.len() >= 4 && apps::exe_stem(&raw_cmd) == stem);
                if hit {
                    let spec = format!("{hive}\\{path}::{val_name}");
                    if is_safe_registry_target(&spec) {
                        out.push((spec, elevated));
                    }
                }
            }
            let _ = RegCloseKey(key);
        }
    }
    out
}

/// Inspect an installed [`App`] and produce a full [`UninstallPlan`] (silent uninstall command,
/// locking processes via Restart Manager, strict app-owned remnants with byte sizes, and
/// whether UAC elevation is needed).
pub fn inspect(app: &App) -> UninstallPlan {
    let install_dir = resolve_install_dir(app);
    let mut quiet_command = None;
    let mut remnants: Vec<Remnant> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_remnant = |kind: RemnantKind, path: String, bytes: u64, needs_elevation: bool| {
        let key = norm(&path);
        if seen.insert(key) {
            remnants.push(Remnant { kind, path, bytes, selected: true, needs_elevation });
        }
    };

    if let Remove::Entry(e) = &app.remove {
        if let Some((root, sub_path, full_spec)) = entry_registry_info(e) {
            let quiet = reg_text(root, &sub_path, "QuietUninstallString").unwrap_or_default();
            quiet_command = build_quiet_command(&quiet, &e.command);
            if is_safe_registry_target(&full_spec) {
                push_remnant(RemnantKind::RegistryKey, full_spec.clone(), 0, path_needs_elevation(&full_spec));
            }
        } else {
            quiet_command = build_quiet_command("", &e.command);
        }
    }

    if let Some(dir) = &install_dir {
        if is_safe_delete_path(dir) {
            let p = Path::new(dir);
            let bytes = dir_size_capped(p, 4000);
            push_remnant(RemnantKind::InstallDir, dir.clone(), bytes, path_needs_elevation(dir));
        }
    }

    // Scan `%LOCALAPPDATA%\<App>`, `%APPDATA%\<App>`, `%PROGRAMDATA%\<App>` strictly for exact app-owned subfolders.
    let candidates = app_folder_candidates(app, install_dir.as_deref());
    let data_roots: [(&str, RemnantKind); 3] = [
        ("LOCALAPPDATA", RemnantKind::AppData),
        ("APPDATA", RemnantKind::AppData),
        ("ProgramData", RemnantKind::ProgramData),
    ];
    for (env_var, kind) in data_roots {
        let Some(base) = std::env::var_os(env_var) else { continue };
        let base_path = PathBuf::from(base);
        for name in &candidates {
            let p = base_path.join(name);
            if p.is_dir() {
                let s = p.to_string_lossy().into_owned();
                if is_safe_delete_path(&s) {
                    let bytes = dir_size_capped(&p, 2500);
                    push_remnant(kind, s.clone(), bytes, path_needs_elevation(&s));
                }
            }
        }
    }

    for lnk in scan_shortcuts_for_app(app, install_dir.as_deref()) {
        let bytes = fs::metadata(&lnk).map_or(0, |m| m.len());
        push_remnant(RemnantKind::Shortcut, lnk.clone(), bytes, path_needs_elevation(&lnk));
    }

    for (spec, elevated) in scan_startup_values_for_app(app, install_dir.as_deref()) {
        push_remnant(RemnantKind::StartupValue, spec, 0, elevated);
    }

    let locking_procs = match &install_dir {
        Some(dir) => find_locking_processes(Path::new(dir), &app.target),
        None if !app.target.is_empty() => find_locking_processes(Path::new(""), &app.target),
        None => Vec::new(),
    };

    let total_bytes: u64 = remnants.iter().map(|r| r.bytes).sum();
    let is_protected = matches!(app.remove, Remove::No) && install_dir.is_none();
    let needs_elevation = remnants.iter().any(|r| r.needs_elevation)
        || matches!(&app.remove, Remove::Entry(e) if e.key.starts_with('0') || e.key.starts_with('1'));

    UninstallPlan {
        app_id: app.id.clone(),
        app_name: app.name.clone(),
        remove: app.remove.clone(),
        quiet_command,
        install_dir,
        locking_procs,
        remnants,
        total_bytes,
        needs_elevation,
        is_protected,
    }
}

/// Inspect an app asynchronously off the UI thread and post `UninstallEvent::Plan`.
pub fn inspect_async(app: App, post: Post<UninstallEvent>) {
    crate::util::thread("uninstall-scan", move || {
        post(UninstallEvent::Plan(inspect(&app)));
    });
}

// ---------------------------------------------------------------------------
// Deletion Helpers (Recycle Bin via `SHFileOperationW`, Reboot Fallback, Registry)
// ---------------------------------------------------------------------------

fn delete_path_safe(path: &str, recycle_bin: bool) -> (bool, bool) {
    if !is_safe_delete_path(path) {
        return (false, false);
    }
    let p = Path::new(path);
    if !p.exists() {
        return (true, false);
    }

    if recycle_bin {
        let mut from: Vec<u16> = path.encode_utf16().collect();
        from.push(0);
        from.push(0);
        let mut op = SHFILEOPSTRUCTW {
            hwnd: HWND::default(),
            wFunc: FO_DELETE,
            pFrom: PCWSTR(from.as_ptr()),
            pTo: PCWSTR::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
            ..Default::default()
        };
        let res = unsafe { SHFileOperationW(&mut op) };
        if res == 0 && !p.exists() {
            return (true, false);
        }
    }

    let ok = if p.is_dir() { fs::remove_dir_all(p).is_ok() } else { fs::remove_file(p).is_ok() };
    if ok || !p.exists() {
        return (true, false);
    }

    // Stubborn locked file/dir: schedule clean removal on next reboot.
    let wpath = HSTRING::from(path);
    let scheduled = unsafe { MoveFileExW(&wpath, PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT).is_ok() };
    (false, scheduled)
}

fn parse_hive(s: &str) -> Option<(HKEY, &str)> {
    if let Some(rest) = s.strip_prefix("HKCU\\").or_else(|| s.strip_prefix("hkcu\\")) {
        Some((HKEY_CURRENT_USER, rest))
    } else if let Some(rest) = s.strip_prefix("HKLM\\").or_else(|| s.strip_prefix("hklm\\")) {
        Some((HKEY_LOCAL_MACHINE, rest))
    } else {
        None
    }
}

fn delete_registry_target(spec: &str) -> bool {
    if !is_safe_registry_target(spec) {
        return false;
    }
    if let Some((key_spec, val_name)) = spec.split_once("::") {
        let Some((root, sub)) = parse_hive(key_spec) else { return false };
        reg_delete(root, sub, val_name);
        return true;
    }
    let Some((root, sub)) = parse_hive(spec) else { return false };
    reg_delete_tree(root, sub);
    true
}

fn close_locking_processes(pids: &[u32], force: bool) {
    let self_pid = unsafe { GetCurrentProcessId() };
    let wins = crate::wins::Lister::default().list();
    for &pid in pids {
        if pid == 0 || pid == self_pid || crate::wins::is_shell(pid) {
            continue;
        }
        for w in wins.iter().filter(|w| w.pid == pid) {
            unsafe {
                let _ = PostMessageW(Some(crate::util::hwnd(w.hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
    if !pids.is_empty() {
        std::thread::sleep(Duration::from_millis(650));
    }
    if force {
        for &pid in pids {
            if pid == 0 || pid == self_pid || crate::wins::is_shell(pid) {
                continue;
            }
            if crate::util::process_alive(pid) {
                unsafe {
                    if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                        let _ = TerminateProcess(h, 1);
                        let _ = CloseHandle(h);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn run_native_uninstaller(remove: &Remove, quiet_command: Option<&str>, force: bool) -> std::result::Result<bool, String> {
    match remove {
        Remove::No | Remove::List => Ok(true),
        Remove::Package(_) | Remove::Steam(_) => apps::uninstall(remove),
        Remove::Entry(e) => {
            if let Some(qcmd) = quiet_command.filter(|s| !s.trim().is_empty()) {
                let (prog, args) = removal::split(qcmd, |p| Path::new(p).is_file());
                if !prog.is_empty() {
                    let mut cmd = Command::new(&prog);
                    if !args.is_empty() {
                        // Use raw_arg on Windows so quoted MSI/Inno/NSIS args pass verbatim!
                        use std::os::windows::process::CommandExt;
                        cmd.raw_arg(&args);
                    }
                    if let Ok(status) = cmd.status() {
                        if status.success() || !apps::listed(e) {
                            return Ok(true);
                        }
                    }
                }
            }
            if force {
                // In Force mode, fall through cleanly to direct remnant & registry removal.
                return Ok(true);
            }
            apps::uninstall(remove)
        }
    }
}

fn execute_job_local(job: &UninstallJob, mut on_progress: impl FnMut(UninstallStage, String)) -> UninstallReport {
    if !job.locking_pids.is_empty() {
        on_progress(UninstallStage::ClosingProcesses, format!("Closing {} process(es)…", job.locking_pids.len()));
        close_locking_processes(&job.locking_pids, job.force);
    }

    on_progress(UninstallStage::RunningUninstaller, format!("Uninstalling {}…", job.app_name));
    match run_native_uninstaller(&job.remove, job.quiet_command.as_deref(), job.force) {
        Ok(false) => {
            return UninstallReport {
                app_id: job.app_id.clone(),
                ok: false,
                removed_count: 0,
                freed_bytes: 0,
                scheduled_reboot: 0,
                cancelled: true,
                message: "Cancelled".into(),
            };
        }
        Err(e) if !job.force => {
            return UninstallReport {
                app_id: job.app_id.clone(),
                ok: false,
                removed_count: 0,
                freed_bytes: 0,
                scheduled_reboot: 0,
                cancelled: false,
                message: e,
            };
        }
        _ => {}
    }

    let selected: Vec<&Remnant> = job.remnants.iter().filter(|r| r.selected).collect();
    let mut removed_count = 0usize;
    let mut freed_bytes = 0u64;
    let mut scheduled_reboot = 0usize;

    if !selected.is_empty() {
        on_progress(UninstallStage::CleaningRemnants, format!("Cleaning {} item(s)…", selected.len()));
        for r in selected {
            match r.kind {
                RemnantKind::RegistryKey | RemnantKind::StartupValue => {
                    if delete_registry_target(&r.path) {
                        removed_count += 1;
                    }
                }
                _ => {
                    let (ok, reboot) = delete_path_safe(&r.path, job.recycle_bin);
                    if ok {
                        removed_count += 1;
                        freed_bytes = freed_bytes.saturating_add(r.bytes);
                    } else if reboot {
                        scheduled_reboot += 1;
                    }
                }
            }
        }
    }

    on_progress(UninstallStage::Done, "Uninstalled".into());
    let message = if scheduled_reboot > 0 {
        format!("Removed {removed_count} item(s); {scheduled_reboot} scheduled for next restart")
    } else if removed_count > 0 {
        format!("Removed {removed_count} item(s)")
    } else {
        "Uninstalled".into()
    };
    UninstallReport {
        app_id: job.app_id.clone(),
        ok: true,
        removed_count,
        freed_bytes,
        scheduled_reboot,
        cancelled: false,
        message,
    }
}

// ---------------------------------------------------------------------------
// One-Shot Elevated `--uninstall-helper <job.json>` Support (zero extra deps)
// ---------------------------------------------------------------------------

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Serialize an `UninstallJob` + status/report file paths into a compact line-oriented manifest
/// (zero serde dependency inside `lumo-platform`, trivial deterministic parsing).
fn serialize_helper_job(job: &UninstallJob, status_path: &Path, report_path: &Path) -> String {
    let mut lines = Vec::new();
    lines.push(format!("app_id={}", json_escape(&job.app_id)));
    lines.push(format!("app_name={}", json_escape(&job.app_name)));
    lines.push(format!("force={}", job.force));
    lines.push(format!("recycle_bin={}", job.recycle_bin));
    lines.push(format!("status_path={}", json_escape(&status_path.to_string_lossy())));
    lines.push(format!("report_path={}", json_escape(&report_path.to_string_lossy())));
    if let Some(q) = &job.quiet_command {
        lines.push(format!("quiet_command={}", json_escape(q)));
    }
    match &job.remove {
        Remove::No => lines.push("remove_kind=\"no\"".into()),
        Remove::List => lines.push("remove_kind=\"list\"".into()),
        Remove::Package(p) => {
            lines.push("remove_kind=\"package\"".into());
            lines.push(format!("remove_val={}", json_escape(p)));
        }
        Remove::Steam(s) => {
            lines.push("remove_kind=\"steam\"".into());
            lines.push(format!("remove_val={}", json_escape(s)));
        }
        Remove::Entry(e) => {
            lines.push("remove_kind=\"entry\"".into());
            lines.push(format!("entry_key={}", json_escape(&e.key)));
            lines.push(format!("entry_name={}", json_escape(&e.name)));
            lines.push(format!("entry_place={}", json_escape(&e.place)));
            lines.push(format!("entry_icon={}", json_escape(&e.icon)));
            lines.push(format!("entry_cmd={}", json_escape(&e.command)));
        }
    }
    for pid in &job.locking_pids {
        lines.push(format!("pid={pid}"));
    }
    for r in &job.remnants {
        if r.selected {
            lines.push(format!("remnant={}|{}|{}|{}", r.kind.as_str(), r.bytes, r.needs_elevation, json_escape(&r.path)));
        }
    }
    lines.join("\n")
}

fn json_unescape(raw: &str) -> String {
    let s = raw.trim();
    let inner = s.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(s);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    if let Ok(v) = u32::from_str_radix(&hex, 16) {
                        if let Some(ch) = char::from_u32(v) {
                            out.push(ch);
                        }
                    }
                }
                Some(other) => out.push(other),
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_helper_job(raw: &str) -> std::result::Result<(UninstallJob, PathBuf, PathBuf), String> {
    let mut app_id = String::new();
    let mut app_name = String::new();
    let mut force = false;
    let mut recycle_bin = true;
    let mut status_path = PathBuf::new();
    let mut report_path = PathBuf::new();
    let mut quiet_command = None;
    let mut remove_kind = String::new();
    let mut remove_val = String::new();
    let mut entry = Entry::default();
    let mut locking_pids = Vec::new();
    let mut remnants = Vec::new();

    for line in raw.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            "app_id" => app_id = json_unescape(v),
            "app_name" => app_name = json_unescape(v),
            "force" => force = v.trim() == "true",
            "recycle_bin" => recycle_bin = v.trim() != "false",
            "status_path" => status_path = PathBuf::from(json_unescape(v)),
            "report_path" => report_path = PathBuf::from(json_unescape(v)),
            "quiet_command" => quiet_command = Some(json_unescape(v)),
            "remove_kind" => remove_kind = json_unescape(v),
            "remove_val" => remove_val = json_unescape(v),
            "entry_key" => entry.key = json_unescape(v),
            "entry_name" => entry.name = json_unescape(v),
            "entry_place" => entry.place = json_unescape(v),
            "entry_icon" => entry.icon = json_unescape(v),
            "entry_cmd" => entry.command = json_unescape(v),
            "pid" => {
                if let Ok(p) = v.trim().parse::<u32>() {
                    locking_pids.push(p);
                }
            }
            "remnant" => {
                let mut parts = v.splitn(4, '|');
                if let (Some(ks), Some(bs), Some(es), Some(ps)) = (parts.next(), parts.next(), parts.next(), parts.next()) {
                    if let Some(kind) = RemnantKind::from_str(ks) {
                        remnants.push(Remnant {
                            kind,
                            path: json_unescape(ps),
                            bytes: bs.parse().unwrap_or(0),
                            selected: true,
                            needs_elevation: es == "true",
                        });
                    }
                }
            }
            _ => {}
        }
    }

    let remove = match remove_kind.as_str() {
        "package" => Remove::Package(remove_val),
        "steam" => Remove::Steam(remove_val),
        "entry" => Remove::Entry(entry),
        "list" => Remove::List,
        _ => Remove::No,
    };
    if app_id.is_empty() || report_path.as_os_str().is_empty() {
        return Err("Invalid uninstall helper job file".into());
    }
    Ok((
        UninstallJob {
            app_id,
            app_name,
            remove,
            quiet_command,
            force,
            recycle_bin,
            locking_pids,
            remnants,
            needs_elevation: true,
        },
        status_path,
        report_path,
    ))
}

/// Entrypoint invoked by `smooth.exe --uninstall-helper <job.json>` when elevated via UAC.
/// Executes the job, writes live progress + final report, and returns immediately so the helper exits.
pub fn run_helper_from_file(path: &Path) -> std::result::Result<(), String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("Could not read uninstall job: {e}"))?;
    let (job, status_path, report_path) = parse_helper_job(&raw)?;
    let report = execute_job_local(&job, |stage, detail| {
        if !status_path.as_os_str().is_empty() {
            let tag = match stage {
                UninstallStage::ClosingProcesses => "closing",
                UninstallStage::RunningUninstaller => "uninstalling",
                UninstallStage::CleaningRemnants => "cleaning",
                UninstallStage::Done => "done",
                _ => "working",
            };
            let _ = fs::write(&status_path, format!("{tag}|{detail}"));
        }
    });
    let payload = format!(
        "ok={}\nremoved={}\nfreed={}\nreboot={}\ncancelled={}\nmessage={}\n",
        report.ok,
        report.removed_count,
        report.freed_bytes,
        report.scheduled_reboot,
        report.cancelled,
        json_escape(&report.message),
    );
    let _ = fs::write(&report_path, payload);
    Ok(())
}

fn run_elevated_helper(job: &UninstallJob, post: &Post<UninstallEvent>) -> UninstallReport {
    let Ok(exe) = std::env::current_exe() else {
        return UninstallReport {
            app_id: job.app_id.clone(),
            ok: false,
            removed_count: 0,
            freed_bytes: 0,
            scheduled_reboot: 0,
            cancelled: false,
            message: "Could not locate Lumo executable".into(),
        };
    };

    let stamp = format!("lumo-uninst-{}-{}", std::process::id(), crate::util::now());
    let tmp = std::env::temp_dir();
    let job_path = tmp.join(format!("{stamp}.job"));
    let status_path = tmp.join(format!("{stamp}.status"));
    let report_path = tmp.join(format!("{stamp}.report"));

    let serialized = serialize_helper_job(job, &status_path, &report_path);
    if fs::write(&job_path, serialized).is_err() {
        return UninstallReport {
            app_id: job.app_id.clone(),
            ok: false,
            removed_count: 0,
            freed_bytes: 0,
            scheduled_reboot: 0,
            cancelled: false,
            message: "Could not write temporary uninstall job".into(),
        };
    }

    post(UninstallEvent::Progress {
        app_id: job.app_id.clone(),
        stage: UninstallStage::Elevating,
        detail: "Waiting for administrator permission…".into(),
    });

    let exe_w = HSTRING::from(exe.as_os_str());
    let params_w = HSTRING::from(format!("--uninstall-helper \"{}\"", job_path.to_string_lossy()));
    let verb_w = HSTRING::from("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(exe_w.as_ptr()),
        lpParameters: PCWSTR(params_w.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };

    let launched = unsafe { ShellExecuteExW(&mut info).is_ok() };
    if !launched {
        let err = windows::core::Error::from_thread();
        let _ = fs::remove_file(&job_path);
        let _ = fs::remove_file(&status_path);
        let _ = fs::remove_file(&report_path);
        let cancelled = err.code() == ERROR_CANCELLED.to_hresult();
        return UninstallReport {
            app_id: job.app_id.clone(),
            ok: false,
            removed_count: 0,
            freed_bytes: 0,
            scheduled_reboot: 0,
            cancelled,
            message: if cancelled { "Cancelled".into() } else { err.message() },
        };
    }

    let deadline = Instant::now() + Duration::from_secs(180);
    let mut last_status = String::new();
    while Instant::now() < deadline {
        if let Ok(s) = fs::read_to_string(&status_path) {
            if s != last_status {
                last_status = s.clone();
                if let Some((tag, detail)) = s.split_once('|') {
                    let stage = match tag {
                        "closing" => UninstallStage::ClosingProcesses,
                        "uninstalling" => UninstallStage::RunningUninstaller,
                        "cleaning" => UninstallStage::CleaningRemnants,
                        "done" => UninstallStage::Done,
                        _ => UninstallStage::RunningUninstaller,
                    };
                    post(UninstallEvent::Progress { app_id: job.app_id.clone(), stage, detail: detail.to_string() });
                }
            }
        }
        let exited = unsafe {
            windows::Win32::System::Threading::WaitForSingleObject(info.hProcess, 150) == windows::Win32::Foundation::WAIT_OBJECT_0
        };
        if exited {
            break;
        }
    }
    unsafe {
        if !info.hProcess.is_invalid() {
            let _ = CloseHandle(info.hProcess);
        }
    }

    let report_raw = fs::read_to_string(&report_path).ok();
    let _ = fs::remove_file(&job_path);
    let _ = fs::remove_file(&status_path);
    let _ = fs::remove_file(&report_path);

    if let Some(raw) = report_raw {
        let mut rep = UninstallReport {
            app_id: job.app_id.clone(),
            ok: false,
            removed_count: 0,
            freed_bytes: 0,
            scheduled_reboot: 0,
            cancelled: false,
            message: String::new(),
        };
        for line in raw.lines() {
            if let Some((k, v)) = line.split_once('=') {
                match k {
                    "ok" => rep.ok = v.trim() == "true",
                    "removed" => rep.removed_count = v.trim().parse().unwrap_or(0),
                    "freed" => rep.freed_bytes = v.trim().parse().unwrap_or(0),
                    "reboot" => rep.scheduled_reboot = v.trim().parse().unwrap_or(0),
                    "cancelled" => rep.cancelled = v.trim() == "true",
                    "message" => rep.message = json_unescape(v),
                    _ => {}
                }
            }
        }
        return rep;
    }

    UninstallReport {
        app_id: job.app_id.clone(),
        ok: false,
        removed_count: 0,
        freed_bytes: 0,
        scheduled_reboot: 0,
        cancelled: false,
        message: "Elevated uninstall helper did not report back".into(),
    }
}

/// Execute an uninstall / force-uninstall job off the UI thread.
/// Automatically elevates via one-shot `smooth.exe --uninstall-helper <job>` ONLY when
/// `job.needs_elevation && !is_elevated`, keeping Smooth itself strictly unelevated!
pub fn run_uninstall_async(job: UninstallJob, post: Post<UninstallEvent>) {
    crate::util::thread("uninstall-run", move || {
        let self_elevated = crate::wins::elevated(unsafe { GetCurrentProcessId() });
        let report = if job.needs_elevation && !self_elevated {
            run_elevated_helper(&job, &post)
        } else {
            execute_job_local(&job, |stage, detail| {
                post(UninstallEvent::Progress { app_id: job.app_id.clone(), stage, detail });
            })
        };
        post(UninstallEvent::Finished(report));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safety_denylist_blocks_all_system_root_user_and_smooth_paths() {
        for forbidden in [
            r"C:\",
            r"C:\Windows",
            r"C:\Windows\System32",
            r"C:\Windows\System32\cmd.exe",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\Program Files\Common Files",
            r"C:\Program Files\WindowsApps",
            r"C:\ProgramData",
            r"C:\ProgramData\Microsoft",
            r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs",
            r"C:\Users",
            r"C:\Users\Alice",
            r"C:\Users\Alice\Desktop",
            r"C:\Users\Alice\Documents",
            r"C:\Users\Alice\Downloads",
            r"C:\Users\Alice\AppData",
            r"C:\Users\Alice\AppData\Local",
            r"C:\Users\Alice\AppData\Roaming",
            r"C:\Users\Alice\AppData\Local\Programs",
            r"C:\Users\Alice\AppData\Local\Temp",
            r"C:\Users\Alice\AppData\Roaming\Microsoft\Windows\Start Menu\Programs",
            r"C:\Program Files\MyApp\..\..\Windows",
        ] {
            assert!(!is_safe_delete_path(forbidden), "MUST forbid: {forbidden}");
        }
        // Must forbid Smooth's own data folder
        let smooth_dir = crate::util::data_dir().to_string_lossy().into_owned();
        assert!(!is_safe_delete_path(&smooth_dir));

        // Legitimate app-owned paths ARE allowed
        for allowed in [
            r"C:\Program Files\ExampleApp",
            r"C:\Users\Alice\AppData\Local\ExampleApp",
            r"C:\Users\Alice\AppData\Roaming\ExampleApp",
            r"C:\ProgramData\ExampleApp",
            r"C:\Users\Alice\Desktop\ExampleApp.lnk",
        ] {
            assert!(is_safe_delete_path(allowed), "should allow: {allowed}");
        }
    }

    #[test]
    fn registry_safety_blocks_broad_roots_and_allows_specific_entries() {
        assert!(!is_safe_registry_target(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"));
        assert!(!is_safe_registry_target(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"));
        assert!(!is_safe_registry_target(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run::"));
        assert!(!is_safe_registry_target(r"HKLM\SYSTEM\CurrentControlSet\Services\Foo"));
        assert!(is_safe_registry_target(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\ExampleApp"));
        assert!(is_safe_registry_target(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run::ExampleApp"));
    }

    #[test]
    fn quiet_uninstall_command_builder_handles_msi_inno_nsis_and_squirrel() {
        assert_eq!(
            build_quiet_command("", "MsiExec.exe /I{1234-5678}").as_deref(),
            Some("MsiExec.exe /X{1234-5678} /qn /norestart")
        );
        assert_eq!(
            build_quiet_command("", r#""C:\Program Files\Foo\unins000.exe""#).as_deref(),
            Some(r#""C:\Program Files\Foo\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART"#)
        );
        assert_eq!(
            build_quiet_command("", r#""C:\Program Files\Bar\Uninstall.exe""#).as_deref(),
            Some(r#""C:\Program Files\Bar\Uninstall.exe" /S"#)
        );
        assert_eq!(
            build_quiet_command("", r#""C:\Users\A\AppData\Local\Discord\Update.exe" --uninstall"#).as_deref(),
            Some(r#""C:\Users\A\AppData\Local\Discord\Update.exe" --uninstall -s"#)
        );
        assert_eq!(
            build_quiet_command(r#""C:\App\uninst.exe" --quiet"#, r#""C:\App\uninst.exe""#).as_deref(),
            Some(r#""C:\App\uninst.exe" --quiet"#)
        );
    }

    #[test]
    fn helper_job_roundtrips_cleanly() {
        let job = UninstallJob {
            app_id: "Example.App".into(),
            app_name: "Example App".into(),
            remove: Remove::Entry(Entry {
                key: "0ExampleApp".into(),
                name: "Example App".into(),
                place: r"C:\Program Files\Example App".into(),
                icon: String::new(),
                command: r#""C:\Program Files\Example App\unins000.exe""#.into(),
            }),
            quiet_command: Some(r#""C:\Program Files\Example App\unins000.exe" /VERYSILENT"#.into()),
            force: true,
            recycle_bin: true,
            locking_pids: vec![1234, 5678],
            remnants: vec![Remnant {
                kind: RemnantKind::InstallDir,
                path: r"C:\Program Files\Example App".into(),
                bytes: 42_000,
                selected: true,
                needs_elevation: true,
            }],
            needs_elevation: true,
        };
        let raw = serialize_helper_job(&job, Path::new(r"C:\Temp\a.status"), Path::new(r"C:\Temp\a.report"));
        let (parsed, st, rp) = parse_helper_job(&raw).unwrap();
        assert_eq!(parsed, job);
        assert_eq!(st, PathBuf::from(r"C:\Temp\a.status"));
        assert_eq!(rp, PathBuf::from(r"C:\Temp\a.report"));
    }
}
