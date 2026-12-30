//! Notification-area icons. Programs send them to whatever window is called `Shell_TrayWnd`;
//! this one stands in front of Explorer's, keeps a copy, and passes every message on.
use crate::image::{self, Pixels};
use crate::util::{hwnd, id, text};
use crate::Post;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Icon {
    pub hwnd: isize,
    pub uid: u32,
    guid: u128,
    /// Window handles, list positions and tooltips can all change during a session.
    pub pin_key: String,
    pub tip: String,
    pub image: Option<std::sync::Arc<Pixels>>,
    pub hidden: bool,
    callback: u32,
    version: u32,
}

/// Pure classifier for Windows Explorer / Shell privacy & status tray indicators that should
/// never clutter Smooth's "In background" user-app list (volume, network, battery, notifications,
/// `"2 apps are using your microphone"`, camera/location privacy indicators, Meet Now, Security).
fn is_windows_privacy_or_system_tray(guid: u128, owner_exe_path: Option<&str>, tip: &str, uid: u32) -> bool {
    // Classic Windows shell tray GUIDs (Volume, Network, Battery, Notifications, Input/Privacy).
    if (0x7820_AE73..=0x7820_AE81).contains(&(guid as u32)) {
        return true;
    }
    let tip_low = tip.trim().to_ascii_lowercase();
    let privacy_tip = [
        "using your microphone",
        "using your camera",
        "using your location",
        "are using your",
        "is using your",
        "usando el micrófono",
        "usando el microfono",
        "usando tu micrófono",
        "usando tu microfono",
        "usando la cámara",
        "usando tu cámara",
        "usando tu ubicación",
        "están usando tu",
        "está usando tu",
        "utilisent votre microphone",
        "utilise votre microphone",
        "verwenden ihr mikrofon",
        "verwendet ihr mikrofon",
        "estão usando seu",
        "está usando seu",
    ]
    .iter()
    .any(|p| tip_low.contains(p));
    if privacy_tip {
        return true;
    }
    if let Some(exe) = owner_exe_path {
        let stem = crate::apps::exe_stem(exe);
        let is_shell_host = matches!(
            stem.as_str(),
            "explorer"
                | "shellexperiencehost"
                | "systemsettingsbroker"
                | "sihost"
                | "svchost"
                | "applicationframehost"
                | "runtimebroker"
                | "securityhealthsystray"
        );
        if is_shell_host {
            // Windows 11 privacy indicator (`explorer.exe` `uid=101` / `"2 apps are using your..."`),
            // Meet Now, Safely Remove Hardware, Location, and Security indicators belong to Windows.
            if stem == "explorer" && (uid == 101 || tip_low.contains("mic") || tip_low.contains("camera") || tip_low.contains("location") || tip_low.contains("meet now") || tip_low.contains("windows")) {
                return true;
            }
            if stem != "explorer" {
                return true;
            }
        }
    }
    false
}

impl Icon {
    pub fn available(&self) -> bool {
        !self.hidden && !self.of_windows() && self.image.is_some()
    }

    /// Volume, network, battery, notifications, and privacy indicators (mic/camera/location)
    /// which Windows itself puts in the notification area.
    pub fn of_windows(&self) -> bool {
        let exe = owner_exe(self);
        is_windows_privacy_or_system_tray(self.guid, exe.as_deref(), &self.tip, self.uid)
    }

    fn matches(&self, guid: u128, hwnd: isize, uid: u32) -> bool {
        if guid != 0 {
            self.guid == guid
        } else {
            self.hwnd == hwnd && self.uid == uid
        }
    }
}

fn pin_key(r: &Request, by_guid: bool) -> String {
    if by_guid {
        return format!("guid:{:032x}", r.guid);
    }
    let h = hwnd(r.hwnd);
    if let Some(path) = crate::util::process_path(crate::wins::pid(h)) {
        return format!("app:{}:{}", crate::util::file_stem(&path).to_lowercase(), r.uid);
    }
    // A higher-integrity process may not allow a query for its executable.
    let mut name = [0u16; 256];
    let len = unsafe { GetClassNameW(h, &mut name) };
    format!("class:{}:{}", String::from_utf16_lossy(&name[..len as usize]), r.uid)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Icons(Vec<Icon>),
    /// An old-style balloon: icon owner, title, text.
    Balloon {
        hwnd: isize,
        title: String,
        body: String,
    },
}

/// One request to add, change or remove an icon, as it travels between processes.
#[derive(Debug, PartialEq)]
struct Request {
    what: u32,
    hwnd: isize,
    uid: u32,
    flags: u32,
    callback: u32,
    hicon: isize,
    tip: String,
    state: u32,
    mask: u32,
    info: String,
    version: u32,
    title: String,
    guid: u128,
}
fn parse(b: &[u8]) -> Option<Request> {
    let u = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let s = |at: usize, n: usize| b.get(at..at + n * 2).map(|x| text(&x.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>())).unwrap_or_default();
    if u(0)? != 0x3475_3423 {
        return None;
    }
    const N: usize = 8;
    Some(Request {
        what: u(4)?,
        // Handles travel as 32 bits and are sign-extended.
        hwnd: u(N + 4)? as i32 as isize,
        uid: u(N + 8)?,
        flags: u(N + 12)?,
        callback: u(N + 16)?,
        hicon: u(N + 20)? as i32 as isize,
        tip: s(N + 24, 128),
        state: u(N + 280).unwrap_or(0),
        mask: u(N + 284).unwrap_or(0),
        info: s(N + 288, 256),
        version: u(N + 800).unwrap_or(0),
        title: s(N + 804, 64),
        guid: b.get(N + 936..N + 952).map_or(0, |x| u128::from_le_bytes(x.try_into().unwrap())),
    })
}

