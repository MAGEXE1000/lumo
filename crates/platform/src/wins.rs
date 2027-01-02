//! Open windows: which there are, whose they are, and what can be done with them.
use crate::image::{self, Pixels};
use crate::util::{file_stem, hwnd, id, process_path, reg_keys, reg_text, text};
use crate::Post;
use lumo_core::layout::land;
use lumo_core::{rect, Rect};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    /// The app's own id if it has one.
    pub aumid: String,
    pub exe: String,
    pub pid: u32,
    pub minimized: bool,
    pub monitor: isize,
}

#[derive(Clone)]
struct Owner {
    aumid: String,
    exe: String,
    pid: u32,
}

/// Remembers who owns which window, so listing them is cheap.
#[derive(Default)]
pub struct Lister {
    owners: RefCell<HashMap<isize, Owner>>,
}

fn class(h: HWND) -> String {
    let mut b = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}
fn cloaked(h: HWND) -> bool {
    let mut v = 0u32;
    unsafe {
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut v as *mut _ as _, 4);
    }
    v != 0
}
pub fn title(h: isize) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd(h), &mut b) };
    String::from_utf16_lossy(&b[..n.max(0) as usize])
}

/// A transparent window that lets clicks through.
fn click_through(ex: WINDOW_EX_STYLE) -> bool {
    ex.contains(WS_EX_TRANSPARENT | WS_EX_LAYERED)
}
/// Overlays that never take focus or clicks do not count as full-screen apps.
fn overlay_style(ex: WINDOW_EX_STYLE) -> bool {
    click_through(ex) || ex.contains(WS_EX_NOACTIVATE)
}

/// Would the taskbar show it?
fn on_taskbar(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        if click_through(ex) {
            return false;
        }
        let forced = ex.contains(WS_EX_APPWINDOW);
        if !forced && (ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid())) {
            return false;
        }
        // Apps may ask the taskbar to leave a window out.
        if !GetPropW(h, w!("ITaskList_Deleted")).is_invalid() || cloaked(h) {
            return false;
        }
        !matches!(class(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
    }
}

fn window_aumid(h: HWND) -> Option<String> {
    unsafe {
        let s: IPropertyStore = SHGetPropertyStoreForWindow(h).ok()?;
        let v = s.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let t = v.to_string();
        (!t.is_empty()).then_some(t)
    }
}
fn process_aumid(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 256], 256u32);
        let r = GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr())));
        let _ = CloseHandle(p);
        r.is_ok().then(|| text(&b))
    }
}
fn owner_of(h: HWND) -> Owner {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        // Store apps live inside a frame that belongs to someone else.
        if class(h) == "ApplicationFrameWindow" {
            if let Ok(c) = FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None) {
                GetWindowThreadProcessId(c, Some(&mut pid));
            }
        }
        Owner { aumid: window_aumid(h).or_else(|| process_aumid(pid)).unwrap_or_default(), exe: process_path(pid).unwrap_or_default(), pid }
    }
}

impl Lister {
    /// Front to back.
    pub fn list(&self) -> Vec<Win> {
        unsafe extern "system" fn add(h: HWND, l: LPARAM) -> BOOL {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            true.into()
        }
        let mut all: Vec<HWND> = Vec::with_capacity(256);
        unsafe {
            let _ = EnumWindows(Some(add), LPARAM(&mut all as *mut _ as isize));
        }
        let mut owners = self.owners.borrow_mut();
        let out: Vec<Win> = all
            .into_iter()
            .filter(|h| on_taskbar(*h))
            .filter_map(|h| {
                let t = title(id(h));
                if t.is_empty() {
                    return None;
                }
                let o = {
                    let needs_refresh = owners.get(&id(h)).is_some_and(|cached| {
                        cached.aumid.is_empty() && (cached.exe.is_empty() || cached.exe.to_ascii_lowercase().ends_with("\\applicationframehost.exe"))
                    });
                    if needs_refresh {
                        let fresh = owner_of(h);
                        owners.insert(id(h), fresh.clone());
                        fresh
                    } else {
                        owners.entry(id(h)).or_insert_with(|| owner_of(h)).clone()
                    }
                };
                let monitor = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST).0 as isize };
                Some(Win { hwnd: id(h), title: t, aumid: o.aumid, exe: o.exe, pid: o.pid, minimized: unsafe { IsIconic(h).as_bool() }, monitor })
            })
            .collect();
        let live: std::collections::HashSet<isize> = out.iter().map(|w| w.hwnd).collect();
        owners.retain(|h, _| live.contains(h));
        out
    }
}

/// The icon a window shows for itself. It may have to answer first, so not for the thread of the interface.
pub fn icon(h: isize) -> Option<Pixels> {
    let w = hwnd(h);
    let asked = |kind: u32| unsafe {
        let mut out = 0usize;
        SendMessageTimeoutW(w, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG, 300, Some(&mut out));
        out
    };
    let of_class = |i| unsafe { GetClassLongPtrW(w, i) };
    // These belong to the window and are not ours to destroy.
    let read = |i: usize| (i != 0).then(|| image::from_hicon(HICON(i as _))).flatten();
    let own = [ICON_BIG, ICON_SMALL2, ICON_SMALL].into_iter().find_map(|k| read(asked(k)));
    own.or_else(|| [GCLP_HICON, GCLP_HICONSM].into_iter().find_map(|i| read(of_class(i)))).map(image::trim)
}

pub fn foreground() -> isize {
    unsafe { id(GetForegroundWindow()) }
}
/// Does the program in front show a menu? `known` are the windows on the taskbar, which are none.
pub fn menu_of(process: u32, known: impl Fn(isize) -> bool) -> bool {
    let h = foreground();
    if process == 0 || pid(hwnd(h)) != process {
        return false;
    }
    unsafe {
        // An ordinary menu belongs to a window that stays hidden, others are a window themselves.
        let mut i = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let open = GetGUIThreadInfo(GetWindowThreadProcessId(hwnd(h), None), &mut i).is_ok() && (i.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE)).0 != 0;
        open || !known(h) && IsWindowVisible(hwnd(h)).as_bool() && !IsIconic(hwnd(h)).as_bool()
    }
}
/// The window itself, or the main one if it is a dialog of it.
pub fn root_owner(h: isize) -> isize {
    unsafe { id(GetAncestor(hwnd(h), GA_ROOTOWNER)) }
}
pub fn pid(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
    p
}
pub fn exists(h: isize) -> bool {
    unsafe { IsWindow(Some(hwnd(h))).as_bool() }
}
pub fn activate(h: isize) {
    unsafe {
        let w = hwnd(h);
        // Windows refuses this for programs that run as administrator, but lets us switch to them,
        // which brings them back as well.
        if IsIconic(w).as_bool() && !ShowWindowAsync(w, SW_RESTORE).as_bool() {
            crate::util::foreground(w);
            SwitchToThisWindow(w, true);
        }
    }
    front(h);
}
/// Give it the keyboard, whatever state it is in.
pub fn front(h: isize) {
    // Bring its open dialog, if there is one.
    crate::util::foreground(unsafe { GetLastActivePopup(hwnd(h)) });
}

/// Let whoever wants to come to the front, as far as this is ours to give.
pub fn let_forward() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// Where a window ends up when it is dropped somewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    pub monitor: isize,
    /// What will be seen of it, on the desktop.
    pub seen: Rect,
    /// Its real place, which includes the invisible edges that are there to be grabbed.
    place: Rect,
    maximized: bool,
}
fn from(r: RECT) -> Rect {
    rect(r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32)
}
/// Where window `h` goes when it is dropped at that point of the desktop. A maximised one stays
/// maximised and a full-screen one full-screen, so on the screen they are on they go nowhere.
/// Others keep their size.
pub fn landing(h: isize, x: i32, y: i32) -> Option<Landing> {
    unsafe {
        let w = hwnd(h);
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(w, &mut p).ok()?;
        let info = |m: HMONITOR| {
            let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            GetMonitorInfoW(m, &mut i).as_bool().then_some(i)
        };
        let dpi = |m: HMONITOR| {
            let (mut x, mut y) = (96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            x as f32
        };
        let (was, to) = (MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST));
        let (old, new) = (info(was)?, info(to)?);
        let hidden = IsIconic(w).as_bool();
        let maximized = IsZoomed(w).as_bool() || hidden && p.flags.contains(WPF_RESTORETOMAXIMIZED);
        if maximized && !hidden && was == to {
            return None;
        }
        let mut place = from(p.rcNormalPosition);
        let mut edges = [0.0; 4];
        if !hidden && !maximized {
            let mut r = RECT::default();
            GetWindowRect(w, &mut r).ok()?;
            place = from(r);
            if r == old.rcMonitor {
                let all = from(new.rcMonitor);
                return (was != to).then_some(Landing { monitor: id_of(to), seen: all, place: all, maximized });
            }
            let mut q = RECT::default();
            if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut q as *mut _ as _, size_of::<RECT>() as u32).is_ok() {
                edges = [q.left - r.left, q.top - r.top, r.right - q.right, r.bottom - q.bottom].map(|e| e.max(0) as f32);
            }
        }
        let k = dpi(to) / dpi(was);
        let [l, t, r, b] = edges;
        let seen = land(((place.w - l - r) * k, (place.h - t - b) * k), (x as f32, y as f32), from(new.rcWork));
        let place = rect(seen.x - l * k, seen.y - t * k, seen.w + (l + r) * k, seen.h + (t + b) * k);
        Some(Landing { monitor: id_of(to), seen: if maximized { from(new.rcWork) } else { seen }, place, maximized })
    }
}
/// Move it there. `false` when Windows does not allow it, because the program
/// runs as administrator. A program that hangs moves when it is back.
pub fn move_to(h: isize, l: &Landing) -> bool {
    unsafe {
        let (w, r) = (hwnd(h), l.place);
        if IsIconic(w).as_bool() || IsZoomed(w).as_bool() {
            let p = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                flags: WPF_ASYNCWINDOWPLACEMENT,
                showCmd: SW_SHOWNOACTIVATE.0 as u32,
                rcNormalPosition: RECT { left: r.x as i32, top: r.y as i32, right: r.right() as i32, bottom: r.bottom() as i32 },
                ..Default::default()
            };
            if SetWindowPlacement(w, &p).is_err() {
                return false;
            }
        }
        // On a screen with another scale it changes its size by itself, so it is told twice.
        for _ in 0..2 {
            if SetWindowPos(w, None, r.x as i32, r.y as i32, r.w as i32, r.h as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_err() {
                return false;
            }
        }
        if l.maximized {
            let _ = ShowWindowAsync(w, SW_MAXIMIZE);
        }
        true
    }
}
fn id_of(m: HMONITOR) -> isize {
    m.0 as isize
}

