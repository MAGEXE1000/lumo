//! Battery, power modes and plans, screen brightness.
use crate::Post;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;
use windows::core::*;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_BINARY};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::IO::DeviceIoControl;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub plugged: bool,
    pub saver: bool,
    pub minutes: Option<u32>,
}
pub fn battery() -> Option<Battery> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    // 128: no battery; 255: unknown.
    (s.BatteryFlag & 128 == 0 && s.BatteryFlag != 255 && s.BatteryLifePercent <= 100).then_some(Battery {
        percent: s.BatteryLifePercent,
        charging: s.BatteryFlag & 8 != 0,
        plugged: s.ACLineStatus == 1,
        saver: s.SystemStatusFlag == 1,
        minutes: (s.BatteryLifeTime != u32::MAX).then_some(s.BatteryLifeTime / 60),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Efficiency,
    Balanced,
    Performance,
}
const EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const BETTER: GUID = GUID::from_u128(0x3af9b8d9_7c97_431d_ad78_34a8bfea439f);
const BEST: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

fn powrprof(name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    static DLL: OnceLock<Option<isize>> = OnceLock::new();
    let h = (*DLL.get_or_init(|| unsafe { LoadLibraryExW(w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok().map(|h| h.0 as isize) }))?;
    unsafe { GetProcAddress(HMODULE(h as _), name) }
}
/// The slider in Windows' power settings. `None` when the current plan has no modes.
pub fn mode() -> Option<Mode> {
    unsafe {
        let f: unsafe extern "system" fn(*mut GUID) -> u32 = std::mem::transmute(powrprof(s!("PowerGetEffectiveOverlayScheme"))?);
        let mut g = GUID::zeroed();
        (f(&mut g) == 0).then_some(match g {
            EFFICIENCY => Mode::Efficiency,
            BEST | BETTER => Mode::Performance,
            _ => Mode::Balanced,
        })
    }
}
fn set_mode(m: Mode) {
    unsafe {
        let Some(f) = powrprof(s!("PowerSetActiveOverlayScheme")) else { return };
        let f: unsafe extern "system" fn(*const GUID) -> u32 = std::mem::transmute(f);
        f(&match m {
            Mode::Efficiency => EFFICIENCY,
            Mode::Balanced => GUID::zeroed(),
            Mode::Performance => BEST,
        });
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub id: u128,
    pub name: String,
    pub active: bool,
}
pub fn plans() -> Vec<Plan> {
    unsafe {
        let mut p = std::ptr::null_mut();
        let active = if PowerGetActiveScheme(None, &mut p).is_ok() && !p.is_null() {
            let g = *p;
            let _ = LocalFree(Some(HLOCAL(p as _)));
            g
        } else {
            GUID::zeroed()
        };
        let mut out = vec![];
        for i in 0.. {
            let (mut g, mut n) = (GUID::zeroed(), 16u32);
            if PowerEnumerate(None, None, None, ACCESS_SCHEME, i, Some(&mut g as *mut _ as _), &mut n).is_err() {
                break;
            }
            let (mut b, mut n) = ([0u16; 256], 512u32);
            if PowerReadFriendlyName(None, Some(&g), None, None, Some(b.as_mut_ptr() as _), &mut n).is_ok() {
                out.push(Plan { id: g.to_u128(), name: crate::util::text(&b), active: g == active });
            }
        }
        out
    }
}
fn set_plan(id: u128) {
    let _ = unsafe { PowerSetActiveScheme(None, Some(&GUID::from_u128(id))) };
}

#[derive(Clone, Copy, Debug)]
pub enum Pick {
    Refresh,
    Mode(Mode),
    Plan(u128),
}
/// Sets and tells the mode and the plans away from the interface: Windows takes a third of a second to say which mode is on.
pub fn schemes(post: Post<(Option<Mode>, Vec<Plan>)>) -> Sender<Pick> {
    let (tx, rx) = channel::<Pick>();
    crate::util::thread("schemes", move || {
        let mut next = rx.recv().ok();
        while let Some(first) = next {
            for p in std::iter::once(first).chain(rx.try_iter()) {
                match p {
                    Pick::Refresh => {}
                    Pick::Mode(m) => set_mode(m),
                    Pick::Plan(id) => set_plan(id),
                }
            }
            let now = (mode(), plans());
            // What was picked meanwhile makes this answer an old one.
            next = rx.try_recv().ok();
            if next.is_none() {
                post(now);
                next = rx.recv().ok();
            }
        }
    });
    tx
}

const SUB_ENERGYSAVER: GUID = GUID::from_u128(0xde830923_a562_41af_a086_e3a2c6bad2da);
const ESBATTTHRESHOLD: GUID = GUID::from_u128(0xe69653ca_cf7f_4f05_aa73_cb833fa90ad4);
const NIGHT_LIGHT_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";

/// Toggle Windows Battery Saver natively via the active power scheme's Energy Saver DC threshold
/// (`100` to force on while on battery, `20` to turn back off). Returns `true` on success.
pub fn set_battery_saver(on: bool) -> bool {
    unsafe {
        let mut active: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut active).is_err() || active.is_null() {
            return false;
        }
        let scheme = *active;
        let _ = LocalFree(Some(HLOCAL(active as _)));
        let threshold = if on { 100u32 } else { 20u32 };
        let ok = PowerWriteDCValueIndex(None, &scheme, Some(&SUB_ENERGYSAVER), Some(&ESBATTTHRESHOLD), threshold) == ERROR_SUCCESS.0
            && PowerSetActiveScheme(None, Some(&scheme)) == ERROR_SUCCESS;
        if on {
            set_mode(Mode::Efficiency);
        } else if mode() == Some(Mode::Efficiency) {
            set_mode(Mode::Balanced);
        }
        ok
    }
}

/// Interpret Windows CloudStore `bluelightreductionstate` binary blob.
fn parse_night_light_blob(data: &[u8]) -> bool {
    data.len() >= 25 && data[18] == 0x15
}

/// Build an updated Windows CloudStore `bluelightreductionstate` binary blob with Night Light set to `on`.
fn toggle_night_light_blob(existing: Option<&[u8]>, on: bool) -> Vec<u8> {
    let bump = |buf: &mut [u8]| {
        for b in buf.iter_mut().take(15).skip(10) {
            if *b != 0xFF {
                *b = b.wrapping_add(1);
                break;
            }
        }
    };
    if let Some(raw) = existing {
        let currently_on = parse_night_light_blob(raw);
        if currently_on == on && raw.len() >= 41 {
            return raw.to_vec();
        }
        if on && raw.len() >= 41 && raw[18] == 0x13 {
            let mut out = Vec::with_capacity(raw.len() + 2);
            out.extend_from_slice(&raw[..23]);
            out[18] = 0x15;
            out.extend_from_slice(&[0x10, 0x00]);
            out.extend_from_slice(&raw[23..]);
            bump(&mut out);
            return out;
        }
        if !on && raw.len() >= 43 && raw[18] == 0x15 {
            let mut out = Vec::with_capacity(raw.len() - 2);
            out.extend_from_slice(&raw[..23]);
            out[18] = 0x13;
            out.extend_from_slice(&raw[25..]);
            bump(&mut out);
            return out;
        }
    }
    // Canonical Windows 10/11 CloudStore header when Night Light has never been enabled yet.
    if on {
        vec![
            0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x06, 0xA8, 0x9E, 0xB8, 0xCE, 0x06, 0x2A, 0x2B, 0x0E, 0x15, 0x43, 0x42, 0x01, 0x00, 0x10, 0x00, 0xD0, 0x0A, 0x02, 0xC6, 0x14, 0xB2,
            0xC0, 0xE7, 0xCB, 0x99, 0xD5, 0xDC, 0xEA, 0x01, 0x00, 0x00, 0x00, 0x00,
        ]
    } else {
        vec![
            0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x06, 0xA9, 0x9E, 0xB8, 0xCE, 0x06, 0x2A, 0x2B, 0x0E, 0x13, 0x43, 0x42, 0x01, 0x00, 0xD0, 0x0A, 0x02, 0xC6, 0x14, 0xB2, 0xC0, 0xE7,
            0xCB, 0x99, 0xD5, 0xDC, 0xEA, 0x01, 0x00, 0x00, 0x00, 0x00,
        ]
    }
}

/// Whether Windows Night Light is currently enabled.
pub fn night_light() -> bool {
    crate::util::reg_bytes(HKEY_CURRENT_USER, NIGHT_LIGHT_KEY, "Data").is_some_and(|b| parse_night_light_blob(&b))
}

/// Toggle Windows Night Light directly via the user's CloudStore `bluelightreductionstate` blob.
pub fn set_night_light(on: bool) -> bool {
    let existing = crate::util::reg_bytes(HKEY_CURRENT_USER, NIGHT_LIGHT_KEY, "Data");
    let next = toggle_night_light_blob(existing.as_deref(), on);
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(NIGHT_LIGHT_KEY),
            w!("Data"),
            REG_BINARY.0,
            Some(next.as_ptr() as *const _),
            next.len() as u32,
        ) == ERROR_SUCCESS
    }
}

