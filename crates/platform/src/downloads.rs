//! Event-driven live browser downloads & Windows Explorer file-copy monitor.
//!
//! - Uses overlapped `ReadDirectoryChangesW` on `%USERPROFILE%\Downloads` so it sleeps completely
//!   on an OS event handle (**0% idle CPU**) until a browser creates/writes/renames a `.crdownload`,
//!   `.part`, `.tmp`, or `.opdownload` file.
//! - While a download is active (or on demand), samples real file growth speed (`speed_bps`) and
//!   emits `completed: true` with the final renamed file path as soon as the temp suffix disappears.
//! - Also inspects active Windows Explorer copy/move progress dialogs (`OperationStatusWindow`,
//!   e.g. `"42% complete"`) when present.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::{BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, INVALID_HANDLE_VALUE, LPARAM,
    WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
    FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextW, IsWindowVisible,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferKind {
    Download,
    FileCopy,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LiveTransfer {
    pub id: String,
    pub kind: TransferKind,
    pub name: String,
    pub path: Option<PathBuf>,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub speed_bps: u64,
    pub pct: Option<f32>,
    pub completed: bool,
}

const TEMP_SUFFIXES: [&str; 5] = [".crdownload", ".part", ".opdownload", ".download", ".tmp"];

/// If `file_name` is an active browser temporary download (e.g. `lumo.exe.crdownload`,
/// `archive.zip.part`), returns `Some(display_name)` with the temp suffix stripped.
pub fn parse_temp_download_name(file_name: &str) -> Option<String> {
    let trimmed = file_name.trim();
    if trimmed.is_empty() || trimmed.starts_with("~$") {
        return None;
    }
    let low = trimmed.to_ascii_lowercase();
    for suffix in TEMP_SUFFIXES {
        if low.ends_with(suffix) && trimmed.len() > suffix.len() {
            let base = trimmed[..trimmed.len() - suffix.len()].trim();
            if base.is_empty() {
                return None;
            }
            // Ignore Chrome internal unconfirmed random placeholder before real name arrives? Keep readable!
            if let Some(rest) = base.strip_prefix("Unconfirmed ") {
                let digits = rest.trim();
                if digits.chars().all(|c| c.is_ascii_digit()) {
                    return Some("Downloading file".into());
                }
            }
            return Some(base.to_string());
        }
    }
    None
}

/// Parse an Explorer `OperationStatusWindow` title such as `"42% complete"`,
/// `"Copying 3 items (68% complete)"`, or localized `"68 % abgeschlossen"` into a `0.0..=1.0` ratio.
pub fn parse_explorer_copy_pct(title: &str) -> Option<f32> {
    let bytes = title.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'%' {
            let mut end = i;
            while end > 0 && bytes[end - 1].is_ascii_whitespace() {
                end -= 1;
            }
            let mut start = end;
            while start > 0 && bytes[start - 1].is_ascii_digit() {
                start -= 1;
            }
            if start < end {
                if let Ok(pct) = title[start..end].parse::<u32>() {
                    if pct <= 100 {
                        return Some((pct as f32) / 100.0);
                    }
                }
            }
        }
    }
    None
}

/// Lightweight snapshot of active Windows Explorer copy/move progress dialogs (`OperationStatusWindow`).
pub fn poll_explorer_copies() -> Vec<LiveTransfer> {
    let mut found: Vec<(isize, String)> = Vec::new();
    unsafe extern "system" fn cb(hwnd: windows::Win32::Foundation::HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut cls = [0u16; 64];
            let n = GetClassNameW(hwnd, &mut cls) as usize;
            if n == 0 {
                return BOOL(1);
            }
            let class_name = String::from_utf16_lossy(&cls[..n]);
            if class_name == "OperationStatusWindow" {
                let mut title = [0u16; 256];
                let tn = GetWindowTextW(hwnd, &mut title) as usize;
                let t = String::from_utf16_lossy(&title[..tn]).trim().to_string();
                let list = &mut *(lparam.0 as *mut Vec<(isize, String)>);
                list.push((hwnd.0 as isize, t));
            }
            BOOL(1)
        }
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut found as *mut _ as isize));
    }
    found
        .into_iter()
        .map(|(h, title)| {
            let pct = parse_explorer_copy_pct(&title);
            let name = if title.is_empty() { "File transfer".into() } else { title };
            LiveTransfer {
                id: format!("copy:{h}"),
                kind: TransferKind::FileCopy,
                name,
                path: None,
                bytes_done: 0,
                bytes_total: None,
                speed_bps: 0,
                pct,
                completed: pct.is_some_and(|p| p >= 0.999),
            }
        })
        .collect()
}