/// Window arrangement modes for Spaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceLayout {
    /// Launch / focus apps without forcing positions (or restore captured rects if provided).
    Free,
    /// Two equal side-by-side columns.
    Halves,
    /// Main focus window (~62% left) with secondary windows stacked (~38% right).
    Focus,
    /// Three equal vertical columns.
    Thirds,
    /// Balanced 2D grid (2×2 for 4 apps, 3×2 for 5–6 apps, etc.).
    Grid,
}

/// Snapshot of a currently visible user window for Spaces' `"Keep what's open"` capture.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenAppSnapshot {
    pub hwnd: isize,
    pub title: String,
    pub aumid: String,
    pub exe: String,
    pub pid: u32,
    pub monitor: isize,
    pub minimized: bool,
    /// Visible frame bounds on the desktop (excluding invisible DWM resize borders).
    pub bounds: Option<Rect>,
}

/// Target app or URL belonging to a Space.
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceTarget {
    /// Launch target: `shell:AppsFolder` AUMID, full `.exe`/`.lnk` path, `steam://...`, or `https://...` URL.
    pub target: String,
    /// Optional known executable path to bind an already-open window without opening a duplicate.
    pub exe: String,
    /// Optional saved visible rectangle (applied when `layout == SpaceLayout::Free`).
    pub bounds: Option<Rect>,
}

/// Capture currently visible non-minimized user app windows (excluding Smooth itself) for
/// Spaces' `"Keep what's open"`. Pass `Some(monitor)` to restrict to one monitor.
pub fn snapshot_open_apps(monitor: Option<isize>) -> Vec<OpenAppSnapshot> {
    let self_pid = unsafe { GetCurrentProcessId() };
    let lister = Lister::default();
    lister
        .list()
        .into_iter()
        .filter(|w| w.pid != self_pid && !w.minimized && monitor.is_none_or(|m| w.monitor == m))
        .map(|w| OpenAppSnapshot {
            bounds: rect_of(w.hwnd),
            hwnd: w.hwnd,
            title: w.title,
            aumid: w.aumid,
            exe: w.exe,
            pid: w.pid,
            monitor: w.monitor,
            minimized: w.minimized,
        })
        .collect()
}

/// Compute crisp, flush visible tile rectangles inside `work_area` for `count` windows under `layout`.
pub fn space_tile_rects(count: usize, layout: SpaceLayout, work_area: Rect, gap: f32) -> Vec<Rect> {
    if count == 0 || layout == SpaceLayout::Free || work_area.w <= 0.0 || work_area.h <= 0.0 {
        return vec![];
    }
    let g = gap.max(0.0);
    let inner = rect(work_area.x + g, work_area.y + g, (work_area.w - 2.0 * g).max(1.0), (work_area.h - 2.0 * g).max(1.0));
    if count == 1 {
        return vec![inner];
    }
    let split_h = |area: Rect, n: usize| -> Vec<Rect> {
        let w = ((area.w - g * (n.saturating_sub(1)) as f32) / n as f32).max(1.0);
        (0..n).map(|i| rect(area.x + i as f32 * (w + g), area.y, w, area.h)).collect()
    };
    let split_v = |area: Rect, n: usize| -> Vec<Rect> {
        let h = ((area.h - g * (n.saturating_sub(1)) as f32) / n as f32).max(1.0);
        (0..n).map(|i| rect(area.x, area.y + i as f32 * (h + g), area.w, h)).collect()
    };
    match layout {
        SpaceLayout::Free => vec![],
        SpaceLayout::Halves => {
            let cols = split_h(inner, 2);
            if count == 2 {
                cols
            } else {
                let mut out = vec![cols[0]];
                out.extend(split_v(cols[1], count - 1));
                out
            }
        }
        SpaceLayout::Focus => {
            let left_w = ((inner.w - g) * 0.62).round().max(1.0);
            let right_x = inner.x + left_w + g;
            let right_w = (inner.right() - right_x).max(1.0);
            let left = rect(inner.x, inner.y, left_w, inner.h);
            let right = rect(right_x, inner.y, right_w, inner.h);
            let mut out = vec![left];
            out.extend(split_v(right, count - 1));
            out
        }
        SpaceLayout::Thirds => {
            if count == 2 {
                split_h(inner, 2)
            } else if count == 3 {
                split_h(inner, 3)
            } else {
                let cols = split_h(inner, 3);
                let mut out = vec![cols[0], cols[1]];
                out.extend(split_v(cols[2], count - 2));
                out
            }
        }
        SpaceLayout::Grid => {
            let cols = (count as f32).sqrt().ceil() as usize;
            let rows = count.div_ceil(cols);
            let row_rects = split_v(inner, rows);
            let mut out = Vec::with_capacity(count);
            let mut left = count;
            for r in row_rects {
                let in_row = left.min(cols);
                out.extend(split_h(r, in_row));
                left -= in_row;
            }
            out
        }
    }
}

/// Place window `h` so its visible DWM frame (`DWMWA_EXTENDED_FRAME_BOUNDS`) sits flush on `visible`
/// without invisible resize-shadow overlap. Restores minimized/maximized windows cleanly first.
pub fn place_window_visible(h: isize, visible: Rect) -> bool {
    unsafe {
        let w = hwnd(h);
        if !IsWindow(Some(w)).as_bool() {
            return false;
        }
        if IsIconic(w).as_bool() || IsZoomed(w).as_bool() {
            let _ = ShowWindow(w, SW_RESTORE);
        }
        let mut wr = RECT::default();
        let mut ext = RECT::default();
        let edges = if GetWindowRect(w, &mut wr).is_ok()
            && DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut ext as *mut _ as _, size_of::<RECT>() as u32).is_ok()
        {
            [
                (ext.left - wr.left).max(0) as f32,
                (ext.top - wr.top).max(0) as f32,
                (wr.right - ext.right).max(0) as f32,
                (wr.bottom - ext.bottom).max(0) as f32,
            ]
        } else {
            [0.0; 4]
        };
        let x = (visible.x - edges[0]).round() as i32;
        let y = (visible.y - edges[1]).round() as i32;
        let width = (visible.w + edges[0] + edges[2]).round().max(120.0) as i32;
        let height = (visible.h + edges[1] + edges[3]).round().max(100.0) as i32;
        // Set twice so cross-DPI monitor transitions settle at the exact physical frame size.
        let mut ok = true;
        for _ in 0..2 {
            if SetWindowPos(w, None, x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE).is_err() {
                ok = false;
                break;
            }
        }
        ok
    }
}

/// Compute the clamped frame for an already-maximized window on a monitor whose work area changed
/// (e.g. after Lumo reserved its edge strip). Returns `Some(work_rect)` when `win_rect` extends
/// past `work_rect` by more than 2 px, or `None` when it already sits cleanly inside `work_rect`.
pub fn clamped_maximized_rect(win_rect: Rect, work_rect: Rect) -> Option<Rect> {
    if work_rect.w <= 100.0 || work_rect.h <= 100.0 {
        return None;
    }
    let overflows = win_rect.x < work_rect.x - 2.0
        || win_rect.y < work_rect.y - 2.0
        || win_rect.right() > work_rect.right() + 2.0
        || win_rect.bottom() > work_rect.bottom() + 2.0;
    overflows.then_some(work_rect)
}

