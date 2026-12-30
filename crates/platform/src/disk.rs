//! Ultra-fast Windows storage division scanner and complete safe Disk Cleanup engine.
//!
//! - `scan_disk_breakdown()` computes real `C:\` category divisions (`Apps`, `System`,
//!   `Media & Games`, `Downloads & Docs`, `Caches & Temp`, `Recycle Bin`, `Other`, `Free`) in
//!   parallel under a strict time budget (`< 450 ms`) with caching.
//! - `scan_cleanup_targets()` + `run_cleanup()` safely calculate and free 8 Quick targets
//!   (`UserTemp`, `WindowsTemp`, `RecycleBin`, `BrowserCaches`, `ShaderCache`, `ThumbnailCache`,
//!   `CrashDumps`, `DeliveryOpt`) and 5 Deep opt-in targets (`WindowsUpdate`, `AppCaches`,
//!   `DevCaches`, `WindowsLogs`, `OldInstallers`).
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::UI::Shell::{
    SHEmptyRecycleBinW, SHQueryRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI,
    SHERB_NOSOUND, SHQUERYRBINFO,
};

// ---------------------------------------------------------------------------
// Legacy CleanupKind / DiskSummary API (preserved for full backwards compatibility)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CleanupKind {
    // Quick (safe everyday cleanup, `deep = false`)
    RecycleBin,
    UserTemp,
    WindowsTemp,
    BrowserCaches,
    ShaderCache,
    ThumbnailCache,
    CrashDumps,
    DeliveryOpt,
    // Deep (power-user reclamation, `deep = true`, opt-in / unchecked by default)
    WindowsUpdate,
    AppCaches,
    DevCaches,
    WindowsLogs,
    OldInstallers,
}