/// Open Windows Power & Battery Settings.
pub fn open_power_settings() -> bool {
    crate::util::open("ms-settings:powersleep")
}

/// One screen whose brightness can be changed, 0–1.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub monitor: isize,
    pub level: f32,
}
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Refresh,
    Set(isize, f32),
}

const QUERY: u32 = 0x23_0498;
const SET: u32 = 0x23_049C;
fn ac_plugged() -> Option<bool> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).ok()? };
    match s.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
fn panel_level(b: [u8; 3], plugged: Option<bool>) -> f32 {
    let raw = match b[0] {
        1 => b[1],
        2 => b[2],
        _ => {
            if plugged == Some(false) {
                b[2]
            } else {
                b[1]
            }
        }
    };
    raw.min(100) as f32 / 100.0
}
/// The laptop's own panel.
fn panel(set: Option<f32>) -> Option<f32> {
    unsafe {
        let h = CreateFileW(w!(r"\\.\LCD"), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None).ok()?;
        let mut n = 0u32;
        let r = if let Some(v) = set {
            let v = v.clamp(0.0, 1.0);
            let p = (v * 100.0).round() as u8;
            let b = [3u8, p, p];
            DeviceIoControl(h, SET, Some(b.as_ptr() as _), 3, None, 0, Some(&mut n), None).ok().map(|_| v)
        } else {
            let mut b = [0u8; 3];
            DeviceIoControl(h, QUERY, None, 0, Some(b.as_mut_ptr() as _), 3, Some(&mut n), None).ok().filter(|_| n == 3).map(|_| panel_level(b, ac_plugged()))
        };
        let _ = CloseHandle(h);
        r
    }
}
/// A monitor on a cable, through DDC/CI. Each call takes tens of milliseconds.
fn external(m: isize, set: Option<f32>) -> Option<f32> {
    unsafe {
        let m = HMONITOR(m as _);
        let mut n = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n).ok()?;
        let mut v = vec![PHYSICAL_MONITOR::default(); n as usize];
        GetPhysicalMonitorsFromHMONITOR(m, &mut v).ok()?;
        let mut out = None;
        for p in &v {
            let h = p.hPhysicalMonitor;
            let (mut lo, mut now, mut hi) = (0, 0, 0);
            if GetMonitorBrightness(h, &mut lo, &mut now, &mut hi) != 0 && hi > lo {
                out = Some((now.saturating_sub(lo)) as f32 / (hi - lo) as f32);
                if let Some(x) = set {
                    SetMonitorBrightness(h, lo + ((hi - lo) as f32 * x).round() as u32);
                    out = set;
                }
            }
        }
        let _ = DestroyPhysicalMonitors(&v);
        out
    }
}