/// Gently nudge any already-maximized non-fullscreen user window on `monitor_id` so it never sits
/// hidden underneath Lumo's reserved bar strip (`SWP_NOACTIVATE | SWP_NOZORDER`). Skips whenever
/// a fullscreen game is active so game swapchains are never disturbed.
pub fn clamp_maximized_windows(monitor_id: isize, work_rect: Rect) -> usize {
    if monitor_id == 0 || work_rect.w <= 100.0 || work_rect.h <= 100.0 || game_running() {
        return 0;
    }
    let lister = Lister::default();
    let mut nudged = 0usize;
    for w in lister.list() {
        if w.monitor != monitor_id || w.minimized || fullscreen(w.hwnd).is_some() {
            continue;
        }
        unsafe {
            let h = hwnd(w.hwnd);
            if !IsWindow(Some(h)).as_bool() || !IsZoomed(h).as_bool() {
                continue;
            }
            let Some(cur) = rect_of(w.hwnd) else { continue };
            let Some(target) = clamped_maximized_rect(cur, work_rect) else { continue };
            let mut wr = RECT::default();
            let mut ext = RECT::default();
            let edges = if GetWindowRect(h, &mut wr).is_ok()
                && DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut ext as *mut _ as _, size_of::<RECT>() as u32).is_ok()
            {
                [
                    (ext.left - wr.left).max(0) as f32,
                    (ext.top - wr.top).max(0) as f32,
                    (wr.right - ext.right).max(0) as f32,
                    (wr.bottom - ext.bottom).max(0) as f32,
                ]
            } else {
                [0.0; 4]
            };
            let x = (target.x - edges[0]).round() as i32;
            let y = (target.y - edges[1]).round() as i32;
            let width = (target.w + edges[0] + edges[2]).round().max(120.0) as i32;
            let height = (target.h + edges[1] + edges[3]).round().max(100.0) as i32;
            if SetWindowPos(h, None, x, y, width, height, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_ok() {
                nudged += 1;
            }
        }
    }
    nudged
}

fn target_is_url(target: &str) -> bool {
    let low = target.trim().to_ascii_lowercase();
    low.starts_with("http://") || low.starts_with("https://")
}

fn window_matches_space_target(w: &Win, target: &SpaceTarget) -> bool {
    let t_low = target.target.trim().to_ascii_lowercase();
    if !t_low.is_empty() && !w.aumid.is_empty() && w.aumid.eq_ignore_ascii_case(&t_low) {
        return true;
    }
    // Match UWP `Family!App` against a window whose exe sits inside `WindowsApps\<Name>_*__<Pub>\`.
    if let Some((fam, _)) = t_low.split_once('!') {
        if let Some((pkg_name, pub_id)) = fam.rsplit_once('_') {
            let exe_low = crate::apps::normalize_path(&w.exe);
            if exe_low.contains("\\windowsapps\\") && exe_low.contains(&format!("\\{pkg_name}_")) && exe_low.contains(&format!("__{pub_id}\\")) {
                return true;
            }
        }
    }
    let target_exe = if !target.exe.is_empty() {
        target.exe.as_str()
    } else if target.target.contains(":\\") {
        target.target.as_str()
    } else {
        ""
    };
    if !target_exe.is_empty() && !w.exe.is_empty() {
        if crate::apps::normalize_path(&w.exe) == crate::apps::normalize_path(target_exe) {
            return true;
        }
        let ws = crate::apps::exe_stem(&w.exe);
        let ts = crate::apps::exe_stem(target_exe);
        if !ws.is_empty() && ws == ts {
            return true;
        }
    }
    false
}

/// Launch any missing apps/URLs in `targets` (or reuse already-open windows) and tile them cleanly
/// into `layout` within `monitor_work_area`. Intended to run on a worker thread.
pub fn launch_and_tile_space(targets: &[SpaceTarget], layout: SpaceLayout, monitor_work_area: Rect, all_at_once: bool) -> Vec<isize> {
    launch_space(targets, layout, monitor_work_area, all_at_once, true)
}

/// Full Spaces launcher & layout applier:
/// - Launches `.exe`, `.lnk`, `steam://`, `https://`, and UWP `shell:AppsFolder\<AUMID>` targets.
/// - Reuses already-open matching windows without spawning duplicates.
/// - When `keep_open == false`, minimizes other unrelated windows on the target monitor first.
/// - Tiles matched windows with `DWMWA_EXTENDED_FRAME_BOUNDS` border compensation (`Free|Halves|Focus|Thirds|Grid`).
pub fn launch_space(targets: &[SpaceTarget], layout: SpaceLayout, monitor_work_area: Rect, all_at_once: bool, keep_open: bool) -> Vec<isize> {
    if targets.is_empty() {
        return vec![];
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    let lister = Lister::default();
    let initial = lister.list();
    let mut initial_hwnds: std::collections::HashSet<isize> = initial.iter().map(|w| w.hwnd).collect();
    let mut assigned: Vec<Option<isize>> = vec![None; targets.len()];
    let mut claimed: std::collections::HashSet<isize> = std::collections::HashSet::new();
    let mut launched_indices: Vec<usize> = Vec::new();

    for (idx, t) in targets.iter().enumerate() {
        if target_is_url(&t.target) {
            let _ = crate::util::open(&t.target);
            launched_indices.push(idx);
            if !all_at_once {
                std::thread::sleep(Duration::from_millis(220));
            }
            continue;
        }
        if let Some(existing) = initial.iter().find(|w| w.pid != self_pid && !claimed.contains(&w.hwnd) && window_matches_space_target(w, t)) {
            claimed.insert(existing.hwnd);
            assigned[idx] = Some(existing.hwnd);
        } else {
            let launched = crate::apps::launch(&t.target, false) || (!t.exe.is_empty() && crate::util::open(&t.exe));
            if launched {
                launched_indices.push(idx);
                if !all_at_once {
                    std::thread::sleep(Duration::from_millis(260));
                }
            }
        }
    }

    if !keep_open {
        let target_mon = crate::util::monitor_at(monitor_work_area.cx() as i32, monitor_work_area.cy() as i32);
        for w in &initial {
            if w.pid != self_pid && !w.minimized && !claimed.contains(&w.hwnd) && (target_mon == 0 || w.monitor == target_mon) {
                minimize(w.hwnd);
            }
        }
    }

    // Wait briefly for newly launched apps to present a visible window (stops early once all appear).
    if !launched_indices.is_empty() {
        let deadline = Instant::now() + Duration::from_millis(5500);
        while Instant::now() < deadline && launched_indices.iter().any(|&i| assigned[i].is_none()) {
            std::thread::sleep(Duration::from_millis(120));
            let now_list = lister.list();
            for &idx in &launched_indices {
                if assigned[idx].is_some() {
                    continue;
                }
                let t = &targets[idx];
                let hit = now_list
                    .iter()
                    .find(|w| w.pid != self_pid && !claimed.contains(&w.hwnd) && window_matches_space_target(w, t))
                    .or_else(|| now_list.iter().find(|w| w.pid != self_pid && !claimed.contains(&w.hwnd) && !initial_hwnds.contains(&w.hwnd)));
                if let Some(w) = hit {
                    claimed.insert(w.hwnd);
                    initial_hwnds.insert(w.hwnd);
                    assigned[idx] = Some(w.hwnd);
                }
            }
        }
    }

    let ordered: Vec<(usize, isize)> = assigned.into_iter().enumerate().filter_map(|(i, h)| h.map(|hwnd| (i, hwnd))).collect();
    apply_space_layout(&ordered, targets, layout, monitor_work_area);
    ordered.into_iter().map(|(_, h)| h).collect()
}

/// Arrange a slice of `(target_index, hwnd)` windows cleanly into `layout` inside `monitor_work_area`.
pub fn apply_space_layout(ordered: &[(usize, isize)], targets: &[SpaceTarget], layout: SpaceLayout, monitor_work_area: Rect) {
    if layout == SpaceLayout::Free {
        for &(idx, h) in ordered {
            if let Some(r) = targets.get(idx).and_then(|t| t.bounds) {
                place_window_visible(h, r);
            }
            activate(h);
        }
    } else {
        let rects = space_tile_rects(ordered.len(), layout, monitor_work_area, 8.0);
        for (&(_, h), r) in ordered.iter().zip(rects) {
            place_window_visible(h, r);
            activate(h);
        }
    }
}

/// Score how well a visible window matches a clicked Windows notification `(aumid, app_name, title, body)`.
/// Prefers an exact app window whose title contains the sender/conversation/group name (`+100`),
/// then any window matching the app by AUMID/exe/description (`+40`).
pub fn score_notification_window(w: &Win, aumid: &str, app_name: &str, title: &str, body: &str) -> u32 {
    let mut score = 0u32;
    let aumid_low = aumid.trim().to_ascii_lowercase();
    let app_low = app_name.trim().to_ascii_lowercase();
    let w_aumid = w.aumid.to_ascii_lowercase();
    let w_exe = crate::apps::normalize_path(&w.exe);
    let w_stem = crate::apps::exe_stem(&w.exe);
    let w_title = w.title.to_ascii_lowercase();

    let app_match = if !aumid_low.is_empty() && !w_aumid.is_empty() && w_aumid == aumid_low {
        score += 60;
        true
    } else if !aumid_low.is_empty() && aumid_low.contains(":\\") && !w_exe.is_empty() && w_exe == crate::apps::normalize_path(aumid) {
        score += 55;
        true
    } else if let Some(fam) = aumid_low.split('!').next().filter(|f| f.contains('_')) {
        let pkg = fam.split('_').next().unwrap_or("");
        if (!w_aumid.is_empty() && w_aumid.starts_with(fam)) || (!pkg.is_empty() && (w_exe.contains(pkg) || w_stem.contains(pkg))) {
            score += 50;
            true
        } else {
            false
        }
    } else if !app_low.is_empty() && ((!w_stem.is_empty() && (app_low.contains(&w_stem) || w_stem.contains(&app_low))) || w_title.contains(&app_low)) {
        score += 35;
        true
    } else {
        false
    };

    if !app_match {
        return 0;
    }

    // Bonus when the window title specifically contains the notification title (e.g. sender/group/chat)
    // or a distinctive prefix token from the title/body.
    let title_low = title.trim().to_ascii_lowercase();
    if title_low.len() >= 3 && w_title.contains(&title_low) {
        score += 100;
    } else {
        for tok in title_low.split([':', '-', '·', '|', ',', '(', ')']).map(str::trim).filter(|s| s.len() >= 3) {
            if w_title.contains(tok) {
                score += 65;
                break;
            }
        }
    }
    let body_first = body.lines().next().unwrap_or("").trim().to_ascii_lowercase();
    if body_first.len() >= 4 && w_title.contains(&body_first) {
        score += 20;
    }
    if !w.minimized {
        score += 5;
    }
    score
}

/// Precisely activate the window/app responsible for a Windows notification:
/// 1. Focuses the best-matching open window (preferring a window whose title matches the sender/group/conversation),
/// 2. Otherwise launches/activates `shell:AppsFolder\<aumid>` (or direct exe path).
pub fn activate_notification(aumid: &str, app_name: &str, title: &str, body: &str) -> bool {
    let self_pid = unsafe { GetCurrentProcessId() };
    let lister = Lister::default();
    let best = lister
        .list()
        .into_iter()
        .filter(|w| w.pid != self_pid)
        .filter_map(|w| {
            let s = score_notification_window(&w, aumid, app_name, title, body);
            (s > 0).then_some((s, w.hwnd))
        })
        .max_by_key(|(s, _)| *s);
    if let Some((_, h)) = best {
        activate(h);
        return true;
    }
    if !aumid.trim().is_empty() {
        return crate::apps::launch(aumid.trim(), false);
    }
    false
}
/// Visible on-screen frame bounds of `h` in desktop physical pixels (excluding invisible resize borders).
pub fn rect_of(h: isize) -> Option<Rect> {
    unsafe {
        let w = hwnd(h);
        if !IsWindow(Some(w)).as_bool() || IsIconic(w).as_bool() {
            return None;
        }
        let mut q = RECT::default();
        if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut q as *mut _ as _, size_of::<RECT>() as u32).is_err() {
            GetWindowRect(w, &mut q).ok()?;
        }
        let r = from(q);
        (r.w >= 24.0 && r.h >= 24.0).then_some(r)
    }
}