/// The icon clicked last and its place on screen.
struct Clicked {
    hwnd: isize,
    uid: u32,
    guid: u128,
    place: RECT,
}
static CLICKED: Mutex<Option<Clicked>> = Mutex::new(None);

/// A program asks where its icon is (`Shell_NotifyIconGetRect`), often to put a menu there. It asks
/// twice, for the corner and for the size. Explorer would name a place on its hidden taskbar.
/// Only the icon clicked last is known. Questions about others still go to Explorer.
fn whereabouts(b: &[u8], clicked: &Clicked) -> Option<isize> {
    let u = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    if u(0)? != 0x3475_3423 {
        return None;
    }
    let guid = u128::from_le_bytes(b.get(24..40)?.try_into().unwrap());
    let same = if guid != 0 { guid == clicked.guid } else { (u(16)? as i32 as isize, u(20)?) == (clicked.hwnd, clicked.uid) };
    let (x, y) = match u(4)? {
        1 => (clicked.place.left, clicked.place.top),
        2 => (clicked.place.right - clicked.place.left, clicked.place.bottom - clicked.place.top),
        _ => return None,
    };
    same.then_some(((y as i16 as i32) << 16 | x as u16 as i32) as isize)
}

const ADD: u32 = 0;
const MODIFY: u32 = 1;
const DELETE: u32 = 2;
const SETVERSION: u32 = 4;

/// Compare two icons by resizing both to 16×16 and computing mean per-channel difference.
/// Returns `true` when the tray HICON is visually the same static app icon (just supplied at low
/// 16×16/24×24 resolution), and `false` when the app drew a distinct dynamic status/badge icon
/// (such as an unread-count overlay or monochrome state glyph).
fn icons_visually_similar(a: &Pixels, b: &Pixels) -> bool {
    if a.w == 0 || a.h == 0 || b.w == 0 || b.h == 0 {
        return false;
    }
    let sa = a.shrink(16, 16);
    let sb = b.shrink(16, 16);
    let mut sum_diff: u64 = 0;
    let mut active_px: u64 = 0;
    for (pa, pb) in sa.bgra.as_chunks::<4>().0.iter().zip(sb.bgra.as_chunks::<4>().0) {
        if pa[3] > 20 || pb[3] > 20 {
            active_px += 1;
            for c in 0..4 {
                sum_diff += pa[c].abs_diff(pb[c]) as u64;
            }
        }
    }
    if active_px == 0 {
        return false;
    }
    // Average per-channel difference across opaque/translucent pixels (0..255).
    // Identical icons resized from 64px vs 16px typically differ by 12–42; distinct badges differ by 85+.
    let avg_channel_diff = sum_diff / (active_px * 4);
    avg_channel_diff <= 56
}

/// Prefer a crisp high-DPI icon from the owning executable when `tray_px` is small (`< 48px`)
/// and matches the executable's own icon; preserve `tray_px` when it is already high-res or
/// represents a custom/dynamic status badge.
fn choose_crisp_tray_icon(tray_px: Option<Pixels>, exe_px: Option<Arc<Pixels>>) -> Option<Arc<Pixels>> {
    match (tray_px, exe_px) {
        (Some(t), Some(e)) => {
            if t.w.max(t.h) < 48 && e.w.max(e.h) >= t.w.max(t.h) && icons_visually_similar(&t, &e) {
                Some(e)
            } else {
                Some(Arc::new(t.fit(64)))
            }
        }
        (Some(t), None) => Some(Arc::new(t.fit(64))),
        (None, Some(e)) => Some(e),
        (None, None) => None,
    }
}

/// Apply a request. Returns whether the list changed, or `None` if there was no such icon.
#[cfg(test)]
fn apply(list: &mut Vec<Icon>, r: &Request, image: impl Fn(isize) -> Option<Pixels>, removed: impl FnOnce(Icon)) -> Option<bool> {
    apply_with_exe(list, r, image, |_| None, removed)
}

fn apply_with_exe(
    list: &mut Vec<Icon>,
    r: &Request,
    image: impl Fn(isize) -> Option<Pixels>,
    mut exe_icon: impl FnMut(&Icon) -> Option<Arc<Pixels>>,
    removed: impl FnOnce(Icon),
) -> Option<bool> {
    let by_guid = r.flags & NIF_GUID.0 != 0 && r.guid != 0;
    let guid = if by_guid { r.guid } else { 0 };
    let at = list.iter().position(|i| i.matches(guid, r.hwnd, r.uid));
    match r.what {
        DELETE => at.map(|i| {
            removed(list.remove(i));
            true
        }),
        SETVERSION => at.map(|i| {
            list[i].version = r.version;
            false
        }),
        ADD | MODIFY => {
            if r.what == MODIFY && at.is_none() {
                return None;
            }
            let i = at.unwrap_or_else(|| {
                list.push(Icon { hwnd: r.hwnd, uid: r.uid, guid, pin_key: pin_key(r, by_guid), ..Default::default() });
                list.len() - 1
            });
            let before = list[i].clone();
            let o = &mut list[i];
            // A program that names its icon by GUID may leave its window out of later requests.
            // Keep the one we know, or the icon is taken for dead and removed.
            if r.hwnd != 0 {
                (o.hwnd, o.uid) = (r.hwnd, r.uid);
            }
            if r.flags & NIF_MESSAGE.0 != 0 {
                o.callback = r.callback;
            }
            if r.flags & NIF_TIP.0 != 0 {
                o.tip = r.tip.clone();
            }
            if r.flags & NIF_ICON.0 != 0 {
                if let Some(p) = image(r.hicon) {
                    let upgraded = if p.w.max(p.h) < 48 {
                        choose_crisp_tray_icon(Some(p), exe_icon(o))
                    } else {
                        Some(Arc::new(p.fit(64)))
                    };
                    if let Some(next) = upgraded {
                        if o.image.as_deref() != Some(next.as_ref()) {
                            o.image = Some(next);
                        }
                    }
                }
            }
            if o.image.is_none() && o.hwnd != 0 {
                if let Some(e) = exe_icon(o) {
                    o.image = Some(e);
                }
            }
            if r.flags & NIF_STATE.0 != 0 && r.mask & NIS_HIDDEN.0 != 0 {
                o.hidden = r.state & NIS_HIDDEN.0 != 0;
            }
            Some(before != list[i] || at.is_none())
        }
        _ => Some(false),
    }
}