/// Is a screen wired into the computer itself, going by how Windows says it is connected?
fn built_in(t: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    [DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED].contains(&t)
}
/// The names (`\\.\DISPLAY1`) of the screens in use that are built in. `None` when Windows does not say.
fn built_in_names() -> Option<Vec<String>> {
    unsafe {
        let (mut np, mut nm) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).ok().ok()?;
        let (mut paths, mut modes) = (vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize], vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize]);
        QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).ok().ok()?;
        paths.truncate(np as usize);
        let mut out = vec![];
        for p in paths.iter().filter(|p| built_in(p.targetInfo.outputTechnology)) {
            let mut n = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            n.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            n.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            n.header.adapterId = p.sourceInfo.adapterId;
            n.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut n.header) == 0 {
                out.push(crate::util::text(&n.viewGdiDeviceName));
            }
        }
        Some(out)
    }
}
/// The monitor that is the laptop's own panel. It need not be the main one: with a big screen on the desk it seldom is.
fn own_panel(all: &[crate::util::Monitor], names: Option<&[String]>) -> Option<isize> {
    match names {
        Some(n) => all.iter().find(|m| n.contains(&m.name)).map(|m| m.id),
        None => all.iter().find(|m| m.primary || all.len() == 1).map(|m| m.id),
    }
}