impl CleanupKind {
    pub const ALL: [CleanupKind; 13] = [
        CleanupKind::UserTemp,
        CleanupKind::WindowsTemp,
        CleanupKind::RecycleBin,
        CleanupKind::BrowserCaches,
        CleanupKind::ShaderCache,
        CleanupKind::ThumbnailCache,
        CleanupKind::CrashDumps,
        CleanupKind::DeliveryOpt,
        CleanupKind::WindowsUpdate,
        CleanupKind::AppCaches,
        CleanupKind::DevCaches,
        CleanupKind::WindowsLogs,
        CleanupKind::OldInstallers,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            CleanupKind::UserTemp => "user-temp",
            CleanupKind::WindowsTemp => "win-temp",
            CleanupKind::RecycleBin => "recycle-bin",
            CleanupKind::BrowserCaches => "browser-caches",
            CleanupKind::ShaderCache => "shader-cache",
            CleanupKind::ThumbnailCache => "thumbnails",
            CleanupKind::CrashDumps => "crash-dumps",
            CleanupKind::DeliveryOpt => "delivery-opt",
            CleanupKind::WindowsUpdate => "windows-update",
            CleanupKind::AppCaches => "app-caches",
            CleanupKind::DevCaches => "dev-caches",
            CleanupKind::WindowsLogs => "windows-logs",
            CleanupKind::OldInstallers => "old-installers",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            CleanupKind::RecycleBin => "Recycle Bin",
            CleanupKind::UserTemp => "Temporary files",
            CleanupKind::WindowsTemp => "Windows temp",
            CleanupKind::BrowserCaches => "Browser caches",
            CleanupKind::ShaderCache => "Shader caches",
            CleanupKind::ThumbnailCache => "Thumbnail cache",
            CleanupKind::CrashDumps => "Crash dumps",
            CleanupKind::DeliveryOpt => "Delivery optimization",
            CleanupKind::WindowsUpdate => "Windows Update cache",
            CleanupKind::AppCaches => "App caches",
            CleanupKind::DevCaches => "Dev package caches",
            CleanupKind::WindowsLogs => "Windows logs",
            CleanupKind::OldInstallers => "Old installers (30d+)",
        }
    }

    pub const fn is_deep(self) -> bool {
        matches!(
            self,
            CleanupKind::WindowsUpdate
                | CleanupKind::AppCaches
                | CleanupKind::DevCaches
                | CleanupKind::WindowsLogs
                | CleanupKind::OldInstallers
        )
    }

    pub const fn default_checked(self) -> bool {
        !self.is_deep()
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id().eq_ignore_ascii_case(id.trim()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanupCategory {
    pub kind: CleanupKind,
    pub bytes: u64,
    pub file_count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskSummary {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub reclaimable_bytes: u64,
    pub categories: Vec<CleanupCategory>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CleanupReport {
    pub freed_bytes: u64,
    pub files_removed: u64,
    pub skipped_locked: u64,
}

// ---------------------------------------------------------------------------
// v0.7.0 Rich Storage Division Breakdown + Complete Cleanup Targets API
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StorageCategoryKind {
    Apps,
    System,
    MediaGames,
    DownloadsDocs,
    CachesTemp,
    RecycleBin,
    Other,
    Free,
}

impl StorageCategoryKind {
    pub const fn label(self) -> &'static str {
        match self {
            StorageCategoryKind::Apps => "Apps",
            StorageCategoryKind::System => "System",
            StorageCategoryKind::MediaGames => "Media & Games",
            StorageCategoryKind::DownloadsDocs => "Downloads & Docs",
            StorageCategoryKind::CachesTemp => "Caches & Temp",
            StorageCategoryKind::RecycleBin => "Recycle Bin",
            StorageCategoryKind::Other => "Other",
            StorageCategoryKind::Free => "Free",
        }
    }

    /// Crisp distinct hex color (`0xRRGGBB`) for dot-matrix storage bar & legend.
    pub const fn color_hex(self) -> u32 {
        match self {
            StorageCategoryKind::Apps => 0x58A6FF,
            StorageCategoryKind::System => 0xA371F7,
            StorageCategoryKind::MediaGames => 0x3FB950,
            StorageCategoryKind::DownloadsDocs => 0xF0883E,
            StorageCategoryKind::CachesTemp => 0xF778BA,
            StorageCategoryKind::RecycleBin => 0xF85149,
            StorageCategoryKind::Other => 0x8B949E,
            StorageCategoryKind::Free => 0x30363D,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageDivision {
    pub kind: StorageCategoryKind,
    pub label: String,
    pub bytes: u64,
    pub color_hex: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskBreakdown {
    pub drive_label: String,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub divisions: Vec<StorageDivision>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanupTarget {
    pub id: String,
    pub kind: CleanupKind,
    pub label: String,
    pub bytes: u64,
    pub file_count: u64,
    pub default_checked: bool,
    pub deep: bool,
}

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|s| !s.is_empty()).map(PathBuf::from)
}

fn system_drive_root() -> (String, PathBuf) {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let clean = drive.trim_end_matches('\\').to_string();
    let root = PathBuf::from(format!("{clean}\\"));
    (clean, root)
}

fn drive_totals(root: &Path) -> (u64, u64, u64) {
    let wide = HSTRING::from(root.to_string_lossy().as_ref());
    let (mut free_bytes, mut total_bytes) = (0u64, 0u64);
    unsafe {
        let _ = GetDiskFreeSpaceExW(&wide, Some(&mut free_bytes), Some(&mut total_bytes), None);
    }
    let used_bytes = total_bytes.saturating_sub(free_bytes);
    (total_bytes, used_bytes, free_bytes)
}

fn recycle_bin_stats() -> (u64, u64) {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe { SHQueryRecycleBinW(None, &mut info).is_ok() };
    if ok {
        (info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64)
    } else {
        (0, 0)
    }
}

fn chromium_cache_dirs(user_data: PathBuf) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !user_data.is_dir() {
        return out;
    }
    for entry in std::fs::read_dir(&user_data).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "Default" || name.starts_with("Profile ") || name == "Guest Profile" {
            let p = entry.path();
            for sub in ["Cache\\Cache_Data", "Code Cache", "GPUCache", "GrShaderCache", "ShaderCache"] {
                let d = p.join(sub);
                if d.is_dir() {
                    out.push(d);
                }
            }
        }
    }
    out
}

fn firefox_cache_dirs(local: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let profiles = local.join(r"Mozilla\Firefox\Profiles");
    for entry in std::fs::read_dir(profiles).into_iter().flatten().flatten() {
        let c = entry.path().join("cache2");
        if c.is_dir() {
            out.push(c);
        }
    }
    out
}

fn dirs_for(kind: CleanupKind) -> Vec<PathBuf> {
    let local = env_path("LOCALAPPDATA");
    let roaming = env_path("APPDATA");
    let user = env_path("USERPROFILE");
    let win = env_path("SystemRoot").unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    match kind {
        CleanupKind::RecycleBin => vec![],
        CleanupKind::UserTemp => env_path("TEMP")
            .or_else(|| local.as_ref().map(|d| d.join("Temp")))
            .into_iter()
            .filter(|p| p.is_dir())
            .collect(),
        CleanupKind::WindowsTemp => {
            let p = win.join("Temp");
            p.is_dir().then_some(p).into_iter().collect()
        }
        CleanupKind::BrowserCaches => {
            let mut out = Vec::new();
            if let Some(ref local) = local {
                for rel in [
                    r"Google\Chrome\User Data",
                    r"Microsoft\Edge\User Data",
                    r"BraveSoftware\Brave-Browser\User Data",
                    r"BraveSoftware\Brave-Browser-Nightly\User Data",
                    r"BraveSoftware\Brave-Browser-Beta\User Data",
                    r"Vivaldi\User Data",
                ] {
                    out.extend(chromium_cache_dirs(local.join(rel)));
                }
                for opera in [
                    r"Opera Software\Opera Stable\Cache",
                    r"Opera Software\Opera GX Stable\Cache",
                    r"Opera Software\Opera Stable\System Cache",
                    r"Opera Software\Opera GX Stable\System Cache",
                ] {
                    let p = local.join(opera);
                    if p.is_dir() {
                        out.push(p);
                    }
                }
                out.extend(firefox_cache_dirs(local));
            }
            if let Some(ref roaming) = roaming {
                for opera in [
                    r"Opera Software\Opera Stable\Cache",
                    r"Opera Software\Opera GX Stable\Cache",
                ] {
                    let p = roaming.join(opera);
                    if p.is_dir() {
                        out.push(p);
                    }
                }
            }
            out
        }
        CleanupKind::ShaderCache => {
            let Some(local) = local else { return vec![] };
            let low = user.as_ref().map(|u| u.join(r"AppData\LocalLow"));
            let mut candidates = vec![
                local.join("D3DSCache"),
                local.join(r"NVIDIA\DXCache"),
                local.join(r"NVIDIA\GLCache"),
                local.join(r"AMD\DxCache"),
                local.join(r"AMD\GLCache"),
                local.join(r"Intel\ShaderCache"),
            ];
            if let Some(low) = low {
                candidates.push(low.join(r"NVIDIA\PerDriverVersion\DXCache"));
                candidates.push(low.join(r"Intel\ShaderCache"));
            }
            candidates.into_iter().filter(|p| p.is_dir()).collect()
        }
        CleanupKind::ThumbnailCache => {
            let Some(local) = local else { return vec![] };
            let p = local.join(r"Microsoft\Windows\Explorer");
            p.is_dir().then_some(p).into_iter().collect()
        }
        CleanupKind::CrashDumps => {
            let mut out = Vec::new();
            if let Some(l) = &local {
                for rel in [
                    "CrashDumps",
                    r"Microsoft\Windows\WER\ReportArchive",
                    r"Microsoft\Windows\WER\ReportQueue",
                ] {
                    let d = l.join(rel);
                    if d.is_dir() {
                        out.push(d);
                    }
                }
            }
            for sys_d in [
                win.join("Minidump"),
                PathBuf::from(r"C:\ProgramData\Microsoft\Windows\WER\ReportArchive"),
                PathBuf::from(r"C:\ProgramData\Microsoft\Windows\WER\ReportQueue"),
            ] {
                if sys_d.is_dir() {
                    out.push(sys_d);
                }
            }
            out
        }
        CleanupKind::DeliveryOpt => {
            let p = win.join(r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache");
            let p2 = PathBuf::from(r"C:\ProgramData\Microsoft\Windows\DeliveryOptimization\Cache");
            [p, p2].into_iter().filter(|d| d.is_dir()).collect()
        }
        CleanupKind::WindowsUpdate => {
            let p = win.join(r"SoftwareDistribution\Download");
            p.is_dir().then_some(p).into_iter().collect()
        }
        CleanupKind::AppCaches => {
            let mut out = Vec::new();
            let electron_subs = ["Cache\\Cache_Data", "Cache", "Code Cache", "GPUCache", "DawnCache"];
            if let Some(ref roaming) = roaming {
                for app in ["discord", "discordcanary", "discordptb", "Slack", "Code", "Code - Insiders", "Cursor"] {
                    let root = roaming.join(app);
                    if !root.is_dir() {
                        continue;
                    }
                    for sub in electron_subs {
                        let d = root.join(sub);
                        if d.is_dir() {
                            out.push(d);
                        }
                    }
                }
            }
            if let Some(ref local) = local {
                for rel in [
                    r"Spotify\Data",
                    r"Spotify\Browser\Cache",
                    r"Spotify\Storage",
                    r"Packages\SpotifyAB.SpotifyMusic_zpdnekdrzrea0\LocalCache\Spotify\Data",
                ] {
                    let d = local.join(rel);
                    if d.is_dir() {
                        out.push(d);
                    }
                }
            }
            out
        }
        CleanupKind::DevCaches => {
            let mut out = Vec::new();
            if let Some(ref local) = local {
                for rel in ["npm-cache", r"pip\Cache", r"NuGet\v3-cache", r"Yarn\Cache", r"pnpm-store\v3"] {
                    let d = local.join(rel);
                    if d.is_dir() {
                        out.push(d);
                    }
                }
            }
            if let Some(ref roaming) = roaming {
                let d = roaming.join("npm-cache");
                if d.is_dir() {
                    out.push(d);
                }
            }
            if let Some(ref u) = user {
                for rel in [r".cargo\registry\cache", r".nuget\packages\.tools"] {
                    let d = u.join(rel);
                    if d.is_dir() {
                        out.push(d);
                    }
                }
            }
            out
        }
        CleanupKind::WindowsLogs => [
            win.join(r"Logs\CBS"),
            win.join(r"Logs\DISM"),
            win.join("Panther"),
        ]
        .into_iter()
        .filter(|d| d.is_dir())
        .collect(),
        CleanupKind::OldInstallers => user
            .map(|u| u.join("Downloads"))
            .filter(|d| d.is_dir())
            .into_iter()
            .collect(),
    }
}

fn is_thumb_cache_file(path: &Path) -> bool {
    let name = path.file_name().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    (name.starts_with("thumbcache_") || name.starts_with("iconcache_")) && name.ends_with(".db")
}

fn is_old_installer_file(path: &Path, meta: &std::fs::Metadata, cutoff: SystemTime) -> bool {
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "exe" | "msi" | "msix") {
        return false;
    }
    meta.modified().is_ok_and(|m| m <= cutoff)
}

fn is_log_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "log" | "etl" | "cab" | "txt")
}

#[derive(Clone, Copy)]
enum FileFilter {
    All,
    ThumbOnly,
    LogsOnly,
    OldInstaller(SystemTime),
}

/// Bounded recursive directory size scan with both entry budget and wall-clock deadline so scans
/// never exceed target latency.
fn scan_dir_bounded(dir: &Path, filter: FileFilter, depth: u8, budget: &mut usize, deadline: Instant) -> (u64, u64) {
    if depth == 0 || *budget == 0 || Instant::now() >= deadline {
        return (0, 0);
    }
    let (mut bytes, mut count) = (0u64, 0u64);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if *budget == 0 || Instant::now() >= deadline {
            break;
        }
        *budget -= 1;
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if matches!(filter, FileFilter::All | FileFilter::LogsOnly) {
                let (b, c) = scan_dir_bounded(&path, filter, depth - 1, budget, deadline);
                bytes = bytes.saturating_add(b);
                count = count.saturating_add(c);
            }
        } else if ft.is_file() {
            let Ok(m) = entry.metadata() else { continue };
            let keep = match filter {
                FileFilter::All => true,
                FileFilter::ThumbOnly => is_thumb_cache_file(&path),
                FileFilter::LogsOnly => is_log_file(&path),
                FileFilter::OldInstaller(cutoff) => is_old_installer_file(&path, &m, cutoff),
            };
            if keep {
                bytes = bytes.saturating_add(m.len());
                count = count.saturating_add(1);
            }
        }
    }
    (bytes, count)
}