fn downloads_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .map(|u| PathBuf::from(u).join("Downloads"))
        .filter(|p| p.is_dir())
}

#[derive(Clone, Debug)]
struct TrackedDownload {
    temp_path: PathBuf,
    display_name: String,
    bytes_done: u64,
    speed_bps: u64,
    last_sample: Instant,
}

#[derive(Clone, Debug)]
struct CompletedDownload {
    id: String,
    name: String,
    path: PathBuf,
    bytes: u64,
    finished_at: Instant,
}

/// Event-driven watcher for browser downloads in `%USERPROFILE%\Downloads` + Explorer file copies.
pub struct TransferWatcher {
    stop: Arc<AtomicBool>,
    stop_event: isize,
    worker: Option<JoinHandle<()>>,
}

impl TransferWatcher {
    pub fn start(on_change: impl Fn(Vec<LiveTransfer>) + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_ev = unsafe { CreateEventW(None, true, false, None).ok() };
        let stop_event_raw = stop_ev.map_or(0, |h| h.0 as isize);
        let stop_bg = Arc::clone(&stop);

        let worker = thread::Builder::new()
            .name("lumo-transfers".into())
            .spawn(move || {
                run_watcher(stop_bg, stop_event_raw, Box::new(on_change));
            })
            .ok();

        Self { stop, stop_event: stop_event_raw, worker }
    }
}

impl Drop for TransferWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if self.stop_event != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(self.stop_event as *mut _));
            }
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        if self.stop_event != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(self.stop_event as *mut _));
            }
            self.stop_event = 0;
        }
    }
}

fn scan_initial_temps(dir: &Path, active: &mut HashMap<String, TrackedDownload>) {
    let now = Instant::now();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let fname = entry.file_name().to_string_lossy().into_owned();
        if let Some(display) = parse_temp_download_name(&fname) {
            let path = entry.path();
            let bytes = entry.metadata().map_or(0, |m| m.len());
            active.insert(
                fname.to_ascii_lowercase(),
                TrackedDownload {
                    temp_path: path,
                    display_name: display,
                    bytes_done: bytes,
                    speed_bps: 0,
                    last_sample: now,
                },
            );
        }
    }
}

fn snapshot_transfers(
    active: &mut HashMap<String, TrackedDownload>,
    completed: &mut Vec<CompletedDownload>,
    dir: &Path,
) -> Vec<LiveTransfer> {
    let now = Instant::now();
    // Prune completed banners older than 12 seconds so idle list returns to empty cleanly.
    completed.retain(|c| now.duration_since(c.finished_at) < Duration::from_secs(12));

    let mut gone = Vec::new();
    for (key, tr) in active.iter_mut() {
        if let Ok(meta) = std::fs::metadata(&tr.temp_path) {
            let sz = meta.len();
            let dt = now.duration_since(tr.last_sample).as_secs_f64();
            if dt >= 0.25 {
                let delta = sz.saturating_sub(tr.bytes_done);
                let inst_bps = (delta as f64 / dt) as u64;
                tr.speed_bps = if tr.speed_bps == 0 {
                    inst_bps
                } else {
                    (tr.speed_bps * 3 + inst_bps) / 4
                };
                tr.bytes_done = sz;
                tr.last_sample = now;
            }
        } else {
            gone.push(key.clone());
        }
    }
    for key in gone {
        if let Some(tr) = active.remove(&key) {
            let candidate = dir.join(&tr.display_name);
            if candidate.is_file() {
                let bytes = std::fs::metadata(&candidate).map_or(tr.bytes_done, |m| m.len());
                completed.push(CompletedDownload {
                    id: format!("dl:{}", tr.display_name.to_ascii_lowercase()),
                    name: tr.display_name,
                    path: candidate,
                    bytes,
                    finished_at: now,
                });
            }
        }
    }

    let mut out = Vec::with_capacity(active.len() + completed.len());
    for (key, tr) in active.iter() {
        out.push(LiveTransfer {
            id: format!("dl:{key}"),
            kind: TransferKind::Download,
            name: tr.display_name.clone(),
            path: Some(tr.temp_path.clone()),
            bytes_done: tr.bytes_done,
            bytes_total: None,
            speed_bps: tr.speed_bps,
            pct: None,
            completed: false,
        });
    }
    for c in completed.iter() {
        out.push(LiveTransfer {
            id: c.id.clone(),
            kind: TransferKind::Download,
            name: c.name.clone(),
            path: Some(c.path.clone()),
            bytes_done: c.bytes,
            bytes_total: Some(c.bytes),
            speed_bps: 0,
            pct: Some(1.0),
            completed: true,
        });
    }
    out.extend(poll_explorer_copies());
    out.sort_by(|a, b| a.completed.cmp(&b.completed).then_with(|| a.name.cmp(&b.name)));
    out
}

