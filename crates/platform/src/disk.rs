//! Safe, fast Windows storage breakdown and cache/temp cleanup engine.
//!
//! Strictly limits deletion to OS/browser/shader/thumbnail cache folders and the Windows Recycle
//! Bin — never touches personal documents, desktop, downloads, pictures, or user data.
use std::path::{Path, PathBuf};
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHQueryRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHQUERYRBINFO};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CleanupKind {
    RecycleBin,
    UserTemp,
    WindowsTemp,
    BrowserCaches,
    ShaderCache,
    ThumbnailCache,
}

impl CleanupKind {
    pub const ALL: [CleanupKind; 6] = [
        CleanupKind::RecycleBin,
        CleanupKind::UserTemp,
        CleanupKind::WindowsTemp,
        CleanupKind::BrowserCaches,
        CleanupKind::ShaderCache,
        CleanupKind::ThumbnailCache,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            CleanupKind::RecycleBin => "Recycle Bin",
            CleanupKind::UserTemp => "Temporary files",
            CleanupKind::WindowsTemp => "Windows temp",
            CleanupKind::BrowserCaches => "Browser caches",
            CleanupKind::ShaderCache => "Shader caches",
            CleanupKind::ThumbnailCache => "Thumbnail cache",
        }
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

fn env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|s| !s.is_empty()).map(PathBuf::from)
}

fn recycle_bin_stats() -> (u64, u64) {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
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
            let Some(local) = local else { return vec![] };
            let mut out = Vec::new();
            for rel in [
                r"Google\Chrome\User Data",
                r"Microsoft\Edge\User Data",
                r"BraveSoftware\Brave-Browser\User Data",
                r"BraveSoftware\Brave-Browser-Nightly\User Data",
                r"BraveSoftware\Brave-Browser-Beta\User Data",
            ] {
                out.extend(chromium_cache_dirs(local.join(rel)));
            }
            out.extend(firefox_cache_dirs(&local));
            out
        }
        CleanupKind::ShaderCache => {
            let Some(local) = local else { return vec![] };
            let low = env_path("USERPROFILE").map(|u| u.join(r"AppData\LocalLow"));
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
    }
}

fn is_thumb_cache_file(path: &Path) -> bool {
    let name = path.file_name().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    (name.starts_with("thumbcache_") || name.starts_with("iconcache_")) && name.ends_with(".db")
}

/// Bounded recursive directory size scan (caps recursion depth & entry count to keep scans fast).
fn scan_dir(dir: &Path, thumb_only: bool, depth: u8, budget: &mut usize) -> (u64, u64) {
    if depth == 0 || *budget == 0 {
        return (0, 0);
    }
    let (mut bytes, mut count) = (0u64, 0u64);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if !thumb_only {
                let (b, c) = scan_dir(&path, false, depth - 1, budget);
                bytes = bytes.saturating_add(b);
                count = count.saturating_add(c);
            }
        } else if ft.is_file() {
            if thumb_only && !is_thumb_cache_file(&path) {
                continue;
            }
            if let Ok(m) = entry.metadata() {
                bytes = bytes.saturating_add(m.len());
                count = count.saturating_add(1);
            }
        }
    }
    (bytes, count)
}

/// Safely delete non-locked files inside `dir` without removing `dir` itself.
fn clean_dir_contents(dir: &Path, thumb_only: bool, depth: u8, report: &mut CleanupReport) {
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
            if thumb_only {
                continue;
            }
            clean_dir_contents(&path, false, depth - 1, report);
            let _ = std::fs::remove_dir(&path);
        } else if ft.is_file() {
            if thumb_only && !is_thumb_cache_file(&path) {
                continue;
            }
            let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if std::fs::remove_file(&path).is_ok() {
                report.freed_bytes = report.freed_bytes.saturating_add(sz);
                report.files_removed = report.files_removed.saturating_add(1);
            } else {
                report.skipped_locked = report.skipped_locked.saturating_add(1);
            }
        }
    }
}

/// Inspect the primary system drive (`SystemDrive`, default `C:\`) and measure safe reclaimable
/// cache/temp categories. Run on a worker thread.
pub fn disk_summary() -> DiskSummary {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let root = HSTRING::from(format!("{}\\", drive.trim_end_matches('\\')));
    let (mut free_bytes, mut total_bytes) = (0u64, 0u64);
    unsafe {
        let _ = GetDiskFreeSpaceExW(&root, Some(&mut free_bytes), Some(&mut total_bytes), None);
    }
    let used_bytes = total_bytes.saturating_sub(free_bytes);

    let mut categories = Vec::with_capacity(CleanupKind::ALL.len());
    let mut reclaimable_bytes = 0u64;

    for kind in CleanupKind::ALL {
        let (bytes, file_count) = if kind == CleanupKind::RecycleBin {
            recycle_bin_stats()
        } else {
            let thumb_only = kind == CleanupKind::ThumbnailCache;
            let mut budget = 15_000usize;
            let mut b = 0u64;
            let mut c = 0u64;
            for dir in dirs_for(kind) {
                let (db, dc) = scan_dir(&dir, thumb_only, 5, &mut budget);
                b = b.saturating_add(db);
                c = c.saturating_add(dc);
            }
            (b, c)
        };
        reclaimable_bytes = reclaimable_bytes.saturating_add(bytes);
        categories.push(CleanupCategory { kind, bytes, file_count });
    }

    DiskSummary {
        total_bytes,
        used_bytes,
        free_bytes,
        reclaimable_bytes,
        categories,
    }
}

/// Safely clean only the selected cache/temp categories (skipping in-use/locked files without error)
/// and empty the Recycle Bin silently if requested. Run on a worker thread.
pub fn clean_disk(categories: &[CleanupKind]) -> CleanupReport {
    let mut report = CleanupReport::default();
    for &kind in categories {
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
        let thumb_only = kind == CleanupKind::ThumbnailCache;
        for dir in dirs_for(kind) {
            clean_dir_contents(&dir, thumb_only, 5, &mut report);
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_and_cleans_temp_sandbox_safely() {
        let dir = std::env::temp_dir().join(format!("smooth-disk-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sub = dir.join("nested");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join("thumbcache_96.db"), vec![1u8; 2048]).unwrap();
        std::fs::write(dir.join("keep.txt"), vec![2u8; 1024]).unwrap();
        std::fs::write(sub.join("junk.tmp"), vec![3u8; 512]).unwrap();

        let mut budget = 1000;
        let (tb, tc) = scan_dir(&dir, true, 4, &mut budget);
        assert_eq!((tb, tc), (2048, 1));

        // Thumbnail-only mode must remove ONLY thumbcache_*.db and preserve other files.
        let mut rep = CleanupReport::default();
        clean_dir_contents(&dir, true, 4, &mut rep);
        assert_eq!((rep.freed_bytes, rep.files_removed), (2048, 1));
        assert!(dir.join("keep.txt").is_file());
        assert!(sub.join("junk.tmp").is_file());

        // Full cache cleanup removes remaining files and nested empty dirs without removing root.
        let mut rep2 = CleanupReport::default();
        clean_dir_contents(&dir, false, 4, &mut rep2);
        assert_eq!((rep2.freed_bytes, rep2.files_removed), (1536, 2));
        assert!(dir.is_dir());
        assert!(!dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_summary_reports_valid_system_drive_totals() {
        let s = disk_summary();
        assert!(s.total_bytes > 0);
        assert!(s.used_bytes + s.free_bytes <= s.total_bytes + 4096);
        assert_eq!(s.categories.len(), CleanupKind::ALL.len());
    }
}
