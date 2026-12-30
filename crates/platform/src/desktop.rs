//! Safe native Windows desktop helpers for Smooth's clean desktop/bar context menus.
//!
//! Never injects into `explorer.exe` and never adds background polling or resident threads.
use crate::util::{hwnd, open, run, take};
use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconSize {
    Large,
    Medium,
    Small,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortBy {
    Name,
    Size,
    ItemType,
    DateModified,
}

// Standard Explorer `SHELLDLL_DefView` command IDs (posted cleanly via `PostMessageW`, zero injection).
const CMD_VIEW_LARGE: usize = 0x704D;
const CMD_VIEW_MEDIUM: usize = 0x704E;
const CMD_VIEW_SMALL: usize = 0x704F;
const CMD_REFRESH: usize = 0x7103;
const CMD_TOGGLE_ICONS: usize = 0x7402;
const CMD_SORT_NAME: usize = 0x7602;
const CMD_SORT_SIZE: usize = 0x7603;
const CMD_SORT_TYPE: usize = 0x7604;
const CMD_SORT_DATE: usize = 0x7605;

/// Locate Explorer's desktop `SHELLDLL_DefView` window (lives under `Progman` or a `WorkerW`).
fn desktop_def_view() -> Option<HWND> {
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), None) {
            if let Ok(v) = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None) {
                if !v.is_invalid() {
                    return Some(v);
                }
            }
        }
        let mut found = HWND::default();
        unsafe extern "system" fn check(h: HWND, l: LPARAM) -> BOOL {
            unsafe {
                if let Ok(v) = FindWindowExW(Some(h), None, w!("SHELLDLL_DefView"), None) {
                    if !v.is_invalid() {
                        *(l.0 as *mut HWND) = v;
                        return false.into();
                    }
                }
                true.into()
            }
        }
        let _ = EnumWindows(Some(check), LPARAM(&mut found as *mut HWND as isize));
        (!found.is_invalid()).then_some(found)
    }
}

fn post_desktop_cmd(cmd: usize) -> bool {
    let Some(v) = desktop_def_view() else { return false };
    unsafe { PostMessageW(Some(v), WM_COMMAND, WPARAM(cmd), LPARAM(0)).is_ok() }
}

/// Whether `h` is part of the Windows desktop surface (`Progman`, `WorkerW`, `SHELLDLL_DefView`,
/// or the desktop `SysListView32` icon host).
pub fn is_desktop_window(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    let w = hwnd(h);
    let class_of = |win: HWND| {
        let mut b = [0u16; 64];
        let n = unsafe { GetClassNameW(win, &mut b) };
        String::from_utf16_lossy(&b[..n.max(0) as usize])
    };
    let cls = class_of(w);
    if matches!(cls.as_str(), "Progman" | "SHELLDLL_DefView") {
        return true;
    }
    if cls == "WorkerW" {
        return unsafe { FindWindowExW(Some(w), None, w!("SHELLDLL_DefView"), None).is_ok() };
    }
    if cls == "SysListView32" {
        if let Ok(parent) = unsafe { GetParent(w) } {
            return class_of(parent) == "SHELLDLL_DefView";
        }
    }
    false
}

/// The current user's Desktop folder path.
pub fn desktop_dir() -> Option<PathBuf> {
    unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok().map(take).filter(|p| !p.is_empty()).map(PathBuf::from) }
}

/// Refresh desktop icons and shell folder view cleanly.
pub fn refresh() -> bool {
    let posted = post_desktop_cmd(CMD_REFRESH);
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
    posted
}

/// Whether desktop icons are currently shown.
pub fn icons_visible() -> bool {
    let Some(v) = desktop_def_view() else { return true };
    unsafe {
        FindWindowExW(Some(v), None, w!("SysListView32"), None).is_ok_and(|lv| IsWindowVisible(lv).as_bool())
    }
}

/// Toggle "Show desktop icons" on Explorer's desktop view.
pub fn toggle_icons() -> bool {
    post_desktop_cmd(CMD_TOGGLE_ICONS)
}