fn run_watcher(stop: Arc<AtomicBool>, stop_event_raw: isize, on_change: Box<dyn Fn(Vec<LiveTransfer>) + Send>) {
    let Some(dir) = downloads_dir() else { return };
    let stop_h = HANDLE(stop_event_raw as *mut _);
    let hdir = unsafe {
        CreateFileW(
            PCWSTR(HSTRING::from(dir.as_os_str()).as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    };
    let Ok(hdir) = hdir else { return };
    if hdir == INVALID_HANDLE_VALUE {
        return;
    }
    let Ok(io_ev) = (unsafe { CreateEventW(None, true, false, None) }) else {
        unsafe { let _ = CloseHandle(hdir); }
        return;
    };

    let mut active: HashMap<String, TrackedDownload> = HashMap::new();
    let mut completed: Vec<CompletedDownload> = Vec::new();
    let mut last_emitted: Vec<LiveTransfer> = Vec::new();
    scan_initial_temps(&dir, &mut active);
    if !active.is_empty() {
        let snap = snapshot_transfers(&mut active, &mut completed, &dir);
        on_change(snap.clone());
        last_emitted = snap;
    }

    let mut buf = vec![0u8; 8192];
    let mut pending_old_temp: Option<String> = None;

    while !stop.load(Ordering::Acquire) {
        unsafe {
            let _ = ResetEvent(io_ev);
        }
        let mut ov = OVERLAPPED { hEvent: io_ev, ..Default::default() };
        let ok = unsafe {
            ReadDirectoryChangesW(
                hdir,
                buf.as_mut_ptr() as *mut _,
                buf.len() as u32,
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE,
                None,
                Some(&mut ov),
                None,
            )
        };
        if ok.is_err() && unsafe { GetLastError() } != ERROR_IO_PENDING {
            break;
        }

        // Wait cleanly on OS handles: 0% CPU when idle (4000ms wake only to detect Explorer copy dialogs,
        // or 600ms while a download is actively in progress to refresh speed_bps!).
        let handles = [stop_h, io_ev];
        loop {
            if stop.load(Ordering::Acquire) {
                unsafe { let _ = CancelIoEx(hdir, Some(&ov)); }
                break;
            }
            let timeout_ms = if !active.is_empty() || !completed.is_empty() { 600 } else { 4000 };
            let wait = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
            if wait == WAIT_OBJECT_0 {
                unsafe { let _ = CancelIoEx(hdir, Some(&ov)); }
                break;
            }
            if wait.0 == WAIT_OBJECT_0.0 + 1 {
                let mut bytes_ret = 0u32;
                if unsafe { GetOverlappedResult(hdir, &ov, &mut bytes_ret, false) }.is_ok() && bytes_ret > 0 {
                    let mut offset = 0usize;
                    let limit = (bytes_ret as usize).min(buf.len());
                    while offset + size_of::<FILE_NOTIFY_INFORMATION>() <= limit {
                        let info = unsafe { &*(buf.as_ptr().add(offset) as *const FILE_NOTIFY_INFORMATION) };
                        let name_bytes = info.FileNameLength as usize;
                        let name_start = offset + std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName);
                        if name_start + name_bytes <= limit {
                            let u16s: Vec<u16> = buf[name_start..name_start + name_bytes]
                                .as_chunks::<2>()
                                .0
                                .iter()
                                .map(|c| u16::from_le_bytes(*c))
                                .collect();
                            let fname = String::from_utf16_lossy(&u16s);
                            let key = fname.to_ascii_lowercase();
                            let now = Instant::now();
                            match info.Action {
                                FILE_ACTION_ADDED | FILE_ACTION_MODIFIED => {
                                    if let Some(display) = parse_temp_download_name(&fname) {
                                        let p = dir.join(&fname);
                                        let sz = std::fs::metadata(&p).map_or(0, |m| m.len());
                                        active.entry(key).or_insert(TrackedDownload {
                                            temp_path: p,
                                            display_name: display,
                                            bytes_done: sz,
                                            speed_bps: 0,
                                            last_sample: now,
                                        });
                                    }
                                }
                                FILE_ACTION_RENAMED_OLD_NAME => {
                                    if active.contains_key(&key) || parse_temp_download_name(&fname).is_some() {
                                        pending_old_temp = Some(key);
                                    }
                                }
                                FILE_ACTION_RENAMED_NEW_NAME => {
                                    if let Some(old_k) = pending_old_temp.take() {
                                        let prev = active.remove(&old_k);
                                        if let Some(display) = parse_temp_download_name(&fname) {
                                            let p = dir.join(&fname);
                                            let sz = std::fs::metadata(&p).map_or(0, |m| m.len());
                                            active.insert(
                                                key,
                                                TrackedDownload {
                                                    temp_path: p,
                                                    display_name: display,
                                                    bytes_done: sz,
                                                    speed_bps: prev.map_or(0, |t| t.speed_bps),
                                                    last_sample: now,
                                                },
                                            );
                                        } else {
                                            let final_path = dir.join(&fname);
                                            let bytes = std::fs::metadata(&final_path).map_or(prev.map_or(0, |t| t.bytes_done), |m| m.len());
                                            completed.push(CompletedDownload {
                                                id: format!("dl:{key}"),
                                                name: fname,
                                                path: final_path,
                                                bytes,
                                                finished_at: now,
                                            });
                                        }
                                    }
                                }
                                FILE_ACTION_REMOVED => {
                                    active.remove(&key);
                                }
                                _ => {}
                            }
                        }
                        if info.NextEntryOffset == 0 {
                            break;
                        }
                        offset += info.NextEntryOffset as usize;
                    }
                }
                let snap = snapshot_transfers(&mut active, &mut completed, &dir);
                if snap != last_emitted {
                    on_change(snap.clone());
                    last_emitted = snap;
                }
                break; // Re-issue ReadDirectoryChangesW
            } else {
                // Periodic tick while active download/copy is running or checking Explorer copy dialogs
                let snap = snapshot_transfers(&mut active, &mut completed, &dir);
                if snap != last_emitted {
                    on_change(snap.clone());
                    last_emitted = snap;
                }
            }
        }
    }

    unsafe {
        let _ = CloseHandle(io_ev);
        let _ = CloseHandle(hdir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_browser_temp_downloads_and_explorer_copy_percentages() {
        assert_eq!(parse_temp_download_name("lumo-v0.9.0.exe.crdownload"), Some("lumo-v0.9.0.exe".into()));
        assert_eq!(parse_temp_download_name("archive.zip.part"), Some("archive.zip".into()));
        assert_eq!(parse_temp_download_name("installer.msi.opdownload"), Some("installer.msi".into()));
        assert_eq!(parse_temp_download_name("Unconfirmed 482910.crdownload"), Some("Downloading file".into()));
        assert_eq!(parse_temp_download_name("finished.pdf"), None);
        assert_eq!(parse_temp_download_name("~$WordDoc.tmp"), None);

        assert_eq!(parse_explorer_copy_pct("42% complete"), Some(0.42));
        assert_eq!(parse_explorer_copy_pct("Copying 12 items (100% complete)"), Some(1.0));
        assert_eq!(parse_explorer_copy_pct("0 %"), Some(0.0));
        assert_eq!(parse_explorer_copy_pct("No percentage here"), None);
    }
}