/// Where `h` will appear on the desktop when restored from minimized state (physical pixels).
pub fn restore_rect(h: isize) -> Option<Rect> {
    unsafe {
        let w = hwnd(h);
        if !IsWindow(Some(w)).as_bool() {
            return None;
        }
        if !IsIconic(w).as_bool() {
            return rect_of(h);
        }
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(w, &mut p).ok()?;
        let m = MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let has_mon = GetMonitorInfoW(m, &mut info).as_bool();
        if p.flags.contains(WPF_RESTORETOMAXIMIZED) && has_mon {
            return Some(from(info.rcWork));
        }
        let mut r = from(p.rcNormalPosition);
        if has_mon {
            // `rcNormalPosition` is in workspace coordinates relative to `rcWork` origin.
            r = r.offset(info.rcWork.left as f32, info.rcWork.top as f32);
        }
        (r.w >= 24.0 && r.h >= 24.0).then_some(r)
    }
}

/// Fast, ultra-lean downscaled thumbnail snapshot of visible foreground window `h`
/// (`<= max_side` px max edge, capped at 240 px -> ~130 KB transient DIB, < 1.5 ms).
/// Uses direct `StretchBlt` from the composited desktop DC instead of allocating a full-screen
/// `PrintWindow` bitmap (avoiding 33 MB RAM spikes and Chrome/Electron/DX12 UI stalls).
pub fn snapshot(h: isize, max_side: u32) -> Option<Pixels> {
    unsafe {
        let w = hwnd(h);
        if !IsWindow(Some(w)).as_bool() || !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || hung(h) {
            return None;
        }
        // Only capture pixels directly from screen when `w` is currently in the foreground so
        // occluded background windows fall back cleanly to an icon-accented card instead of
        // grabbing pixels of whatever window sits on top of them.
        if GetForegroundWindow() != w {
            return None;
        }
        let mut wr = RECT::default();
        if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut wr as *mut _ as _, size_of::<RECT>() as u32).is_err() {
            GetWindowRect(w, &mut wr).ok()?;
        }
        let sw = (wr.right - wr.left).max(0);
        let sh = (wr.bottom - wr.top).max(0);
        if sw < 24 || sh < 24 || sw > 8192 || sh > 8192 {
            return None;
        }
        let max_side = max_side.clamp(64, 240) as f32;
        let k = (max_side / (sw.max(sh) as f32)).min(1.0);
        let tw = ((sw as f32 * k).round() as i32).max(16);
        let th = ((sh as f32 * k).round() as i32).max(16);

        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return None;
        }
        let dst_dc = CreateCompatibleDC(Some(screen_dc));
        if dst_dc.is_invalid() {
            ReleaseDC(None, screen_dc);
            return None;
        }
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: tw,
                biHeight: -th,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dst_bmp = CreateDIBSection(Some(dst_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        let out = dst_bmp.and_then(|bmp| {
            if bits.is_null() {
                let _ = DeleteObject(bmp.into());
                return None;
            }
            let old_dst = SelectObject(dst_dc, bmp.into());
            let _ = SetStretchBltMode(dst_dc, HALFTONE);
            let _ = SetBrushOrgEx(dst_dc, 0, 0, None);
            let blt = StretchBlt(dst_dc, 0, 0, tw, th, Some(screen_dc), wr.left, wr.top, sw, sh, SRCCOPY).as_bool();
            let res = if blt {
                let mut buf = std::slice::from_raw_parts(bits as *const u8, (tw * th * 4) as usize).to_vec();
                for px in buf.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                let non_black = buf.as_chunks::<4>().0.iter().take(4096).any(|p| p[0] > 4 || p[1] > 4 || p[2] > 4);
                non_black.then_some(Pixels { w: tw as u32, h: th as u32, bgra: buf })
            } else {
                None
            };
            SelectObject(dst_dc, old_dst);
            let _ = DeleteObject(bmp.into());
            res
        });

        let _ = DeleteDC(dst_dc);
        ReleaseDC(None, screen_dc);
        out
    }
}

/// Toggle Windows' built-in taskbar minimize/restore zoom animation (`SPI_SETANIMATION`) so Smooth's
/// own collapse-to-icon and open-from-icon animations run without double-ghosting. Returns the
/// previous state so the caller can restore it cleanly on exit or when disabled.
pub fn set_system_minimize_anim(enable: bool) -> Option<bool> {
    unsafe {
        let mut info = ANIMATIONINFO { cbSize: size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 0 };
        if SystemParametersInfoW(SPI_GETANIMATION, info.cbSize, Some(&mut info as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_err() {
            return None;
        }
        let prev = info.iMinAnimate != 0;
        if prev != enable {
            info.iMinAnimate = i32::from(enable);
            let _ = SystemParametersInfoW(SPI_SETANIMATION, info.cbSize, Some(&mut info as *mut _ as _), SPIF_SENDCHANGE);
        }
        Some(prev)
    }
}

pub fn minimize(h: isize) {
    unsafe {
        // A program that runs as administrator does not take this from us, but it does take the command of its own menu.
        if !ShowWindowAsync(hwnd(h), SW_MINIMIZE).as_bool() {
            let _ = PostMessageW(Some(hwnd(h)), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
        }
    }
}
/// Win+Up and Win+Down, for a window that has the buttons for it.
pub fn resize(h: isize, up: bool) {
    unsafe {
        let w = hwnd(h);
        let style = GetWindowLongW(w, GWL_STYLE) as u32;
        let (needs, to) = match (up, IsZoomed(w).as_bool()) {
            (true, _) => (WS_MAXIMIZEBOX, SW_MAXIMIZE),
            (false, true) => (WS_MAXIMIZEBOX, SW_RESTORE),
            (false, false) => (WS_MINIMIZEBOX, SW_MINIMIZE),
        };
        if style & needs.0 != 0 {
            let _ = ShowWindowAsync(w, to);
        }
    }
}
pub fn close(h: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd(h)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
    }
}
pub fn hung(h: isize) -> bool {
    unsafe { IsHungAppWindow(hwnd(h)).as_bool() }
}
/// The process that draws the desktop.
pub fn is_shell(pid: u32) -> bool {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut p)) };
    pid == 0 || pid == p
}
/// End a program, but never the desktop.
pub fn end_task(pid: u32) -> bool {
    !is_shell(pid) && end(pid)
}
pub fn end(pid: u32) -> bool {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) else { return false };
        let r = TerminateProcess(p, 1).is_ok();
        let _ = CloseHandle(p);
        r
    }
}
pub fn elevated(pid: u32) -> bool {
    use windows::Win32::Security::*;
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true };
        let mut t = HANDLE::default();
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0;
        let ok = OpenProcessToken(p, TOKEN_QUERY, &mut t).is_ok() && GetTokenInformation(t, TokenElevation, Some(&mut e as *mut _ as _), size_of::<TOKEN_ELEVATION>() as u32, &mut n).is_ok();
        let _ = CloseHandle(t);
        let _ = CloseHandle(p);
        !ok || e.TokenIsElevated != 0
    }
}