/// On TaskbarCreated some programs (e.g. Proton VPN) delete their icon before adding it
/// again. The delete can come to us and the add go to Explorer's new window.
#[derive(Default)]
struct Restart {
    bar: isize,
    wait: u8,
    removed: Vec<Removed>,
}
struct Removed {
    guid: u128,
    hwnd: isize,
    uid: u32,
    pid: u32,
}
impl Restart {
    fn remember(&mut self, i: &Icon, owner: impl Fn(isize) -> u32) {
        // A delete can precede the first tick of a restart. Ignore ordinary deletes
        // while the taskbar from the last tick is still alive.
        if !i.available() || (self.wait == 0 && owner(self.bar) != 0) {
            return;
        }
        let pid = owner(i.hwnd);
        if pid != 0 && pid != std::process::id() {
            self.removed.push(Removed { guid: i.guid, hwnd: i.hwnd, uid: i.uid, pid });
        }
    }

    /// Once the new taskbar has settled, ask only owners whose icons never came back.
    fn tick(&mut self, bar: isize, in_front: bool, icons: &[Icon], pid: impl Fn(isize) -> u32) -> Vec<isize> {
        if bar != self.bar {
            self.bar = bar;
            self.wait = 2;
            return vec![];
        }
        if self.wait == 0 {
            self.removed.clear();
            return vec![];
        }
        self.wait -= 1;
        if self.wait > 0 {
            return vec![];
        }
        let mut ask = vec![];
        for r in self.removed.drain(..) {
            if bar == 0 || !in_front || icons.iter().any(|i| i.matches(r.guid, r.hwnd, r.uid)) {
                continue;
            }
            if !ask.contains(&r.hwnd) && pid(r.hwnd) == r.pid {
                ask.push(r.hwnd);
            }
        }
        ask
    }
}

struct Host {
    icons: Vec<Icon>,
    post: Post<Event>,
    restart: Restart,
    /// Bounded cache of high-DPI 64px exe/package icons for background tray processes.
    exe_icons: HashMap<String, Option<Arc<Pixels>>>,
}
thread_local!(static HOST: RefCell<Option<Host>> = const { RefCell::new(None) });
static WINDOW: AtomicIsize = AtomicIsize::new(0);