fn clean_dir_contents(dir: &Path, filter: FileFilter, depth: u8, report: &mut CleanupReport) {
    if depth == 0 {
        return;
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if !matches!(filter, FileFilter::All | FileFilter::LogsOnly) {
                continue;
            }
            clean_dir_contents(&path, filter, depth - 1, report);
            if matches!(filter, FileFilter::All) {
                let _ = std::fs::remove_dir(&path);
            }
        } else if ft.is_file() {
            let Ok(m) = entry.metadata() else { continue };
            let keep = match filter {
                FileFilter::All => true,
                FileFilter::ThumbOnly => is_thumb_cache_file(&path),
                FileFilter::LogsOnly => is_log_file(&path),
                FileFilter::OldInstaller(cutoff) => is_old_installer_file(&path, &m, cutoff),
            };
            if !keep {
                continue;
            }
            let sz = m.len();
            if std::fs::remove_file(&path).is_ok() {
                report.freed_bytes = report.freed_bytes.saturating_add(sz);
                report.files_removed = report.files_removed.saturating_add(1);
            } else {
                report.skipped_locked = report.skipped_locked.saturating_add(1);
            }
        }
    }
}

fn filter_for(kind: CleanupKind) -> FileFilter {
    match kind {
        CleanupKind::ThumbnailCache => FileFilter::ThumbOnly,
        CleanupKind::WindowsLogs => FileFilter::LogsOnly,
        CleanupKind::OldInstallers => {
            let cutoff = SystemTime::now().checked_sub(Duration::from_secs(30 * 86_400)).unwrap_or(SystemTime::UNIX_EPOCH);
            FileFilter::OldInstaller(cutoff)
        }
        _ => FileFilter::All,
    }
}