fn is_fullscreen_window(class: &str, style: WINDOW_STYLE, zoomed: bool, r: RECT, q: RECT) -> bool {
    if matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "XamlExplorerHostIslandWindow" | "IslandWindow" | "Windows.UI.Core.CoreWindow" | "ForegroundStaging" | "MultitaskingViewFrame") {
        return false;
    }
    // Programs that draw their own title bar clear `WS_CAPTION`, or resize to `rcWork` without
    // `WS_MAXIMIZE`, and while the taskbar is hidden `rcWork` is the whole screen.
    // Being maximised alone says nothing: a browser that was maximised still is while it plays a video in full
    // screen, but it has taken its frame off.
    let resizable = style.contains(WS_THICKFRAME);
    let maximised = zoomed || style.contains(WS_MAXIMIZE);
    if maximised && (resizable || style.contains(WS_CAPTION)) || resizable && !style.contains(WS_POPUP) {
        return false;
    }
    r.left <= q.left && r.top <= q.top && r.right >= q.right && r.bottom >= q.bottom
}

/// The monitor a window covers completely, taskbar area included.
pub fn fullscreen(h: isize) -> Option<isize> {
    unsafe {
        let w = hwnd(h);
        if h == 0 || !IsWindowVisible(w).as_bool() || cloaked(w) {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(w, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32);
        if overlay_style(ex) {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(w, &mut r).ok()?;
        let m = MonitorFromWindow(w, MONITOR_DEFAULTTONULL);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(m, &mut i).as_bool() {
            return None;
        }
        let style = WINDOW_STYLE(GetWindowLongW(w, GWL_STYLE) as u32);
        is_fullscreen_window(&class(w), style, IsZoomed(w).as_bool(), r, i.rcMonitor).then_some(m.0 as isize)
    }
}
/// Does what is visible of a window reach into this part of a monitor (`left, top, right, bottom`)?
pub fn reaches(h: isize, monitor: isize, (l, t, r, b): (i32, i32, i32, i32)) -> bool {
    unsafe {
        let w = hwnd(h);
        // A maximised window hangs a little over the edges, into the next monitor.
        if IsZoomed(w).as_bool() && MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST).0 as isize != monitor {
            return false;
        }
        let mut q = RECT::default();
        // Without the invisible edges that are there to be grabbed.
        if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut q as *mut _ as _, size_of::<RECT>() as u32).is_err() && GetWindowRect(w, &mut q).is_err() {
            return false;
        }
        q.left < r && q.right > l && q.top < b && q.bottom > t
    }
}
fn is_shell_overlay(class: &str, exe: &str) -> bool {
    if matches!(class, "MultitaskingViewFrame" | "XamlExplorerHostIslandWindow" | "ForegroundStaging") {
        return true;
    }
    let name = file_stem(exe);
    name.eq_ignore_ascii_case("StartMenuExperienceHost")
        || name.eq_ignore_ascii_case("SearchHost")
        || name.eq_ignore_ascii_case("SearchApp")
        || name.eq_ignore_ascii_case("SearchUI")
        || name.eq_ignore_ascii_case("ShellExperienceHost")
}

/// Whether a window class or executable belongs to a screenshot/snipping overlay.
fn is_screenshot_overlay(class: &str, exe: &str) -> bool {
    if matches!(
        class,
        "ScreenClippingHost"
            | "Microsoft-Windows-SnipperToolbar"
            | "Microsoft-Windows-SnipperCaptureForm"
            | "Microsoft-Windows-SnipperEditor"
    ) {
        return true;
    }
    let name = file_stem(exe);
    matches!(
        name.to_ascii_lowercase().as_str(),
        "screenclippinghost"
            | "snippingtool"
            | "screensketch"
            | "snippingtoolhost"
            | "sharex"
            | "lightshot"
            | "greenshot"
            | "flameshot"
            | "picpick"
            | "gyazo"
            | "snipaste"
    )
}

/// Whether `h` belongs to a screenshot/snipping overlay so Lumo keeps open menus and panels visible.
pub fn screenshot_overlay(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    unsafe {
        let w = hwnd(h);
        let mut p = 0;
        GetWindowThreadProcessId(w, Some(&mut p));
        if p == 0 || p == GetCurrentProcessId() {
            return false;
        }
        let c = class(w);
        if c == "ApplicationFrameWindow" {
            if let Ok(inner) = FindWindowExW(Some(w), None, w!("Windows.UI.Core.CoreWindow"), None) {
                GetWindowThreadProcessId(inner, Some(&mut p));
            }
        }
        let exe = process_path(p).unwrap_or_default();
        is_screenshot_overlay(&c, &exe)
    }
}

/// Whether `h` belongs to a native Windows shell overlay (Start menu, Search, Task View, etc.).
pub fn shell_overlay(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    unsafe {
        let w = hwnd(h);
        let mut p = 0;
        GetWindowThreadProcessId(w, Some(&mut p));
        if p == 0 || p == GetCurrentProcessId() {
            return false;
        }
        let c = class(w);
        if c == "ApplicationFrameWindow" {
            if let Ok(inner) = FindWindowExW(Some(w), None, w!("Windows.UI.Core.CoreWindow"), None) {
                GetWindowThreadProcessId(inner, Some(&mut p));
            }
        }
        let exe = process_path(p).unwrap_or_default();
        is_shell_overlay(&c, &exe)
    }
}

/// Windows itself says a full-screen game is running.
pub fn game_running() -> bool {
    unsafe { SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN) }
}
/// Windows keeps a list of the games it has seen, for its Game Bar and Game Mode. It knows those that come from no shop
/// and those that fill the screen with an ordinary window. `exe` is a full path in small letters.
pub fn listed_game(exe: &str) -> bool {
    const LIST: &str = r"System\GameConfigStore\Children";
    /// A game started for the first time may join the list a moment later, so a no is asked about again.
    const AGAIN: Duration = Duration::from_secs(5);
    thread_local!(static LAST: RefCell<(String, bool, Option<Instant>)> = const { RefCell::new((String::new(), false, None)) });
    if exe.is_empty() {
        return false;
    }
    LAST.with_borrow_mut(|last| {
        if last.0 != exe || !last.1 && last.2.is_none_or(|t| t.elapsed() > AGAIN) {
            let yes = reg_keys(HKEY_CURRENT_USER, LIST).iter().any(|k| reg_text(HKEY_CURRENT_USER, &format!("{LIST}\\{k}"), "MatchedExeFullPath").is_some_and(|p| p.to_lowercase() == exe));
            *last = (exe.into(), yes, Some(Instant::now()));
        }
        last.1
    })
}