fn explorer() -> Option<HWND> {
    crate::taskbar::explorer_bars().into_iter().next()
}
/// Explorer sends this to whichever window is called `Shell_TrayWnd` while it starts its taskbar.
/// Forwarded with `SendMessage`, Explorer runs the startup inside our synchronous send and
/// aborts; posted, Explorer handles it in its own loop, as it expects.
const START_TASKBAR: u32 = 0x574;
fn forward(m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(h) = explorer() else { return LRESULT(0) };
    if m == START_TASKBAR {
        let _ = unsafe { PostMessageW(Some(h), m, w, l) };
        return LRESULT(0);
    }
    let mut out = 0usize;
    unsafe {
        SendMessageTimeoutW(h, m, w, l, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 1500, Some(&mut out));
    }
    LRESULT(out as isize)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarDataV2 {
    size: u32,
    hwnd: u32,
    callback: u32,
    edge: u32,
    rect: RECT,
    param: i64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarMsg {
    data: AppBarDataV2,
    message: u32,
    _pad0: u32,
    shared: i64,
    source_pid: u32,
    _pad1: u32,
}

type FarProc = unsafe extern "system" fn() -> isize;
type ShAllocSharedFn = unsafe extern "system" fn(*const c_void, u32, u32) -> *mut c_void;
type ShLockSharedFn = unsafe extern "system" fn(*mut c_void, u32) -> *mut c_void;
type ShUnlockSharedFn = unsafe extern "system" fn(*mut c_void) -> BOOL;
type ShFreeSharedFn = unsafe extern "system" fn(*mut c_void, u32) -> BOOL;

struct ShShared {
    alloc: ShAllocSharedFn,
    lock: ShLockSharedFn,
    unlock: ShUnlockSharedFn,
    free: ShFreeSharedFn,
}

fn sh_shared() -> Option<&'static ShShared> {
    static API: OnceLock<Option<ShShared>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let m = LoadLibraryExW(w!("shlwapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let alloc = std::mem::transmute::<FarProc, ShAllocSharedFn>(GetProcAddress(m, s!("SHAllocShared"))?);
        let lock = std::mem::transmute::<FarProc, ShLockSharedFn>(GetProcAddress(m, s!("SHLockShared"))?);
        let unlock = std::mem::transmute::<FarProc, ShUnlockSharedFn>(GetProcAddress(m, s!("SHUnlockShared"))?);
        let free = std::mem::transmute::<FarProc, ShFreeSharedFn>(GetProcAddress(m, s!("SHFreeShared"))?);
        Some(ShShared { alloc, lock, unlock, free })
    })
    .as_ref()
}

fn appbar_needs_remarshal(cb_data: u32, msg: &AppBarMsg) -> bool {
    cb_data as usize == size_of::<AppBarMsg>() && msg.data.size as usize == size_of::<AppBarDataV2>() && msg.shared != 0 && msg.source_pid != 0
}

/// `SHAppBarMessage` allocates its shared `APPBARDATA` block for whichever process owns the
/// topmost `Shell_TrayWnd` (us). Re-allocate it for Explorer's process before forwarding so
/// in-process, elevated, and third-party AppBar calls (`ABM_QUERYPOS`, `ABM_SETPOS`, etc.) all
/// succeed and receive Explorer's updated rectangle back.
unsafe fn forward_appbar(w: WPARAM, c: &COPYDATASTRUCT) -> LRESULT {
    let raw = || forward(WM_COPYDATA, w, LPARAM(c as *const _ as isize));
    if c.lpData.is_null() || c.cbData as usize != size_of::<AppBarMsg>() {
        return raw();
    }
    let mut msg = unsafe { std::ptr::read_unaligned(c.lpData as *const AppBarMsg) };
    if !appbar_needs_remarshal(c.cbData, &msg) {
        return raw();
    }
    let (Some(eh), Some(sh)) = (explorer(), sh_shared()) else {
        return raw();
    };
    let mut explorer_pid = 0u32;
    unsafe { GetWindowThreadProcessId(eh, Some(&mut explorer_pid)) };
    if explorer_pid == 0 {
        return raw();
    }
    let old = unsafe { (sh.lock)(msg.shared as *mut c_void, msg.source_pid) };
    if old.is_null() {
        return raw();
    }
    let new_h = unsafe { (sh.alloc)(old, size_of::<AppBarDataV2>() as u32, explorer_pid) };
    if new_h.is_null() {
        unsafe {
            let _ = (sh.unlock)(old);
        }
        return raw();
    }
    msg.shared = new_h as isize as i64;
    msg.source_pid = explorer_pid;
    let fwd = COPYDATASTRUCT { dwData: c.dwData, cbData: size_of::<AppBarMsg>() as u32, lpData: &mut msg as *mut _ as *mut c_void };
    let mut out = 0usize;
    let sent = unsafe { SendMessageTimeoutW(eh, WM_COPYDATA, w, LPARAM(&fwd as *const _ as isize), SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 1500, Some(&mut out)) };
    if sent.0 != 0 {
        let back = unsafe { (sh.lock)(new_h, explorer_pid) };
        if !back.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(back as *const u8, old as *mut u8, size_of::<AppBarDataV2>());
                let _ = (sh.unlock)(back);
            }
        }
    }
    unsafe {
        let _ = (sh.free)(new_h, explorer_pid);
        let _ = (sh.unlock)(old);
    }
    LRESULT(out as isize)
}

/// Programs look on the first taskbar for the window that keeps the list of tasks. Without it `ITaskbarList` refuses to
/// work at all, which some programs do not survive. Explorer still has one, and a new one whenever it starts again.
unsafe fn lend_tasks(h: HWND) -> isize {
    const NAME: PCWSTR = w!("TaskbandHWND");
    unsafe {
        let bar = explorer();
        let real = bar.map(|e| GetPropW(e, NAME)).unwrap_or_default();
        if real != GetPropW(h, NAME) {
            let _ = if real.is_invalid() { RemovePropW(h, NAME).map(|_| ()) } else { SetPropW(h, NAME, Some(real)) };
        }
        bar.map_or(0, id)
    }
}