/// Windows counts the brightness of ordinary content on an HDR screen in thousandths of 80 nits.
/// Its own slider has a hundred steps, from 80 to 480 nits.
const DIMMEST: u32 = 1000;
const STEP: u32 = 50;
fn level_of(white: u32) -> f32 {
    (white.saturating_sub(DIMMEST) as f32 / STEP as f32 / 100.0).min(1.0)
}
fn white_of(level: f32) -> u32 {
    DIMMEST + STEP * (level.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`, which tells HDR from a wide range of colours.
#[repr(C)]
struct ColorInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    encoding: u32,
    bits: u32,
    mode: u32,
}
#[repr(C)]
struct SetWhite {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    white: u32,
    last: u8,
}
const COLOR_INFO: i32 = 15;
const HDR: u32 = 2;
/// Not documented, though Twinkle Tray uses it too. So the answer is always checked.
const SET_WHITE: i32 = 0xFFFF_FFEE_u32 as i32;
static REFUSED: AtomicBool = AtomicBool::new(false);

fn header<T>(kind: i32, t: &DISPLAYCONFIG_PATH_TARGET_INFO) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(kind), size: size_of::<T>() as u32, adapterId: t.adapterId, id: t.id }
}
/// Whether a target shows HDR right now. Versions of Windows without the newer question only know "advanced colour".
fn shows_hdr(t: &DISPLAYCONFIG_PATH_TARGET_INFO) -> bool {
    unsafe {
        let mut c = ColorInfo { header: header::<ColorInfo>(COLOR_INFO, t), flags: 0, encoding: 0, bits: 0, mode: 0 };
        if DisplayConfigGetDeviceInfo(&mut c.header) == 0 {
            return c.mode == HDR;
        }
        let kind = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO.0;
        let mut c = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO { header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(kind, t), ..Default::default() };
        DisplayConfigGetDeviceInfo(&mut c.header) == 0 && c.Anonymous.value & 2 != 0
    }
}
/// The targets behind a screen on a cable that shows HDR; more than one when it is duplicated.
fn hdr_targets(m: isize) -> Vec<DISPLAYCONFIG_PATH_TARGET_INFO> {
    let Some(screen) = crate::util::monitors().into_iter().find(|s| s.id == m) else { return vec![] };
    unsafe {
        let (mut n, mut k) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut n, &mut k) != ERROR_SUCCESS {
            return vec![];
        }
        let (mut paths, mut modes) = (vec![DISPLAYCONFIG_PATH_INFO::default(); n as usize], vec![DISPLAYCONFIG_MODE_INFO::default(); k as usize]);
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut n, paths.as_mut_ptr(), &mut k, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return vec![];
        }
        paths.truncate(n as usize);
        let here = |p: &DISPLAYCONFIG_PATH_INFO| {
            let header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            };
            let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME { header, ..Default::default() };
            DisplayConfigGetDeviceInfo(&mut s.header) == 0 && crate::util::text(&s.viewGdiDeviceName) == screen.name
        };
        // The panel of a laptop keeps its own brightness, with HDR too.
        paths.iter().filter(|p| here(p)).map(|p| p.targetInfo).filter(|t| !built_in(t.outputTechnology) && shows_hdr(t)).collect()
    }
}
/// A screen that shows HDR. Some of them take a brightness over the cable and then do nothing with it, so
/// this is the one Windows has for ordinary content, as in Settings → Display → HDR.
fn hdr(m: isize, set: Option<f32>) -> Option<f32> {
    if REFUSED.load(Ordering::Relaxed) {
        return None;
    }
    let mut out = None;
    for t in hdr_targets(m) {
        unsafe {
            if let Some(v) = set {
                let s = SetWhite { header: header::<SetWhite>(SET_WHITE, &t), white: white_of(v), last: 1 };
                if DisplayConfigSetDeviceInfo(&s.header) != 0 {
                    REFUSED.store(true, Ordering::Relaxed);
                    return None;
                }
                out = set;
            } else {
                let kind = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL.0;
                let mut w = DISPLAYCONFIG_SDR_WHITE_LEVEL { header: header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(kind, &t), ..Default::default() };
                if DisplayConfigGetDeviceInfo(&mut w.header) == 0 {
                    out = Some(level_of(w.SDRWhiteLevel));
                }
            }
        }
    }
    out
}

/// The laptop panel is asked as such first; everything else only by way of its own cable, never by way of the panel.
fn level(m: isize, own: Option<isize>, set: Option<f32>) -> Option<f32> {
    (own == Some(m)).then(|| panel(set)).flatten().or_else(|| hdr(m, set)).or_else(|| external(m, set))
}

/// Lightweight brightness change delta reported by `watch_brightness` for automatic OSD popups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrightnessChange {
    pub monitor: isize,
    /// New brightness level in `0.0..=1.0`.
    pub level: f32,
}

static BRIGHTNESS_WATCH: AtomicBool = AtomicBool::new(false);
/// Suppresses `watch_brightness` self-echo for ~280 ms whenever Smooth itself writes brightness
/// (so dragging the slider never fights stale hardware readback).
static SELF_SET_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static SELF_SET_LEVEL_BITS: AtomicU32 = AtomicU32::new(u32::MAX);

/// Mark that Smooth just initiated a brightness write so `watch_brightness` ignores self-echo
/// during the hardware settle window.
fn mark_self_brightness_set(level: f32) {
    let now_ms = unsafe { GetTickCount64() };
    SELF_SET_LEVEL_BITS.store(level.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    SELF_SET_UNTIL_MS.store(now_ms.saturating_add(280), Ordering::Release);
}

fn self_echo_suppressed(read_level: f32) -> bool {
    let until = SELF_SET_UNTIL_MS.load(Ordering::Acquire);
    if until == 0 {
        return false;
    }
    let now_ms = unsafe { GetTickCount64() };
    if now_ms < until {
        return true;
    }
    // Just after the window expires, ignore a one-time echo matching the exact value we wrote.
    let prev_bits = SELF_SET_LEVEL_BITS.load(Ordering::Relaxed);
    if prev_bits != u32::MAX && (f32::from_bits(prev_bits) - read_level).abs() < 0.015 {
        SELF_SET_LEVEL_BITS.store(u32::MAX, Ordering::Relaxed);
        return true;
    }
    false
}

/// Non-blocking coalesced brightness setter for UI sliders: stores ONLY the latest `(monitor, level)`
/// in atomics and drains it on a single reusable background worker (never spawns a thread per pixel,
/// never blocks the UI thread, and suppresses watcher self-echo for 280 ms).
static COALESCED_MON: AtomicIsize = AtomicIsize::new(0);
static COALESCED_LVL: AtomicU32 = AtomicU32::new(u32::MAX);
static COALESCED_BUSY: AtomicBool = AtomicBool::new(false);

pub fn set_brightness(monitor: isize, value: f32) {
    let v = value.clamp(0.0, 1.0);
    mark_self_brightness_set(v);
    COALESCED_MON.store(monitor, Ordering::Relaxed);
    COALESCED_LVL.store(v.to_bits(), Ordering::Release);
    if COALESCED_BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    crate::util::thread("brightness-set", move || {
        // Cache built-in panel lookup once per drag burst instead of querying DisplayConfig per frame.
        let mine = own_panel(&crate::util::monitors(), built_in_names().as_deref());
        loop {
            let bits = COALESCED_LVL.swap(u32::MAX, Ordering::AcqRel);
            if bits == u32::MAX {
                COALESCED_BUSY.store(false, Ordering::Release);
                // Re-check once after clearing BUSY so a concurrent store is never missed.
                if COALESCED_LVL.load(Ordering::Acquire) != u32::MAX && !COALESCED_BUSY.swap(true, Ordering::AcqRel) {
                    continue;
                }
                break;
            }
            let m = COALESCED_MON.load(Ordering::Relaxed);
            let target = f32::from_bits(bits);
            let resolved_m = if m != 0 { m } else { mine.unwrap_or(0) };
            let _ = level(resolved_m, mine, Some(target));
        }
    });
}

/// Start a responsive, zero-bloat brightness delta watcher for the built-in laptop panel (`\\.\LCD`).
/// Reuses one kernel handle with zero handle/COM churn (`200 ms` cadence, ~0% CPU, self-echo
/// suppressed during slider drags); exits immediately on desktop PCs without an internal panel.
pub fn watch_brightness(post: Post<BrightnessChange>) {
    if BRIGHTNESS_WATCH.swap(true, Ordering::SeqCst) {
        return;
    }
    crate::util::thread("brightness-watch", move || {
        let open_lcd = || unsafe {
            CreateFileW(w!(r"\\.\LCD"), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None).ok()
        };
        let query_lcd = |h: HANDLE| -> Option<f32> {
            let mut b = [0u8; 3];
            let mut n = 0u32;
            unsafe { DeviceIoControl(h, QUERY, None, 0, Some(b.as_mut_ptr() as _), 3, Some(&mut n), None).ok().filter(|_| n == 3) }
                .map(|_| panel_level(b, ac_plugged()))
        };
        let Some(mut lcd) = open_lcd() else {
            // Desktop PC without an internal LCD panel: exit cleanly immediately (zero idle thread).
            BRIGHTNESS_WATCH.store(false, Ordering::SeqCst);
            return;
        };
        let Some(mut cur) = query_lcd(lcd) else {
            unsafe {
                let _ = CloseHandle(lcd);
            }
            BRIGHTNESS_WATCH.store(false, Ordering::SeqCst);
            return;
        };
        let mut last_mon = own_panel(&crate::util::monitors(), built_in_names().as_deref()).unwrap_or(0);
        while BRIGHTNESS_WATCH.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(200));
            if !BRIGHTNESS_WATCH.load(Ordering::Relaxed) {
                break;
            }
            let next = match query_lcd(lcd) {
                Some(v) => Some(v),
                None => {
                    unsafe {
                        let _ = CloseHandle(lcd);
                    }
                    if let Some(reopened) = open_lcd() {
                        lcd = reopened;
                        query_lcd(lcd)
                    } else {
                        break;
                    }
                }
            };
            if let Some(next) = next {
                if (next - cur).abs() >= 0.005 {
                    cur = next;
                    if self_echo_suppressed(next) {
                        continue;
                    }
                    if last_mon == 0 {
                        last_mon = own_panel(&crate::util::monitors(), built_in_names().as_deref()).unwrap_or(0);
                    }
                    post(BrightnessChange { monitor: last_mon, level: next });
                }
            }
        }
        unsafe {
            let _ = CloseHandle(lcd);
        }
        BRIGHTNESS_WATCH.store(false, Ordering::SeqCst);
    });
}

/// Stop the background brightness delta watcher if running.
pub fn stop_brightness_watch() {
    BRIGHTNESS_WATCH.store(false, Ordering::SeqCst);
}

/// Read the current brightness level (`0.0..=1.0`) of the laptop's built-in panel on demand.
pub fn panel_brightness() -> Option<f32> {
    panel(None)
}

pub fn brightness(post: Post<Vec<Screen>>) -> Sender<Cmd> {
    let (tx, rx) = channel::<Cmd>();
    crate::util::thread("brightness", move || {
        let mut screens: Vec<Screen> = vec![];
        let mut cached_mine: Option<isize> = None;
        let own = |all: &[crate::util::Monitor]| own_panel(all, built_in_names().as_deref());
        while let Ok(first) = rx.recv() {
            // A dragged slider sends many values; only the last one for each screen matters.
            let (mut look, mut set) = (false, vec![]);
            for c in std::iter::once(first).chain(rx.try_iter()) {
                match c {
                    Cmd::Refresh => look = true,
                    Cmd::Set(m, v) => {
                        set.retain(|s: &(isize, f32)| s.0 != m);
                        set.push((m, v.clamp(0.0, 1.0)));
                    }
                }
            }
            if !set.is_empty() {
                if cached_mine.is_none() {
                    cached_mine = own(&crate::util::monitors());
                }
                for (m, v) in set {
                    mark_self_brightness_set(v);
                    if level(m, cached_mine, Some(v)).is_some() {
                        if let Some(s) = screens.iter_mut().find(|s| s.monitor == m) {
                            s.level = v;
                        }
                    }
                }
            }
            if look {
                let all = crate::util::monitors();
                cached_mine = own(&all);
                screens = all.iter().filter_map(|m| level(m.id, cached_mine, None).map(|level| Screen { monitor: m.id, level })).collect();
                post(screens.clone());
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(id: isize, name: &str, primary: bool) -> crate::util::Monitor {
        crate::util::Monitor { id, name: name.into(), x: 0, y: 0, w: 1920, h: 1200, scale: 1.0, primary }
    }
    #[test]
    fn the_laptop_panel_need_not_be_the_main_screen() {
        let desk = [screen(1, "D2", true), screen(2, "D1", false)];
        assert_eq!(own_panel(&desk, Some(&["D1".to_string()])), Some(2));
        assert_eq!(own_panel(&desk, Some(&[])), None, "lid shut, or a desktop computer");
        assert_eq!(own_panel(&desk, None), Some(1));
        assert_eq!(own_panel(&desk[1..], None), Some(2));
    }
    #[test]
    fn brightness_of_an_hdr_screen_is_that_of_the_windows_slider() {
        assert_eq!((level_of(1000), level_of(3500), level_of(6000)), (0.0, 0.5, 1.0));
        assert_eq!((white_of(0.0), white_of(0.5), white_of(1.0)), (1000, 3500, 6000));
        assert_eq!((level_of(0), level_of(9000), white_of(-1.0), white_of(2.0)), (0.0, 1.0, 1000, 6000));
        for n in 0..=100 {
            assert_eq!(white_of(level_of(1000 + 50 * n)), 1000 + 50 * n);
        }
    }
    #[test]
    fn panel_brightness_follows_policy_and_power_source() {
        assert_eq!((panel_level([1, 30, 70], Some(true)), panel_level([1, 30, 70], Some(false)), panel_level([1, 30, 70], None)), (0.3, 0.3, 0.3));
        assert_eq!((panel_level([2, 30, 70], Some(true)), panel_level([2, 30, 70], Some(false)), panel_level([2, 30, 70], None)), (0.7, 0.7, 0.7));
        assert_eq!((panel_level([3, 30, 70], Some(true)), panel_level([3, 30, 70], Some(false)), panel_level([3, 30, 70], None)), (0.3, 0.7, 0.3));
        assert_eq!((panel_level([1, 150, 20], Some(false)), panel_level([2, 20, 255], Some(true))), (1.0, 1.0));
        assert_eq!((panel_level([3, 200, 120], Some(true)), panel_level([3, 200, 120], Some(false)), panel_level([3, 200, 120], None)), (1.0, 1.0, 1.0));
    }
    #[test]
    fn structures_have_the_size_windows_expects() {
        assert_eq!((size_of::<ColorInfo>(), size_of::<SetWhite>()), (36, 28));
    }
    #[test]
    fn night_light_blob_round_trips_cleanly() {
        let short_default = [0x43, 0x42, 0x01, 0x00, 0x0A, 0x02, 0x01, 0x00, 0x2A, 0x2A, 0x00, 0x00, 0x00];
        assert!(!parse_night_light_blob(&short_default));
        let on = toggle_night_light_blob(Some(&short_default), true);
        assert_eq!(on.len(), 43);
        assert!(parse_night_light_blob(&on));
        let off = toggle_night_light_blob(Some(&on), false);
        assert_eq!(off.len(), 41);
        assert!(!parse_night_light_blob(&off));
        let back_on = toggle_night_light_blob(Some(&off), true);
        assert_eq!(back_on.len(), 43);
        assert!(parse_night_light_blob(&back_on));
    }
    #[test]
    fn self_echo_suppresses_recent_slider_writes() {
        mark_self_brightness_set(0.65);
        assert!(self_echo_suppressed(0.65));
        assert!(self_echo_suppressed(0.50));
        // Clear window so future calls aren't suppressed.
        SELF_SET_UNTIL_MS.store(0, Ordering::Release);
        SELF_SET_LEVEL_BITS.store(u32::MAX, Ordering::Relaxed);
        assert!(!self_echo_suppressed(0.65));
    }
}