/// What Explorer puts its own surfaces in: the bubbles for volume and brightness, but also Alt+Tab and Task View.
const ISLAND: &str = "XamlExplorerHostIslandWindow";
/// Small enough for a bubble. The others cover the screen, or most of it.
fn bubble_size(r: RECT, screen: RECT) -> bool {
    let size = |r: RECT| (r.right - r.left, r.bottom - r.top);
    let ((w, h), (sw, sh)) = (size(r), size(screen));
    w > 0 && h > 0 && w * 3 < sw && h * 6 < sh
}
fn is_bubble(h: HWND) -> bool {
    unsafe {
        let mut r = RECT::default();
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() && bubble_size(r, m.rcMonitor)
    }
}
/// Hide it, if it is still what it was. Explorer shows it again by itself the next time, whether we are there or not.
pub fn hide_bubble(h: isize) {
    let h = hwnd(h);
    unsafe {
        if IsWindowVisible(h).as_bool() && class(h) == ISLAND && is_bubble(h) {
            // Not waiting: if Explorer hangs, the bar must not hang with it.
            let _ = ShowWindowAsync(h, SW_HIDE);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Something appeared, disappeared, moved between desktops or was dropped somewhere.
    List,
    /// A window started minimizing (for smooth collapse-to-icon animation).
    MinimizeStart(isize),
    /// A window finished restoring from minimized state (for smooth open-from-icon animation).
    MinimizeEnd(isize),
    /// Another process took the foreground.
    Foreground,
    /// The window in front moved or changed size; only with `FOLLOW`.
    Moved,
    /// A taskbar window of Explorer was shown.
    Taskbar,
    /// A window like the one Windows shows the volume in; which one.
    Bubble(isize),
}

/// Report `Change::Moved` as well.
pub static FOLLOW: AtomicBool = AtomicBool::new(false);
/// While a window is dragged it moves with every step of the mouse; this often is enough.
const MOVES: Duration = Duration::from_millis(50);

thread_local! {
    static POST: RefCell<Option<Post<Change>>> = const { RefCell::new(None) };
    static FOLLOWED: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
    static MOVED: Cell<Option<Instant>> = const { Cell::new(None) };
    static SHOWN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Watch for what the shell hook does not report. Runs on its own thread; costs nothing while nothing happens.
pub fn watch(post: Post<Change>) {
    unsafe extern "system" fn hook(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
        if obj != OBJID_WINDOW.0 || child != 0 || h.is_invalid() {
            return;
        }
        let what = match ev {
            EVENT_SYSTEM_FOREGROUND => {
                follow(h);
                Change::Foreground
            }
            EVENT_SYSTEM_MINIMIZESTART => Change::MinimizeStart(id(h)),
            EVENT_SYSTEM_MINIMIZEEND => Change::MinimizeEnd(id(h)),
            // It may be on another screen now, which changes the list.
            EVENT_SYSTEM_MOVESIZEEND => Change::List,
            EVENT_OBJECT_LOCATIONCHANGE => {
                let now = Instant::now();
                if unsafe { GetAncestor(h, GA_ROOT) } != h || MOVED.get().is_some_and(|t| now - t < MOVES) {
                    return;
                }
                MOVED.set(Some(now));
                Change::Moved
            }
            EVENT_OBJECT_SHOW => {
                match class(h).as_str() {
                    "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" => {}
                    ISLAND if is_bubble(h) => return tell(Change::Bubble(id(h))),
                    _ => return,
                }
                // Explorer may show it as often as we hide it. Whoever hears of it looks again a little later.
                let now = Instant::now();
                if SHOWN.get().is_some_and(|t| now - t < MOVES) {
                    return;
                }
                SHOWN.set(Some(now));
                Change::Taskbar
            }
            _ => Change::List,
        };
        tell(what);
    }
    fn tell(what: Change) {
        POST.with_borrow(|p| {
            if let Some(p) = p {
                p(what)
            }
        });
    }
    /// Places are reported for everything that moves, the pointer included, so listen to one thread only.
    fn follow(h: HWND) {
        unsafe {
            if let Some(old) = FOLLOWED.take() {
                let _ = UnhookWinEvent(old);
            }
            if FOLLOW.load(Relaxed) {
                let thread = GetWindowThreadProcessId(h, None);
                if thread != 0 {
                    let e = EVENT_OBJECT_LOCATIONCHANGE;
                    FOLLOWED.set(Some(SetWinEventHook(e, e, None, Some(hook), 0, thread, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)));
                }
            }
        }
    }
    crate::util::thread("windows", move || unsafe {
        POST.set(Some(post));
        for (a, b) in [
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW),
        ] {
            SetWinEventHook(a, b, None, Some(hook), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
        follow(GetForegroundWindow());
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
}

/// A real visible (or minimized) user window matched to an active media playback or call source.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaWindow {
    pub hwnd: isize,
    pub minimized: bool,
    pub foreground: bool,
    pub is_browser: bool,
    pub is_pip: bool,
    pub exe: String,
    pub title: String,
}

fn is_pip_title(title: &str) -> bool {
    let low = title.trim().to_ascii_lowercase();
    low == "picture in picture"
        || low == "picture-in-picture"
        || low.starts_with("picture in picture")
        || low.starts_with("picture-in-picture")
        || low.ends_with("picture in picture")
        || low.ends_with("picture-in-picture")
}

fn is_browser_name(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    let stem = crate::apps::exe_stem(s);
    matches!(
        stem.as_str(),
        "brave"
            | "chrome"
            | "msedge"
            | "firefox"
            | "opera"
            | "vivaldi"
            | "zen"
            | "waterfox"
            | "librewolf"
            | "arc"
            | "thorium"
            | "floorp"
            | "chromium"
            | "helium"
    ) || low.contains("bravenightly")
        || low.contains("brave.")
        || low.contains("msedge")
        || low.contains("microsoftedge")
        || low.contains("chrome")
        || low.contains("firefox")
        || low.contains("308046b0af4a39cb")
}

pub(crate) fn canonical_media_alias(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let low = trimmed.to_ascii_lowercase();
    if low.contains("bravenightly") || low.contains("brave.") || low == "brave" {
        return "brave".into();
    }
    if low.contains("msedge") || low.contains("microsoftedge") || low == "edge" {
        return "msedge".into();
    }
    if low.contains("googlechrome") || low.contains("chrome") {
        return "chrome".into();
    }
    if low.contains("308046b0af4a39cb") || low.contains("firefox") {
        return "firefox".into();
    }
    if low.contains("spotify") {
        return "spotify".into();
    }
    if low.contains("potplayer") {
        return "potplayer".into();
    }
    if low.contains("mpc-hc") || low.contains("mpchc") {
        return "mpc-hc".into();
    }
    if low.contains("mpc-be") || low.contains("mpcbe") {
        return "mpc-be".into();
    }
    if low.contains("yapfast") {
        return "yapfast".into();
    }
    if low.contains("vesktop") {
        return "vesktop".into();
    }
    if low.contains("equibop") {
        return "equibop".into();
    }
    if low.contains("armcord") {
        return "armcord".into();
    }
    if low.contains("discord") {
        return "discord".into();
    }
    if low.contains("xbox") || low.contains("gamebar") || low.contains("gamingapp") {
        return "xbox".into();
    }
    let stem = crate::apps::exe_stem(trimmed);
    if !stem.is_empty() {
        return stem;
    }
    low.split('!').next().unwrap_or(&low).to_string()
}

fn title_tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3)
        .map(|w| w.to_lowercase())
        .collect()
}

fn has_video_site_marker(title: &str) -> bool {
    let low = title.to_ascii_lowercase();
    if low.contains("youtube music") || low.contains("spotify") || low.contains("soundcloud") {
        return false;
    }
    ["youtube", "twitch", "netflix", "vimeo", "kick", "tiktok", "bilibili", "crunchyroll", "prime video", "disney+", "rumble", " / x", " on x:"]
        .iter()
        .any(|k| low.contains(k))
}

fn score_media_window(win: &Win, app_id: &str, track_title: &str, z_rank: usize) -> i32 {
    if win.title.trim().is_empty() {
        return 0;
    }
    let app_alias = canonical_media_alias(app_id);
    let win_exe_alias = canonical_media_alias(&win.exe);
    let win_aumid_alias = canonical_media_alias(&win.aumid);
    let app_low = app_id.trim().to_ascii_lowercase();
    let aumid_low = win.aumid.to_ascii_lowercase();

    let mut app_score = 0;
    if !app_low.is_empty() {
        if !aumid_low.is_empty() && aumid_low == app_low {
            app_score = 100;
        } else if !app_alias.is_empty() && (app_alias == win_exe_alias || app_alias == win_aumid_alias) {
            app_score = 85;
        } else if !aumid_low.is_empty()
            && !app_low.is_empty()
            && aumid_low.split('!').next() == app_low.split('!').next()
            && app_low.contains('_')
        {
            app_score = 80;
        } else if !win.exe.is_empty() && crate::apps::normalize_path(&win.exe) == crate::apps::normalize_path(app_id) {
            app_score = 95;
        }
    }

    let mut title_score = 0;
    let t_trim = track_title.trim();
    if !t_trim.is_empty() {
        let wt_low = win.title.to_ascii_lowercase();
        let tt_low = t_trim.to_ascii_lowercase();
        if wt_low.contains(&tt_low) {
            title_score = 90;
        } else {
            let need = title_tokens(t_trim);
            if !need.is_empty() {
                let have = title_tokens(&win.title);
                let hits = need.iter().filter(|n| have.iter().any(|h| h == *n)).count();
                if hits > 0 {
                    title_score = ((hits * 65) / need.len()) as i32;
                }
            }
        }
    }

    // Require an app match when app_id is provided; if app_id is empty, require strong title match.
    if !app_low.is_empty() && app_score == 0 {
        return 0;
    }
    if app_low.is_empty() && title_score < 55 {
        return 0;
    }

    let mut total = app_score + title_score;
    if is_pip_title(&win.title) {
        // Priority 0: Picture-in-Picture windows are pure video-only surfaces and never minimized!
        total += 220;
    }
    if has_video_site_marker(&win.title) {
        total += 22;
    }
    if !win.minimized {
        total += 24;
    }
    // Slight front-most Z-order tiebreaker.
    total += (16usize.saturating_sub(z_rank.min(16))) as i32;
    total
}

fn score_call_window(win: &Win, app_key: &str, exe: &str, pid: u32, z_rank: usize) -> i32 {
    if win.title.trim().is_empty() {
        return 0;
    }
    let mut app_score = 0;
    if pid != 0 && win.pid == pid {
        app_score = app_score.max(110);
    }
    if !exe.is_empty() && !win.exe.is_empty() {
        if crate::apps::normalize_path(&win.exe) == crate::apps::normalize_path(exe) {
            app_score = app_score.max(95);
        } else if crate::apps::exe_stem(&win.exe) == crate::apps::exe_stem(exe) && !crate::apps::exe_stem(exe).is_empty() {
            app_score = app_score.max(85);
        }
    }
    if !app_key.is_empty() {
        let ka = canonical_media_alias(app_key);
        let we = canonical_media_alias(&win.exe);
        let wa = canonical_media_alias(&win.aumid);
        if !ka.is_empty() && (ka == we || ka == wa) {
            app_score = app_score.max(80);
        } else if win.title.to_ascii_lowercase().contains(&app_key.to_ascii_lowercase()) && !is_browser_name(&win.exe) {
            app_score = app_score.max(55);
        }
    }
    if app_score == 0 {
        return 0;
    }
    let mut total = app_score;
    let t_low = win.title.to_ascii_lowercase();
    // Prefer a popped-out stream / voice stage window over the main chat window.
    if ["popout", "stream", "screen share", "voice", "stage", "call", "meeting"].iter().any(|k| t_low.contains(k)) {
        total += 35;
    }
    if !win.minimized {
        total += 24;
    }
    total += (12usize.saturating_sub(z_rank.min(12))) as i32;
    total
}

fn build_media_window(win: Win, fg: isize) -> MediaWindow {
    let is_browser = is_browser_name(&win.exe) || is_browser_name(&win.aumid);
    let is_pip = is_pip_title(&win.title);
    MediaWindow {
        hwnd: win.hwnd,
        minimized: win.minimized,
        foreground: win.hwnd == fg,
        is_browser,
        is_pip,
        exe: win.exe,
        title: win.title,
    }
}

fn enumerate_user_windows() -> Vec<Win> {
    let me = unsafe { GetCurrentProcessId() };
    Lister::default().list().into_iter().filter(|w| w.pid != me).collect()
}

/// Find the real visible (or minimized) user window corresponding to an active SMTC media session
/// (Brave Nightly, Chrome, Edge, Firefox, Spotify, VLC, mpv, PotPlayer, etc.).
pub fn find_media_window(app_id: &str, title: &str) -> Option<MediaWindow> {
    let fg = foreground();
    let best = enumerate_user_windows()
        .into_iter()
        .enumerate()
        .filter_map(|(z, w)| {
            let s = score_media_window(&w, app_id, title, z);
            (s > 0).then_some((s, w))
        })
        .max_by_key(|(s, _)| *s)
        .map(|(_, w)| w)?;
    Some(build_media_window(best, fg))
}

/// Find the real visible (or minimized) user window for an active call or voice app
/// (Discord, Yapfast, Vesktop, Equibop, Teams, Zoom, etc.).
pub fn find_call_window(app_key: &str, exe: &str, pid: u32) -> Option<MediaWindow> {
    let fg = foreground();
    let best = enumerate_user_windows()
        .into_iter()
        .enumerate()
        .filter_map(|(z, w)| {
            let s = score_call_window(&w, app_key, exe, pid, z);
            (s > 0).then_some((s, w))
        })
        .max_by_key(|(s, _)| *s)
        .map(|(_, w)| w)?;
    Some(build_media_window(best, fg))
}

/// Reliably focus/restore the real playing media app window (resolves `BraveNightly` <-> `brave.exe`,
/// `MSEdge` <-> `msedge.exe`, Firefox hash AUMID, Spotify, VLC, Discord, Yapfast, etc.),
/// falling back cleanly to `apps::launch(app_id, false)` if no window is currently open.
pub fn activate_media_app(app_id: &str, title: &str) -> bool {
    if let Some(w) = find_media_window(app_id, title) {
        activate(w.hwnd);
        return true;
    }
    let trimmed = app_id.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Second pass: match by canonical alias / exe stem across open windows even if title differed.
    let alias = canonical_media_alias(trimmed);
    if !alias.is_empty() {
        if let Some(w) = enumerate_user_windows().into_iter().find(|w| {
            canonical_media_alias(&w.exe) == alias
                || canonical_media_alias(&w.aumid) == alias
                || crate::apps::exe_stem(&w.exe) == alias
        }) {
            activate(w.hwnd);
            return true;
        }
    }
    crate::apps::launch(trimmed, false)
}

/// Fast internal lookup used by `media.rs` on track changes to inspect the matched browser window
/// title (e.g. `"... - YouTube - Brave"` vs `"... - YouTube Music - Brave"`).
pub(crate) fn matching_browser_window_title(app_id: &str, track_title: &str) -> Option<String> {
    if !is_browser_name(app_id) {
        return None;
    }
    find_media_window(app_id, track_title).map(|w| w.title)
}

/// A readable name for a program without one: its file description, else the file name.
pub fn describe(exe: &str) -> String {
    use windows::Win32::Storage::FileSystem::*;
    let read = || unsafe {
        let p = HSTRING::from(exe);
        let n = GetFileVersionInfoSizeW(&p, None);
        if n == 0 {
            return None;
        }
        let mut b = vec![0u8; n as usize];
        GetFileVersionInfoW(&p, None, n, b.as_mut_ptr() as _).ok()?;
        let (mut q, mut len) = (std::ptr::null_mut(), 0u32);
        if !VerQueryValueW(b.as_ptr() as _, w!(r"\VarFileInfo\Translation"), &mut q, &mut len).as_bool() || len < 4 {
            return None;
        }
        let t = std::slice::from_raw_parts(q as *const u16, 2);
        let key = HSTRING::from(format!(r"\StringFileInfo\{:04x}{:04x}\FileDescription", t[0], t[1]));
        if !VerQueryValueW(b.as_ptr() as _, &key, &mut q, &mut len).as_bool() || len < 2 {
            return None;
        }
        let s = text(std::slice::from_raw_parts(q as *const u16, len as usize));
        (!s.trim().is_empty()).then(|| s.trim().to_string())
    };
    read().unwrap_or_else(|| file_stem(exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_shows_the_icon_it_was_given() {
        unsafe {
            let w = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("icon"), WS_POPUP, 0, 0, 10, 10, None, None, None, None).unwrap();
            assert!(icon(id(w)).is_none());
            let i = LoadIconW(None, IDI_WARNING).unwrap();
            SendMessageW(w, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(i.0 as isize)));
            assert!(icon(id(w)).is_some_and(|p| p.w > 0 && p.bgra.iter().any(|b| *b != 0)));
            DestroyWindow(w).unwrap();
            assert!(icon(id(w)).is_none(), "gone");
        }
    }
    #[test]
    fn a_program_windows_never_saw_as_a_game_is_not_listed() {
        assert!(!listed_game(""));
        assert!(!listed_game(r"c:\windows\explorer.exe"));
    }
    #[test]
    #[ignore = "needs a computer that has played something"]
    fn games_windows_has_seen_are_listed() {
        let list = r"System\GameConfigStore\Children";
        let all: Vec<_> = reg_keys(HKEY_CURRENT_USER, list).iter().filter_map(|k| reg_text(HKEY_CURRENT_USER, &format!("{list}\\{k}"), "MatchedExeFullPath")).collect();
        assert!(!all.is_empty());
        for p in all {
            assert!(listed_game(&p.to_lowercase()), "{p}");
        }
    }
    #[test]
    fn borderless_maximised_windows_are_not_full_screen() {
        let screen = RECT { left: 0, top: 0, right: 2560, bottom: 1600 };
        let over = RECT { left: -7, top: -7, right: 2567, bottom: 1607 };
        assert!(is_fullscreen_window("Chrome_WidgetWin_1", WS_POPUP, false, screen, screen));
        assert!(is_fullscreen_window("UnityWndClass", WINDOW_STYLE(0), false, screen, screen));
        assert!(is_fullscreen_window("Chrome_WidgetWin_1", WS_MAXIMIZE | WS_SYSMENU, true, screen, screen), "a video in a browser that was maximised");
        assert!(!is_fullscreen_window("Chrome_WidgetWin_1", WS_CAPTION | WS_THICKFRAME | WS_MAXIMIZE, true, over, screen));
        assert!(!is_fullscreen_window("Chrome_WidgetWin_1", WS_POPUP | WS_THICKFRAME | WS_MAXIMIZE, true, screen, screen));
        assert!(!is_fullscreen_window("Chrome_WidgetWin_1", WS_THICKFRAME, false, screen, screen));
        assert!(!is_fullscreen_window("IslandWindow", WS_POPUP, false, screen, screen));
        assert!(!is_fullscreen_window("Windows.UI.Core.CoreWindow", WS_POPUP, false, screen, screen));
    }
    #[test]
    fn a_bubble_is_small() {
        let screen = RECT { left: 1920, top: 0, right: 3840, bottom: 1080 };
        assert!(bubble_size(RECT { left: 2734, top: 960, right: 3026, bottom: 1037 }, screen));
        assert!(!bubble_size(screen, screen), "Task View");
        assert!(!bubble_size(RECT { left: 2200, top: 300, right: 3500, bottom: 700 }, screen), "Alt+Tab");
        assert!(!bubble_size(RECT::default(), screen));
    }
    #[test]
    fn click_through_and_overlay_styles() {
        assert!(click_through(WS_EX_TRANSPARENT | WS_EX_LAYERED));
        assert!(click_through(WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOPMOST));
        assert!(!click_through(WS_EX_TRANSPARENT));
        assert!(!click_through(WS_EX_LAYERED));
        assert!(!click_through(WINDOW_EX_STYLE(0)));
        assert!(overlay_style(WS_EX_TRANSPARENT | WS_EX_LAYERED));
        assert!(overlay_style(WS_EX_NOACTIVATE));
        assert!(!overlay_style(WS_EX_TOOLWINDOW));
        assert!(!overlay_style(WS_EX_TOPMOST));
    }
    #[test]
    fn shell_overlay_identifies_windows_start_and_excludes_desktop_and_apps() {
        assert!(is_shell_overlay("Windows.UI.Core.CoreWindow", r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe"));
        assert!(is_shell_overlay("Windows.UI.Core.CoreWindow", r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe"));
        assert!(is_shell_overlay("Windows.UI.Core.CoreWindow", r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe"));
        assert!(is_shell_overlay("MultitaskingViewFrame", r"C:\Windows\explorer.exe"));
        assert!(is_shell_overlay("XamlExplorerHostIslandWindow", r"C:\Windows\explorer.exe"));
        assert!(!is_shell_overlay("Progman", r"C:\Windows\explorer.exe"));
        assert!(!is_shell_overlay("WorkerW", r"C:\Windows\explorer.exe"));
        assert!(!is_shell_overlay("CabinetWClass", r"C:\Windows\explorer.exe"));
        assert!(!is_shell_overlay("Chrome_WidgetWin_1", r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        assert!(!is_shell_overlay("GLFW30", r"C:\Program Files\Java\bin\javaw.exe"));
    }
    #[test]
    fn screenshot_overlay_matches_snipping_tools_and_excludes_normal_apps() {
        assert!(is_screenshot_overlay("Windows.UI.Core.CoreWindow", r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS\ScreenClippingHost.exe"));
        assert!(is_screenshot_overlay("ScreenClippingHost", ""));
        assert!(is_screenshot_overlay("Microsoft-Windows-SnipperToolbar", r"C:\Windows\System32\SnippingTool.exe"));
        assert!(is_screenshot_overlay("Qt5QWindowIcon", r"C:\Program Files\Flameshot\flameshot.exe"));
        assert!(is_screenshot_overlay("WindowsForms10.Window", r"C:\Program Files\ShareX\ShareX.exe"));
        assert!(is_screenshot_overlay("AnyClass", r"C:\Users\User\AppData\Local\Programs\Snipaste.exe"));
        assert!(!is_screenshot_overlay("CabinetWClass", r"C:\Windows\explorer.exe"));
        assert!(!is_screenshot_overlay("Chrome_WidgetWin_1", r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        assert!(!is_screenshot_overlay("WINDOWSCLIENT", r"C:\Roblox\RobloxPlayerBeta.exe"));
    }
    #[test]
    fn space_tile_rects_cover_all_five_layouts_without_overlap() {
        let work = rect(0.0, 0.0, 1920.0, 1020.0);
        assert!(space_tile_rects(3, SpaceLayout::Free, work, 10.0).is_empty());
        assert!(space_tile_rects(0, SpaceLayout::Halves, work, 10.0).is_empty());

        for layout in [SpaceLayout::Halves, SpaceLayout::Focus, SpaceLayout::Thirds, SpaceLayout::Grid] {
            for count in 1..=6 {
                let tiles = space_tile_rects(count, layout, work, 10.0);
                assert_eq!(tiles.len(), count, "{layout:?} count={count}");
                for (i, a) in tiles.iter().enumerate() {
                    assert!(a.x >= work.x && a.y >= work.y && a.right() <= work.right() + 0.5 && a.bottom() <= work.bottom() + 0.5);
                    assert!(a.w > 100.0 && a.h > 100.0);
                    for b in &tiles[i + 1..] {
                        let sep = a.right() <= b.x + 0.5 || b.right() <= a.x + 0.5 || a.bottom() <= b.y + 0.5 || b.bottom() <= a.y + 0.5;
                        assert!(sep, "overlap in {layout:?} count={count}: {a:?} vs {b:?}");
                    }
                }
            }
        }
        // Verify Focus gives the primary window a clear majority (~62%).
        let focus = space_tile_rects(3, SpaceLayout::Focus, work, 10.0);
        assert!(focus[0].w > focus[1].w * 1.4);
        assert!((focus[1].h - focus[2].h).abs() < 1.0);
        // Verify Thirds splits 3 windows into 3 equal columns.
        let thirds = space_tile_rects(3, SpaceLayout::Thirds, work, 10.0);
        assert!((thirds[0].w - thirds[1].w).abs() < 1.0 && (thirds[1].w - thirds[2].w).abs() < 1.0);
    }

    #[test]
    fn clamped_maximized_rect_catches_windows_under_reserved_bar() {
        let work_bottom = rect(0.0, 0.0, 1920.0, 1020.0);
        let full = rect(0.0, 0.0, 1920.0, 1080.0);
        assert_eq!(clamped_maximized_rect(full, work_bottom), Some(work_bottom));
        assert_eq!(clamped_maximized_rect(work_bottom, work_bottom), None);

        let work_top = rect(0.0, 56.0, 1920.0, 1024.0);
        assert_eq!(clamped_maximized_rect(full, work_top), Some(work_top));
        assert_eq!(clamped_maximized_rect(rect(0.0, 56.0, 1920.0, 1024.0), work_top), None);
    }
    #[test]
    fn notification_window_scoring_prefers_matching_conversation_window() {
        let general = Win {
            hwnd: 1,
            title: "#general - Discord".into(),
            aumid: "com.squirrel.Discord.Discord".into(),
            exe: r"C:\Users\Me\AppData\Local\Discord\app-1.0\Discord.exe".into(),
            pid: 10,
            minimized: false,
            monitor: 1,
        };
        let dm = Win {
            hwnd: 2,
            title: "@Maya - Discord".into(),
            aumid: "com.squirrel.Discord.Discord".into(),
            exe: r"C:\Users\Me\AppData\Local\Discord\app-1.0\Discord.exe".into(),
            pid: 10,
            minimized: false,
            monitor: 1,
        };
        let other = Win {
            hwnd: 3,
            title: "Maya notes - Notepad".into(),
            aumid: "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into(),
            exe: r"C:\Windows\System32\notepad.exe".into(),
            pid: 20,
            minimized: false,
            monitor: 1,
        };
        let s_gen = score_notification_window(&general, "com.squirrel.Discord.Discord", "Discord", "Maya", "Are we still on?");
        let s_dm = score_notification_window(&dm, "com.squirrel.Discord.Discord", "Discord", "Maya", "Are we still on?");
        let s_other = score_notification_window(&other, "com.squirrel.Discord.Discord", "Discord", "Maya", "Are we still on?");
        assert!(s_dm > s_gen && s_gen > 0);
        assert_eq!(s_other, 0);
    }
    #[test]
    fn media_and_call_window_scoring_picks_right_tab_and_stream_popout() {
        let brave_docs = Win {
            hwnd: 10,
            title: "Rust Docs - Brave".into(),
            aumid: "BraveNightly".into(),
            exe: r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe".into(),
            pid: 100,
            minimized: false,
            monitor: 1,
        };
        let brave_yt = Win {
            hwnd: 11,
            title: "I built a new windows theme in rust - YouTube - Brave".into(),
            aumid: "BraveNightly".into(),
            exe: r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe".into(),
            pid: 100,
            minimized: false,
            monitor: 1,
        };
        let notepad = Win {
            hwnd: 12,
            title: "I built a new windows theme in rust - Notepad".into(),
            aumid: String::new(),
            exe: r"C:\Windows\System32\notepad.exe".into(),
            pid: 101,
            minimized: false,
            monitor: 1,
        };
        let s_yt = score_media_window(&brave_yt, "BraveNightly", "I built a new windows theme in rust", 1);
        let s_docs = score_media_window(&brave_docs, "BraveNightly", "I built a new windows theme in rust", 0);
        let s_note = score_media_window(&notepad, "BraveNightly", "I built a new windows theme in rust", 0);
        assert!(s_yt > s_docs && s_docs > 0, "matching video tab beats other Brave window: {s_yt} vs {s_docs}");
        assert_eq!(s_note, 0, "non-matching app must not match even if title matches");

        let yap_main = Win {
            hwnd: 20,
            title: "#general - Yapfast".into(),
            aumid: String::new(),
            exe: r"C:\Users\Me\AppData\Local\Yapfast\yapfast.exe".into(),
            pid: 200,
            minimized: false,
            monitor: 1,
        };
        let yap_popout = Win {
            hwnd: 21,
            title: "Voice Stream Popout - Yapfast".into(),
            aumid: String::new(),
            exe: r"C:\Users\Me\AppData\Local\Yapfast\yapfast.exe".into(),
            pid: 200,
            minimized: false,
            monitor: 1,
        };
        let c_main = score_call_window(&yap_main, "yapfast", r"C:\Users\Me\AppData\Local\Yapfast\yapfast.exe", 200, 0);
        let c_pop = score_call_window(&yap_popout, "yapfast", r"C:\Users\Me\AppData\Local\Yapfast\yapfast.exe", 200, 1);
        assert!(c_pop > c_main && c_main > 0, "stream popout beats main chat window: {c_pop} vs {c_main}");

        // Priority 0: PiP window beats regular browser tab, and BraveNightly alias resolves cleanly.
        let brave_pip = Win {
            hwnd: 99,
            title: "Picture in picture".into(),
            aumid: "BraveNightly".into(),
            exe: r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe".into(),
            pid: 100,
            minimized: false,
            monitor: 1,
        };
        assert!(score_media_window(&brave_pip, "BraveNightly", "Rust Theme", 1) > score_media_window(&brave_yt, "BraveNightly", "Rust Theme", 0));
        assert_eq!(canonical_media_alias("BraveNightly.5F9A8"), "brave");
        assert_eq!(canonical_media_alias(r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe"), "brave");
    }
}