/// Fast multi-threaded scan of all safe Disk Cleanup targets (8 Quick + 5 Deep, strict time guard).
pub fn scan_cleanup_targets() -> Vec<CleanupTarget> {
    let deadline = Instant::now() + Duration::from_millis(420);
    let kinds = CleanupKind::ALL;
    std::thread::scope(|s| {
        let handles: Vec<_> = kinds
            .iter()
            .map(|&kind| {
                s.spawn(move || {
                    let (bytes, file_count) = if kind == CleanupKind::RecycleBin {
                        recycle_bin_stats()
                    } else {
                        let filter = filter_for(kind);
                        let mut budget = 10_000usize;
                        let mut b = 0u64;
                        let mut c = 0u64;
                        for dir in dirs_for(kind) {
                            let (db, dc) = scan_dir_bounded(&dir, filter, 4, &mut budget, deadline);
                            b = b.saturating_add(db);
                            c = c.saturating_add(dc);
                        }
                        (b, c)
                    };
                    CleanupTarget {
                        id: kind.id().into(),
                        kind,
                        label: kind.label().into(),
                        bytes,
                        file_count,
                        default_checked: kind.default_checked(),
                        deep: kind.is_deep(),
                    }
                })
            })
            .collect();
        handles.into_iter().filter_map(|h| h.join().ok()).collect()
    })
}