/// Switch desktop icon size (`Large`, `Medium`, `Small`).
pub fn set_icon_size(size: IconSize) -> bool {
    post_desktop_cmd(match size {
        IconSize::Large => CMD_VIEW_LARGE,
        IconSize::Medium => CMD_VIEW_MEDIUM,
        IconSize::Small => CMD_VIEW_SMALL,
    })
}

/// Sort desktop icons by Name, Size, Item type, or Date modified.
pub fn sort_by(sort: SortBy) -> bool {
    post_desktop_cmd(match sort {
        SortBy::Name => CMD_SORT_NAME,
        SortBy::Size => CMD_SORT_SIZE,
        SortBy::ItemType => CMD_SORT_TYPE,
        SortBy::DateModified => CMD_SORT_DATE,
    })
}

fn unique_path(dir: &Path, stem: &str, ext: Option<&str>) -> PathBuf {
    let make = |n: u32| match (n, ext) {
        (0, Some(e)) => dir.join(format!("{stem}.{e}")),
        (0, None) => dir.join(stem),
        (_, Some(e)) => dir.join(format!("{stem} ({n}).{e}")),
        (_, None) => dir.join(format!("{stem} ({n})")),
    };
    for n in 0..1000 {
        let candidate = make(n);
        if !candidate.exists() {
            return candidate;
        }
    }
    make(1000)
}

/// Create a new uniquely named folder on the Desktop and notify Explorer.
pub fn create_new_folder(base_name: &str) -> Option<PathBuf> {
    let dir = desktop_dir()?;
    let stem = if base_name.trim().is_empty() { "New folder" } else { base_name.trim() };
    let path = unique_path(&dir, stem, None);
    std::fs::create_dir(&path).ok()?;
    let wide = HSTRING::from(path.as_os_str());
    unsafe {
        SHChangeNotify(SHCNE_MKDIR, SHCNF_PATHW, Some(wide.as_ptr() as *const _), None);
    }
    Some(path)
}

/// Create a new uniquely named `.txt` file on the Desktop and notify Explorer.
pub fn create_new_text_file(base_name: &str) -> Option<PathBuf> {
    let dir = desktop_dir()?;
    let stem = if base_name.trim().is_empty() { "New Text Document" } else { base_name.trim().trim_end_matches(".txt") };
    let path = unique_path(&dir, stem, Some("txt"));
    std::fs::write(&path, b"").ok()?;
    let wide = HSTRING::from(path.as_os_str());
    unsafe {
        SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW, Some(wide.as_ptr() as *const _), None);
    }
    Some(path)
}

/// Open Windows Terminal (or PowerShell / cmd fallback) inside the user's Desktop directory.
pub fn open_terminal() -> bool {
    let dir = desktop_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| ".".into());
    run("wt.exe", &format!("-d \"{dir}\""), false) || run("powershell.exe", &format!("-NoExit -Command Set-Location -LiteralPath '{dir}'"), false) || run("cmd.exe", &format!("/k cd /d \"{dir}\""), false)
}

/// Open Windows Display Settings.
pub fn open_display_settings() -> bool {
    open("ms-settings:display")
}

/// Open Windows Personalization Settings.
pub fn open_personalize() -> bool {
    open("ms-settings:personalization")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_path_appends_numbers_when_taken() {
        let dir = std::env::temp_dir().join(format!("smooth-desktop-uniq-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let first = unique_path(&dir, "New folder", None);
        assert_eq!(first, dir.join("New folder"));
        std::fs::create_dir(&first).unwrap();
        let second = unique_path(&dir, "New folder", None);
        assert_eq!(second, dir.join("New folder (1)"));

        let f0 = unique_path(&dir, "Note", Some("txt"));
        assert_eq!(f0, dir.join("Note.txt"));
        std::fs::write(&f0, b"").unwrap();
        let f1 = unique_path(&dir, "Note", Some("txt"));
        assert_eq!(f1, dir.join("Note (1).txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