const RAISE: usize = 1;

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_COPYDATA => {
                let c = &*(l.0 as *const COPYDATASTRUCT);
                if c.dwData == 3 && !c.lpData.is_null() {
                    let bytes = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
                    if let Some(at) = CLICKED.lock().unwrap().as_ref().and_then(|i| whereabouts(bytes, i)) {
                        return LRESULT(at);
                    }
                }
                let through = if c.dwData == 0 { forward_appbar(w, c) } else { forward(m, w, l) };
                if c.dwData != 1 || c.lpData.is_null() {
                    return through;
                }
                let bytes = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
                let Some(r) = parse(bytes) else { return through };
                let mut ok = through;
                let mut events = vec![];
                HOST.with_borrow_mut(|host| {
                    let Some(host) = host else { return };
                    let icons = &mut host.icons;
                    let restart = &mut host.restart;
                    let exe_icons = &mut host.exe_icons;
                    let lookup_exe = |ic: &Icon| -> Option<Arc<Pixels>> {
                        let key = icon_key(ic);
                        if key.is_empty() {
                            return None;
                        }
                        let low = key.to_ascii_lowercase();
                        if let Some(cached) = exe_icons.get(&low) {
                            return cached.clone();
                        }
                        if exe_icons.len() >= 48 {
                            exe_icons.clear();
                        }
                        let loaded = crate::apps::exe_icon(&key, 64)
                            .or_else(|| crate::apps::icon(&key, 64))
                            .map(|p| Arc::new(p.fit(64)));
                        exe_icons.insert(low, loaded.clone());
                        loaded
                    };
                    match apply_with_exe(icons, &r, |i| image::from_hicon(HICON(i as _)), lookup_exe, |i| restart.remember(&i, window_pid)) {
                        Some(changed) => {
                            ok = LRESULT(1);
                            if changed {
                                events.push((host.post.clone(), Event::Icons(host.icons.clone())));
                            }
                        }
                        None => ok = LRESULT(0),
                    }
                    if r.what <= MODIFY && r.flags & NIF_INFO.0 != 0 && !r.info.is_empty() {
                        events.push((host.post.clone(), Event::Balloon { hwnd: r.hwnd, title: r.title.clone(), body: r.info.clone() }));
                    }
                });
                for (p, e) in events {
                    p(e);
                }
                ok
            }
            WM_TIMER => {
                let bar = lend_tasks(h);
                // Explorer raises its own window now and then; whoever is in front gets the icons.
                let mut first = FindWindowW(w!("Shell_TrayWnd"), None).ok();
                if first.is_some_and(|f| f != h) {
                    let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    first = FindWindowW(w!("Shell_TrayWnd"), None).ok();
                }
                let mut ask = vec![];
                let dead = HOST.with_borrow_mut(|host| {
                    let host = host.as_mut()?;
                    let n = host.icons.len();
                    host.icons.retain(|i| IsWindow(Some(hwnd(i.hwnd))).as_bool());
                    ask = host.restart.tick(bar, first == Some(h), &host.icons, window_pid);
                    (n != host.icons.len()).then(|| (host.post.clone(), host.icons.clone()))
                });
                if let Some((p, i)) = dead {
                    p(Event::Icons(i));
                }
                for owner in ask {
                    let _ = PostMessageW(Some(hwnd(owner)), RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0));
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_DESTROY => {
                let _ = RemovePropW(h, w!("TaskbandHWND"));
                PostQuitMessage(0);
                LRESULT(0)
            }
            // Everything else that programs ask of the taskbar goes to the real one.
            _ if m >= WM_USER => forward(m, w, l),
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

/// Start collecting icons. Programs are asked to send theirs again.
pub fn start(post: Post<Event>) {
    if WINDOW.load(Relaxed) != 0 {
        return;
    }
    crate::util::thread("tray", move || unsafe {
        let Ok(hi) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: w!("Shell_TrayWnd"), ..Default::default() };
        RegisterClassW(&wc);
        HOST.set(Some(Host { icons: vec![], post, restart: Restart::default(), exe_icons: HashMap::new() }));
        let Ok(h) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Shell_TrayWnd"), None, WS_POPUP, 0, 0, 0, 0, None, None, Some(hi.into()), None) else { return };
        // Programs look for the notification area inside.
        let _ = CreateWindowExW(Default::default(), w!("Static"), None, WS_CHILD, 0, 0, 0, 0, Some(h), None, Some(hi.into()), None);
        // Programs running as administrator are allowed to talk to us, and so are the ones below.
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        let bar = lend_tasks(h);
        HOST.with_borrow_mut(|host| {
            if let Some(host) = host {
                host.restart.bar = bar;
            }
        });
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        WINDOW.store(id(h), Relaxed);
        SetTimer(Some(h), RAISE, 2000, None);
        let _ = SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        WINDOW.store(0, Relaxed);
        let _ = UnregisterClassW(w!("Shell_TrayWnd"), Some(hi.into()));
    });
}
pub fn stop() {
    let h = WINDOW.load(Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(Some(hwnd(h)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        for _ in 0..100 {
            if WINDOW.load(Relaxed) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Left,
    /// The second click; the first was already sent.
    Double,
    Right,
    Middle,
}

/// Tell the icon's owner it was clicked at a point on screen. `place`: where the icon itself is.
pub fn click(i: &Icon, c: Click, x: i32, y: i32, place: RECT) {
    unsafe {
        if i.callback == 0 || !IsWindow(Some(hwnd(i.hwnd))).as_bool() {
            return;
        }
        *CLICKED.lock().unwrap() = Some(Clicked { hwnd: i.hwnd, uid: i.uid, guid: i.guid, place });
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd(i.hwnd), Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let modern = i.version >= 4;
        let send = |msg: u32| {
            let (w, l) = if modern { (((y as u16 as usize) << 16) | x as u16 as usize, ((i.uid << 16) | msg) as isize) } else { (i.uid as usize, msg as isize) };
            let _ = SendNotifyMessageW(hwnd(i.hwnd), i.callback, WPARAM(w), LPARAM(l));
        };
        send(WM_MOUSEMOVE);
        match c {
            Click::Left => {
                send(WM_LBUTTONDOWN);
                send(WM_LBUTTONUP);
                if i.version >= 3 {
                    send(NIN_SELECT);
                }
            }
            Click::Double => {
                send(WM_LBUTTONDBLCLK);
                send(WM_LBUTTONUP);
            }
            Click::Right => {
                send(WM_RBUTTONDOWN);
                send(WM_RBUTTONUP);
                if i.version >= 3 {
                    send(WM_CONTEXTMENU);
                }
            }
            Click::Middle => {
                send(WM_MBUTTONDOWN);
                send(WM_MBUTTONUP);
            }
        }
    }
}
fn window_pid(w: isize) -> u32 {
    crate::wins::pid(hwnd(w))
}
pub fn owner_pid(i: &Icon) -> u32 {
    window_pid(i.hwnd)
}
pub fn owner_exe(i: &Icon) -> Option<String> {
    let pid = owner_pid(i);
    (pid != 0).then(|| crate::util::process_path(pid)).flatten()
}
/// Best high-DPI icon key for a background tray app (UWP AUMID if packaged, else owning exe path).
pub fn icon_key(i: &Icon) -> String {
    let pid = owner_pid(i);
    if pid != 0 {
        if let Ok(p) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
            let (mut buf, mut n) = ([0u16; 256], 256u32);
            let ok = unsafe { GetApplicationUserModelId(p, &mut n, Some(PWSTR(buf.as_mut_ptr()))).is_ok() };
            unsafe {
                let _ = CloseHandle(p);
            }
            if ok {
                let aumid = text(&buf);
                if !aumid.is_empty() {
                    return aumid;
                }
            }
        }
    }
    owner_exe(i).unwrap_or_default()
}
/// Resolve a crisp `px`-pixel icon for a tray/background app, upgrading static 16×16 HICONs
/// directly from its executable/package manifest while preserving dynamic status/badge icons.
pub fn crisp_icon(i: &Icon, px: i32) -> Option<Pixels> {
    let px = px.clamp(16, 128);
    let key = icon_key(i);
    let exe_px = (!key.is_empty())
        .then(|| crate::apps::exe_icon(&key, px).or_else(|| crate::apps::icon(&key, px)))
        .flatten()
        .map(Arc::new);
    let tray_px = i.image.as_deref().cloned();
    choose_crisp_tray_icon(tray_px, exe_px).map(|arc| (*arc).clone().fit(px as u32))
}
/// Clean human-readable name for a background tray app (tooltip first line, or executable description).
pub fn app_name(i: &Icon) -> String {
    let first_line = i.tip.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if !first_line.is_empty() {
        return first_line.to_string();
    }
    if let Some(exe) = owner_exe(i) {
        let desc = crate::wins::describe(&exe);
        if !desc.is_empty() {
            return desc;
        }
        return crate::util::file_stem(&exe);
    }
    "Background app".into()
}
/// Gracefully ask a background tray app to close by posting `WM_CLOSE` to its tray window and
/// any top-level windows belonging to its process (never touching Windows Explorer / desktop).
pub fn quit(i: &Icon) -> bool {
    let pid = owner_pid(i);
    if crate::wins::is_shell(pid) {
        return false;
    }
    let lister = crate::wins::Lister::default();
    let mut sent = false;
    for w in lister.list().into_iter().filter(|w| w.pid == pid) {
        crate::wins::close(w.hwnd);
        sent = true;
    }
    if i.hwnd != 0 && unsafe { IsWindow(Some(hwnd(i.hwnd))).as_bool() } {
        unsafe {
            let _ = PostMessageW(Some(hwnd(i.hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        sent = true;
    }
    sent
}
/// Open the owning app's native tray context menu (`WM_RBUTTONDOWN`/`WM_RBUTTONUP`/`WM_CONTEXTMENU`).
pub fn open_native_menu(i: &Icon, x: i32, y: i32, place: RECT) {
    click(i, Click::Right, x, y, place);
}

/// Stable normalized identifier for hiding/unhiding background tray apps across restarts.
pub fn tray_app_key(tip: &str, exe: &str) -> String {
    let exe_trimmed = exe.trim();
    if !exe_trimmed.is_empty() {
        let stem = crate::apps::exe_stem(exe_trimmed);
        if !stem.is_empty() {
            return format!("exe:{stem}");
        }
    }
    let first = tip.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if !first.is_empty() {
        return format!("tip:{}", first.to_ascii_lowercase());
    }
    String::new()
}

/// Open Windows Explorer selecting the background app's executable (`explorer.exe /select,"<path>"`).
pub fn open_tray_app_location(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Some(path) = crate::util::process_path(pid) else {
        return false;
    };
    if !std::path::Path::new(&path).exists() {
        return false;
    }
    let arg = HSTRING::from(format!("/select,\"{path}\""));
    unsafe { ShellExecuteW(None, w!("open"), w!("explorer.exe"), PCWSTR(arg.as_ptr()), None, SW_SHOWNORMAL).0 as isize > 32 }
}

/// Force-terminate a background tray app (refuses to terminate Explorer / desktop shell).
pub fn force_quit(i: &Icon) -> bool {
    crate::wins::end_task(owner_pid(i))
}

/// On-demand summary of a background tray process (for the `^` In-background panel).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackgroundItem {
    pub tray_index: usize,
    pub pid: u32,
    pub exe: String,
    pub name: String,
    /// Private memory usage in bytes (0 if inaccessible).
    pub memory: u64,
}

fn pid_memory(pid: u32) -> u64 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid == 0 {
        return 0;
    }
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return 0 };
        let mut c = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        let ok = GetProcessMemoryInfo(p, &mut c as *mut _ as _, c.cb).is_ok();
        let _ = CloseHandle(p);
        if ok { c.PrivateUsage as u64 } else { 0 }
    }
}

/// Inspect available tray icons on demand (zero background polling).
pub fn background_info(icons: &[Icon]) -> Vec<BackgroundItem> {
    icons
        .iter()
        .enumerate()
        .filter(|(_, i)| i.available())
        .map(|(tray_index, i)| {
            let pid = owner_pid(i);
            BackgroundItem {
                tray_index,
                pid,
                exe: owner_exe(i).unwrap_or_default(),
                name: app_name(i),
                memory: pid_memory(pid),
            }
        })
        .collect()
}

pub fn double_click_time() -> std::time::Duration {
    std::time::Duration::from_millis(unsafe { GetDoubleClickTime() } as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wire(what: u32, uid: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; 8 + 956];
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, 0x3475_3423);
        put(4, what);
        put(8 + 4, 0xFFFF_FF00);
        put(8 + 8, uid);
        put(8 + 12, flags);
        put(8 + 16, 1234);
        for (i, u) in tip.encode_utf16().enumerate() {
            b[8 + 24 + i * 2..][..2].copy_from_slice(&u.to_le_bytes());
        }
        b
    }
    #[test]
    fn life_of_an_icon() {
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, b: Vec<u8>| apply(l, &parse(&b).unwrap(), |_| None, drop);
        assert_eq!(go(&mut l, wire(MODIFY, 7, 5, "x")), None, "changing an unknown icon fails");
        assert_eq!(go(&mut l, wire(ADD, 7, 5, "Zażółć")), Some(true));
        assert_eq!((l[0].tip.as_str(), l[0].hwnd, l[0].callback), ("Zażółć", -256, 1234));
        assert_eq!(go(&mut l, wire(MODIFY, 7, 4, "Zażółć")), Some(false), "same tip, nothing to redraw");
        assert_eq!(go(&mut l, wire(DELETE, 7, 0, "")), Some(true));
        assert!(l.is_empty());
    }
    /// As Proton VPN does it: the window comes with the icon and is left out afterwards.
    #[test]
    fn an_icon_named_by_guid_keeps_its_window() {
        let named = |what: u32, window: u32, state: u32| {
            let mut b = wire(what, 0, NIF_GUID.0 | NIF_STATE.0, "");
            let mut put = |at: usize, v: u32| b[8 + at..][..4].copy_from_slice(&v.to_le_bytes());
            put(4, window);
            put(280, state);
            put(284, NIS_HIDDEN.0);
            put(936, 0x5048_7227);
            b
        };
        let mut l = vec![];
        let go = |l: &mut Vec<Icon>, b: Vec<u8>| apply(l, &parse(&b).unwrap(), |_| None, drop);
        assert_eq!(go(&mut l, named(ADD, 67296, NIS_HIDDEN.0)), Some(true));
        let key = l[0].pin_key.clone();
        assert_eq!(go(&mut l, named(MODIFY, 0, 0)), Some(true), "it comes out of hiding");
        assert_eq!((l.len(), l[0].hwnd, l[0].hidden), (1, 67296, false));
        go(&mut l, named(DELETE, 67296, 0));
        go(&mut l, named(ADD, 72951, 0));
        assert_eq!(l[0].pin_key, key);
    }
    #[test]
    fn ask_once_for_an_icon_that_went_to_explorer() {
        let mut restart = Restart { bar: 10, ..Default::default() };
        let owner = |h| if h == 42 { 7 } else { 0 };
        let icon = Icon { hwnd: 42, guid: 123, image: Some(Pixels { w: 1, h: 1, bgra: vec![0; 4] }.into()), ..Default::default() };
        let mut list = vec![icon.clone()];
        let mut delete = parse(&wire(DELETE, 0, NIF_GUID.0, "")).unwrap();
        delete.hwnd = 0;
        delete.guid = 123;
        // The old bar is gone, but we haven't had a timer tick yet.
        assert_eq!(apply(&mut list, &delete, |_| None, |i| restart.remember(&i, owner)), Some(true));
        assert!(list.is_empty());
        assert_eq!(restart.removed.len(), 1);
        assert!(restart.tick(0, true, &list, owner).is_empty());
        assert!(restart.tick(0, true, &list, owner).is_empty());
        assert!(restart.tick(11, false, &list, owner).is_empty());
        restart.remember(&Icon { guid: 456, ..icon }, owner);
        assert!(restart.tick(12, false, &list, owner).is_empty());
        assert!(restart.tick(12, true, &list, owner).is_empty());
        assert_eq!(restart.tick(12, true, &list, owner), [42], "one message even for two icons");
        assert!(restart.tick(12, true, &list, owner).is_empty());
    }
    #[test]
    fn skip_normal_deletes_returned_icons_and_reused_windows() {
        let mut restart = Restart { bar: 10, ..Default::default() };
        let icon = Icon { hwnd: 42, guid: 123, image: Some(Pixels { w: 1, h: 1, bgra: vec![0; 4] }.into()), ..Default::default() };
        restart.remember(&icon, |_| 7);
        assert!(restart.removed.is_empty(), "old taskbar still alive");
        let owner = |h| if h == 10 { 0 } else { 7 };
        restart.remember(&icon, owner);
        restart.remember(&Icon { hwnd: 43, guid: 0, ..icon.clone() }, owner);
        assert_eq!(restart.removed.len(), 2);
        let list = [Icon { hwnd: 44, ..icon }];
        for _ in 0..3 {
            assert!(restart.tick(11, true, &list, |h| if h == 43 { 8 } else { 7 }).is_empty());
        }
        assert!(restart.removed.is_empty());
    }
    #[test]
    fn a_program_learns_where_its_icon_was_clicked() {
        let ask = |what: u32, window: u32, uid: u32, guid: u128| {
            let mut b: Vec<u8> = [0x3475_3423, what, 40, 0, window, uid].iter().flat_map(|v: &u32| v.to_le_bytes()).collect();
            b.extend(guid.to_le_bytes());
            b
        };
        // On a screen to the left of the main one.
        let mut i = Clicked { hwnd: -256, uid: 7, guid: 0, place: RECT { left: -300, top: 1030, right: -268, bottom: 1062 } };
        let pair = |v: Option<isize>| v.map(|v| (v as i16, (v >> 16) as i16));
        assert_eq!(pair(whereabouts(&ask(1, 0xFFFF_FF00, 7, 0), &i)), Some((-300, 1030)));
        assert_eq!(pair(whereabouts(&ask(2, 0xFFFF_FF00, 7, 0), &i)), Some((32, 32)), "the size and not the other corner");
        assert_eq!(whereabouts(&ask(1, 0xFFFF_FF00, 8, 0), &i), None, "another icon");
        assert_eq!(whereabouts(&ask(1, 0, 0, 5), &i), None);
        i.guid = 5;
        assert_eq!(pair(whereabouts(&ask(1, 0, 0, 5), &i)), Some((-300, 1030)));
        assert_eq!(whereabouts(&ask(1, 0, 0, 5)[..30], &i), None);
        assert_eq!(whereabouts(&[], &i), None);
    }
    #[test]
    fn upgrades_static_low_res_tray_icons_but_preserves_dynamic_badges() {
        // Solid orange 64×64 exe icon vs identical 16×16 tray icon -> upgrades to 64×64!
        let make = |size: u32, rgba: [u8; 4]| Pixels { w: size, h: size, bgra: rgba.repeat((size * size) as usize) };
        let exe_orange = Arc::new(make(64, [20, 120, 240, 255]));
        let tray_low = make(16, [22, 118, 238, 255]);
        let picked = choose_crisp_tray_icon(Some(tray_low), Some(exe_orange.clone())).unwrap();
        assert_eq!((picked.w, picked.h), (64, 64));

        // Distinct white unread badge 16×16 tray icon vs green 64×64 exe icon -> keeps badge!
        let exe_green = Arc::new(make(64, [90, 200, 40, 255]));
        let tray_badge = make(16, [250, 250, 250, 255]);
        let kept = choose_crisp_tray_icon(Some(tray_badge), Some(exe_green)).unwrap();
        assert_eq!((kept.w, kept.h), (16, 16));
    }
    #[test]
    fn rubbish_is_refused() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&[1; 40]), None);
        assert!(parse(&wire(ADD, 1, 0, "a")[..40]).is_some_and(|r| r.tip.is_empty()));
    }
    #[test]
    fn appbar_wire_layout_matches_windows() {
        assert_eq!(size_of::<AppBarDataV2>(), 40);
        assert_eq!(size_of::<AppBarMsg>(), 64);
        assert_eq!(std::mem::offset_of!(AppBarDataV2, rect), 16);
        assert_eq!(std::mem::offset_of!(AppBarMsg, message), 40);
        assert_eq!(std::mem::offset_of!(AppBarMsg, shared), 48);
        assert_eq!(std::mem::offset_of!(AppBarMsg, source_pid), 56);
        let mut msg =
            AppBarMsg { data: AppBarDataV2 { size: 40, hwnd: 1, callback: 0, edge: 3, rect: RECT::default(), param: 0 }, message: ABM_SETPOS, _pad0: 0, shared: 0x1234, source_pid: 42, _pad1: 0 };
        assert!(appbar_needs_remarshal(64, &msg));
        assert!(!appbar_needs_remarshal(32, &msg));
        msg.shared = 0;
        assert!(!appbar_needs_remarshal(64, &msg));
        msg.shared = 0x1234;
        msg.data.size = 48;
        assert!(!appbar_needs_remarshal(64, &msg));
    }
    #[test]
    fn app_name_uses_first_non_empty_tooltip_line() {
        let icon = Icon { tip: "\n  Discord  \nConnected to Voice".into(), ..Default::default() };
        assert_eq!(app_name(&icon), "Discord");
        assert_eq!(app_name(&Icon::default()), "Background app");
    }

    #[test]
    fn filters_windows_privacy_mic_indicator_while_keeping_user_apps() {
        // Explorer uid=101 privacy mic indicator ("2 apps are using your microphone") must be hidden.
        assert!(is_windows_privacy_or_system_tray(0, Some(r"C:\Windows\explorer.exe"), "2 apps are using your microphone", 101));
        assert!(is_windows_privacy_or_system_tray(0, Some(r"C:\Windows\explorer.exe"), "", 101));
        assert!(is_windows_privacy_or_system_tray(0, None, "2 apps are using your microphone", 9));
        assert!(is_windows_privacy_or_system_tray(0, None, "2 aplicaciones están usando tu micrófono", 9));
        assert!(is_windows_privacy_or_system_tray(0x7820_AE73, None, "Volume", 0));

        // Genuine user background apps must remain visible.
        assert!(!is_windows_privacy_or_system_tray(0, Some(r"C:\Users\Ada\AppData\Local\rustyfiles\current\rustyfiles.exe"), "rustyfiles", 1));
        assert!(!is_windows_privacy_or_system_tray(0, Some(r"C:\Users\Ada\AppData\Local\Hyperbox\current\hyperbox.exe"), "Hyperbox", 1));
        assert!(!is_windows_privacy_or_system_tray(0, Some(r"C:\Users\Ada\Documents\VoxMix\Release\VoxMix.App.exe"), "Coda", 1));
        assert!(!is_windows_privacy_or_system_tray(0, Some(r"C:\Users\Ada\AppData\Local\Programs\ZapFast\zapfast.exe"), "ZapFast", 2));
        assert!(!is_windows_privacy_or_system_tray(0, Some(r"C:\Program Files\Windhawk\windhawk.exe"), "Windhawk", 1));
    }

    #[test]
    fn tray_app_key_normalizes_exe_and_tooltip_consistently() {
        assert_eq!(
            tray_app_key("Discord - Online\nVoice Connected", r"C:\Users\Ada\AppData\Local\Discord\app-1.0\Discord.exe"),
            "exe:discord"
        );
        assert_eq!(
            tray_app_key("  Coda  \nRunning", r"C:\Users\Ada\Documents\VoxMix\Release\VoxMix.App.exe"),
            "exe:voxmix.app"
        );
        assert_eq!(tray_app_key("\n  Proton VPN  \nConnected", ""), "tip:proton vpn");
        assert_eq!(tray_app_key("   ", ""), "");
    }
}