/// Cached storage division breakdown so rapid re-opens render in `0 ms` while staying fresh (`45s` TTL).
fn breakdown_cache() -> &'static Mutex<Option<(Instant, DiskBreakdown)>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, DiskBreakdown)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Invalidate cached breakdown (automatically called after `run_cleanup` / `clean_disk`).
pub fn invalidate_breakdown_cache() {
    if let Ok(mut g) = breakdown_cache().lock() {
        *g = None;
    }
}

/// Ultra-fast parallel multi-threaded storage division breakdown of the system drive (`< 450 ms` budget).
pub fn scan_disk_breakdown() -> DiskBreakdown {
    if let Ok(g) = breakdown_cache().lock() {
        if let Some((at, ref cached)) = *g {
            if at.elapsed() < Duration::from_secs(45) {
                return cached.clone();
            }
        }
    }
    let fresh = compute_disk_breakdown_fresh();
    if let Ok(mut g) = breakdown_cache().lock() {
        *g = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

fn compute_disk_breakdown_fresh() -> DiskBreakdown {
    let (drive_label, root) = system_drive_root();
    let (total_bytes, used_bytes, free_bytes) = drive_totals(&root);
    let user = env_path("USERPROFILE");
    let local = env_path("LOCALAPPDATA");
    let win = env_path("SystemRoot").unwrap_or_else(|| root.join("Windows"));
    let deadline = Instant::now() + Duration::from_millis(380);

    let apps_dirs: Vec<PathBuf> = [
        env_path("ProgramFiles").unwrap_or_else(|| root.join("Program Files")),
        env_path("ProgramFiles(x86)").unwrap_or_else(|| root.join("Program Files (x86)")),
        local.as_ref().map(|l| l.join("Programs")).unwrap_or_default(),
    ]
    .into_iter()
    .filter(|p| p.is_dir())
    .collect();

    let system_dirs: Vec<PathBuf> = [win.clone(), root.join("ProgramData")]
        .into_iter()
        .filter(|p| p.is_dir())
        .collect();

    let mut media_games_dirs: Vec<PathBuf> = Vec::new();
    if let Some(u) = &user {
        for sub in ["Videos", "Pictures", "Music", "Saved Games"] {
            let p = u.join(sub);
            if p.is_dir() {
                media_games_dirs.push(p);
            }
        }
    }
    for game_dir in [
        root.join(r"Program Files (x86)\Steam\steamapps\common"),
        root.join(r"Program Files\Epic Games"),
        root.join("XboxGames"),
        root.join("Games"),
    ] {
        if game_dir.is_dir() {
            media_games_dirs.push(game_dir);
        }
    }

    let docs_dirs: Vec<PathBuf> = user
        .as_ref()
        .map(|u| {
            ["Downloads", "Documents", "Desktop"]
                .into_iter()
                .map(|s| u.join(s))
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();

    let scan_group = |dirs: &[PathBuf], depth: u8, per_group_budget: usize| -> u64 {
        let mut budget = per_group_budget;
        let mut total = 0u64;
        for d in dirs {
            let (b, _) = scan_dir_bounded(d, FileFilter::All, depth, &mut budget, deadline);
            total = total.saturating_add(b);
        }
        total
    };

    let (apps_b, sys_b, media_b, docs_b, caches_b, rb_b) = std::thread::scope(|s| {
        let h_apps = s.spawn(|| scan_group(&apps_dirs, 3, 14_000));
        let h_sys = s.spawn(|| scan_group(&system_dirs, 3, 14_000));
        let h_media = s.spawn(|| scan_group(&media_games_dirs, 3, 14_000));
        let h_docs = s.spawn(|| scan_group(&docs_dirs, 3, 12_000));
        let h_caches = s.spawn(|| {
            let mut sum = 0u64;
            for k in [
                CleanupKind::UserTemp,
                CleanupKind::WindowsTemp,
                CleanupKind::BrowserCaches,
                CleanupKind::ShaderCache,
                CleanupKind::ThumbnailCache,
                CleanupKind::CrashDumps,
                CleanupKind::DeliveryOpt,
            ] {
                let mut budget = 6_000usize;
                for d in dirs_for(k) {
                    let (b, _) = scan_dir_bounded(&d, filter_for(k), 4, &mut budget, deadline);
                    sum = sum.saturating_add(b);
                }
            }
            sum
        });
        let h_rb = s.spawn(|| recycle_bin_stats().0);
        (
            h_apps.join().unwrap_or(0),
            h_sys.join().unwrap_or(0),
            h_media.join().unwrap_or(0),
            h_docs.join().unwrap_or(0),
            h_caches.join().unwrap_or(0),
            h_rb.join().unwrap_or(0),
        )
    });

    // Normalize scanned category bytes so they never exceed `used_bytes`, placing remainder into `Other`.
    let raw_pairs = [
        (StorageCategoryKind::Apps, apps_b),
        (StorageCategoryKind::System, sys_b),
        (StorageCategoryKind::MediaGames, media_b),
        (StorageCategoryKind::DownloadsDocs, docs_b),
        (StorageCategoryKind::CachesTemp, caches_b),
        (StorageCategoryKind::RecycleBin, rb_b),
    ];
    let scanned_sum: u64 = raw_pairs.iter().map(|(_, b)| *b).sum();
    let mut divisions = Vec::with_capacity(8);
    let mut allocated = 0u64;
    for (kind, bytes) in raw_pairs {
        let clamped = if scanned_sum > used_bytes && scanned_sum > 0 {
            ((bytes as u128 * used_bytes as u128) / scanned_sum as u128) as u64
        } else {
            bytes
        };
        allocated = allocated.saturating_add(clamped);
        divisions.push(StorageDivision {
            kind,
            label: kind.label().into(),
            bytes: clamped,
            color_hex: kind.color_hex(),
        });
    }
    let other_bytes = used_bytes.saturating_sub(allocated);
    divisions.push(StorageDivision {
        kind: StorageCategoryKind::Other,
        label: StorageCategoryKind::Other.label().into(),
        bytes: other_bytes,
        color_hex: StorageCategoryKind::Other.color_hex(),
    });
    divisions.push(StorageDivision {
        kind: StorageCategoryKind::Free,
        label: StorageCategoryKind::Free.label().into(),
        bytes: free_bytes,
        color_hex: StorageCategoryKind::Free.color_hex(),
    });

    DiskBreakdown {
        drive_label,
        total_bytes,
        used_bytes,
        free_bytes,
        divisions,
    }
}

/// Inspect the primary system drive and measure safe reclaimable cache/temp categories.
pub fn disk_summary() -> DiskSummary {
    let (_, root) = system_drive_root();
    let (total_bytes, used_bytes, free_bytes) = drive_totals(&root);
    let targets = scan_cleanup_targets();
    let reclaimable_bytes: u64 = targets.iter().filter(|t| t.default_checked).map(|t| t.bytes).sum();
    let categories = targets
        .into_iter()
        .map(|t| CleanupCategory {
            kind: t.kind,
            bytes: t.bytes,
            file_count: t.file_count,
        })
        .collect();
    DiskSummary {
        total_bytes,
        used_bytes,
        free_bytes,
        reclaimable_bytes,
        categories,
    }
}

/// Run safe Disk Cleanup for the selected target IDs with live progress callback `(frac, current_label)`.
pub fn run_cleanup(ids: &[String], mut on_progress: impl FnMut(f32, &str)) -> CleanupReport {
    let kinds: Vec<CleanupKind> = ids.iter().filter_map(|id| CleanupKind::from_id(id)).collect();
    run_cleanup_kinds(&kinds, &mut on_progress)
}

fn run_cleanup_kinds(kinds: &[CleanupKind], on_progress: &mut dyn FnMut(f32, &str)) -> CleanupReport {
    let mut report = CleanupReport::default();
    let total = kinds.len().max(1) as f32;
    for (idx, &kind) in kinds.iter().enumerate() {
        on_progress(idx as f32 / total, kind.label());
        if kind == CleanupKind::RecycleBin {
            let (before_bytes, before_items) = recycle_bin_stats();
            if before_bytes > 0 || before_items > 0 {
                let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
                if unsafe { SHEmptyRecycleBinW(None, None, flags).is_ok() } {
                    let (after_bytes, after_items) = recycle_bin_stats();
                    report.freed_bytes = report.freed_bytes.saturating_add(before_bytes.saturating_sub(after_bytes));
                    report.files_removed = report.files_removed.saturating_add(before_items.saturating_sub(after_items));
                }
            }
            continue;
        }
        let filter = filter_for(kind);
        for dir in dirs_for(kind) {
            clean_dir_contents(&dir, filter, 5, &mut report);
        }
    }
    on_progress(1.0, "Done");
    invalidate_breakdown_cache();
    report
}

/// Safely clean only the selected cache/temp categories (skipping in-use/locked files without error).
pub fn clean_disk(categories: &[CleanupKind]) -> CleanupReport {
    run_cleanup_kinds(categories, &mut |_, _| {})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_and_cleans_temp_sandbox_safely() {
        let dir = std::env::temp_dir().join(format!("lumo-disk-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sub = dir.join("nested");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join("thumbcache_96.db"), vec![1u8; 2048]).unwrap();
        std::fs::write(dir.join("keep.txt"), vec![2u8; 1024]).unwrap();
        std::fs::write(sub.join("junk.tmp"), vec![3u8; 512]).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut budget = 1000;
        let (tb, tc) = scan_dir_bounded(&dir, FileFilter::ThumbOnly, 4, &mut budget, deadline);
        assert_eq!((tb, tc), (2048, 1));

        // Thumbnail-only mode must remove ONLY thumbcache_*.db and preserve other files.
        let mut rep = CleanupReport::default();
        clean_dir_contents(&dir, FileFilter::ThumbOnly, 4, &mut rep);
        assert_eq!((rep.freed_bytes, rep.files_removed), (2048, 1));
        assert!(dir.join("keep.txt").is_file());
        assert!(sub.join("junk.tmp").is_file());

        // Full cache cleanup removes remaining files and nested empty dirs without removing root.
        let mut rep2 = CleanupReport::default();
        clean_dir_contents(&dir, FileFilter::All, 4, &mut rep2);
        assert_eq!((rep2.freed_bytes, rep2.files_removed), (1536, 2));
        assert!(dir.is_dir());
        assert!(!dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_breakdown_and_cleanup_targets_are_fast_and_consistent() {
        let b = scan_disk_breakdown();
        assert!(b.total_bytes > 0);
        assert_eq!(b.divisions.len(), 8);
        let div_sum: u64 = b.divisions.iter().map(|d| d.bytes).sum();
        assert_eq!(div_sum, b.total_bytes);

        let targets = scan_cleanup_targets();
        assert_eq!(targets.len(), CleanupKind::ALL.len());
        assert_eq!(targets.iter().filter(|t| !t.deep).count(), 8);
        assert_eq!(targets.iter().filter(|t| t.deep).count(), 5);
        for t in &targets {
            if t.deep {
                assert!(!t.default_checked, "Deep target {:?} must be opt-in / unchecked by default", t.kind);
            } else {
                assert!(t.default_checked, "Quick target {:?} should be checked by default", t.kind);
            }
        }
        assert!(targets.iter().any(|t| t.kind == CleanupKind::WindowsUpdate && t.deep));
        assert!(targets.iter().any(|t| t.kind == CleanupKind::AppCaches && t.deep));
        assert!(targets.iter().any(|t| t.kind == CleanupKind::DevCaches && t.deep));
        assert!(targets.iter().any(|t| t.kind == CleanupKind::WindowsLogs && t.deep));
        assert!(targets.iter().any(|t| t.kind == CleanupKind::OldInstallers && t.deep));
    }
}
