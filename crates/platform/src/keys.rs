//! The keys the shell answers instead of Windows. The hook has a thread to itself: whatever the
//! rest of the program does, typing stays immediate.
use crate::Post;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::OnceLock;
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// The Windows key on its own.
    Win,
    /// Win+1…9, counted from 0; with Shift: a new window.
    App(usize, bool),
    /// Win+Alt+1…9, counted from 0: launch and tile a saved Space.
    Space(usize),
    Quick,
    /// Win+N: the notifications in the home panel.
    Notifications,
    /// Ctrl+Shift+Esc: Lumo's built-in native Task Manager.
    TaskManager,
    Tray,
    Search,
    /// Win+V: what was copied.
    Clips,
    /// Ctrl+Win+V: the volume of each app, and where the sound goes.
    Sound,
    /// Win+Shift+S: native Lumo screenshot & annotation capture overlay.
    Capture,
    /// Win+Shift+R: native Lumo hardware screen recording overlay.
    CaptureRecord,
    /// Alt+Tab pressed; true goes backwards.
    Switch(bool),
    /// Alt released: go to the chosen window.
    SwitchDone,
    /// A key pressed while the switcher is open.
    SwitchKey(u16),
    VolumeUp,
    VolumeDown,
    Mute,
    /// A shortcut that belongs to Windows, but Windows did not get to see it. With Shift?
    Native(u16, bool),
    /// User-configurable 2-key or 3-key global shortcut (`action_id` from `set_custom_bindings`).
    Custom(u8),
    /// Shortcut capture result emitted while `CAPTURING` is `true` (`(mod_mask, vk)`).
    Captured(u8, u16),
}

/// Modifier bitmask used by customizable 2-key / 3-key shortcuts (`MOD_CTRL`, `MOD_ALT`, `MOD_SHIFT`, `MOD_WIN`).
pub const MOD_CTRL: u8 = 1;
pub const MOD_ALT: u8 = 2;
pub const MOD_SHIFT: u8 = 4;
pub const MOD_WIN: u8 = 8;

/// Built-in custom action IDs (callers may use these or any `u8` ID with `set_custom_bindings`).
pub mod custom_action {
    pub const MUTE_MIC: u8 = 1;
    pub const DEAFEN: u8 = 2;
    pub const MUTE_SYSTEM: u8 = 3;
    pub const VOICE_TOGGLE: u8 = 4;
    pub const VOICE_NEXT_PRESET: u8 = 5;
    pub const OPEN_VOICE: u8 = 6;
    pub const OPEN_VAULT: u8 = 7;
    pub const OPEN_SHELF: u8 = 8;
}

/// Handle standalone Win while leaving Win combinations to Windows.
pub static WIN_ONLY: AtomicBool = AtomicBool::new(false);
pub static WIN: AtomicBool = AtomicBool::new(false);
pub static ALT_TAB: AtomicBool = AtomicBool::new(false);
pub static VOLUME: AtomicBool = AtomicBool::new(false);
pub static CLIPS: AtomicBool = AtomicBool::new(false);
pub static NOTES: AtomicBool = AtomicBool::new(false);
/// Replace `Win+Shift+S` with Lumo's native capture overlay.
pub static CAPTURE_SHOT: AtomicBool = AtomicBool::new(false);
/// Bind `Win+Shift+R` to Lumo's native screen recording overlay.
pub static CAPTURE_RECORD: AtomicBool = AtomicBool::new(false);
/// Set by the shell while the window switcher is open.
pub static SWITCHING: AtomicBool = AtomicBool::new(false);
/// Set by the shell while a user is recording a new shortcut in Settings -> Shortcuts.
/// Captures the next 2-key/3-key chord cleanly into `Key::Captured(mod_mask, vk)` without firing actions.
pub static CAPTURING: AtomicBool = AtomicBool::new(false);
/// Set by the shell while a fullscreen game is active so the hook avoids injecting `SendInput`
/// `0xE8` probe packets on bare `VK_LWIN` down (preventing DXGI/Vulkan exclusive-fullscreen glitches).
pub static IN_GAME: AtomicBool = AtomicBool::new(false);

/// Lock-free atomic table of up to 16 customizable global shortcuts.
/// Each slot packs: `0` when empty, or `1 | ((action_id as u32) << 1) | ((mod_mask as u32) << 9) | ((vk as u32) << 16)`.
const MAX_CUSTOM_BINDINGS: usize = 16;
static CUSTOM_SLOTS: [AtomicU32; MAX_CUSTOM_BINDINGS] = [
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
    AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0),
];
static CUSTOM_COUNT: AtomicU32 = AtomicU32::new(0);

fn pack_binding(action_id: u8, mod_mask: u8, vk: u16) -> u32 {
    if mod_mask == 0 || vk == 0 {
        return 0;
    }
    1 | (u32::from(action_id) << 1) | (u32::from(mod_mask & 0x0f) << 9) | (u32::from(vk) << 16)
}

fn unpack_binding(word: u32) -> Option<(u8, u8, u16)> {
    if word & 1 == 0 {
        return None;
    }
    let action_id = ((word >> 1) & 0xff) as u8;
    let mod_mask = ((word >> 9) & 0x0f) as u8;
    let vk = (word >> 16) as u16;
    (mod_mask != 0 && vk != 0).then_some((action_id, mod_mask, vk))
}

/// Atomically update the active customizable global shortcut table (`(action_id, mod_mask, vk)`).
/// Takes effect instantaneously on the `WH_KEYBOARD_LL` hook thread with zero locks or allocations.
pub fn set_custom_bindings(bindings: &[(u8, u8, u16)]) {
    let mut active = 0u32;
    for (slot, slot_atom) in CUSTOM_SLOTS.iter().enumerate() {
        let word = bindings
            .get(slot)
            .map_or(0, |&(action_id, mod_mask, vk)| pack_binding(action_id, mod_mask, vk));
        if word != 0 {
            active += 1;
        }
        slot_atom.store(word, Relaxed);
    }
    CUSTOM_COUNT.store(active, Relaxed);
}

/// True when at least one custom global shortcut is registered.
pub fn has_custom_bindings() -> bool {
    CUSTOM_COUNT.load(Relaxed) > 0
}

fn load_custom_bindings() -> [(u8, u8, u16); MAX_CUSTOM_BINDINGS] {
    let mut out = [(0u8, 0u8, 0u16); MAX_CUSTOM_BINDINGS];
    for (i, slot) in CUSTOM_SLOTS.iter().enumerate() {
        if let Some(b) = unpack_binding(slot.load(Relaxed)) {
            out[i] = b;
        }
    }
    out
}

fn is_modifier_vk(vk: u16) -> bool {
    matches!(
        VIRTUAL_KEY(vk),
        VK_LWIN | VK_RWIN | VK_LMENU | VK_RMENU | VK_MENU | VK_LSHIFT | VK_RSHIFT | VK_SHIFT | VK_LCONTROL | VK_RCONTROL | VK_CONTROL
    )
}

/// Human-readable label for a `(mod_mask, vk)` shortcut (e.g. `"Ctrl+F9"`, `"Alt+M"`).
pub fn format_shortcut(mod_mask: u8, vk: u16) -> String {
    if mod_mask == 0 || vk == 0 {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if mod_mask & MOD_CTRL != 0 {
        parts.push("Ctrl".into());
    }
    if mod_mask & MOD_ALT != 0 {
        parts.push("Alt".into());
    }
    if mod_mask & MOD_SHIFT != 0 {
        parts.push("Shift".into());
    }
    if mod_mask & MOD_WIN != 0 {
        parts.push("Win".into());
    }
    let key_name = match vk {
        0x30..=0x39 => ((vk as u8) as char).to_string(),
        0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x20 => "Space".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x1B => "Esc".into(),
        0x08 => "Backspace".into(),
        0x2E => "Del".into(),
        0x2D => "Ins".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PgUp".into(),
        0x22 => "PgDn".into(),
        0x26 => "Up".into(),
        0x28 => "Down".into(),
        0x25 => "Left".into(),
        0x27 => "Right".into(),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        other => format!("Key{other:02X}"),
    };
    parts.push(key_name);
    parts.join("+")
}
static THREAD: AtomicU32 = AtomicU32::new(0);
/// When keys for a screenshot were pressed last, in milliseconds since the start of Windows; 0 for never.
static SNIP: AtomicU64 = AtomicU64::new(0);

/// Seconds since keys for a screenshot were pressed: Print Screen, Win+Shift+S, or Smooth's Screenshot button.
pub fn since_snip() -> Option<u64> {
    let t = SNIP.load(Relaxed);
    (t != 0).then(|| unsafe { GetTickCount64() }.saturating_sub(t) / 1000)
}

/// Record that a screenshot capture was just initiated (e.g. via Quick Settings button or ScreenSketch).
pub fn mark_snip() {
    SNIP.store(unsafe { GetTickCount64() }, Relaxed);
}

/// What to do with one key event. No system calls, so it can be tested.
#[derive(Debug)]
struct Machine {
    win: bool,
    /// By a finger, not by a program.
    by_hand: bool,
    /// Windows itself has seen a Win key held during this press.
    win_async: bool,
    /// Hardware timestamp when `win` became true.
    win_at: u32,
    /// Something else was pressed while Win was down, and Windows saw it.
    used: bool,
    /// Something was pressed and we kept it, so Windows thinks Win was pressed alone.
    kept: bool,
    /// Ctrl, Alt or Shift was held too, as at the beginning of a shortcut. Then letting go of Win does not mean Start.
    with: bool,
    alt: bool,
    shift: bool,
    alt_kept: bool,
    /// Windows does not know that Win is down, see `On::deaf`.
    hidden: bool,
    down: [bool; 256],
    /// Keys whose press never got to Windows.
    eaten: [bool; 256],
}
impl Default for Machine {
    fn default() -> Self {
        Self {
            win: false,
            by_hand: false,
            win_async: false,
            win_at: 0,
            used: false,
            kept: false,
            with: false,
            alt: false,
            shift: false,
            alt_kept: false,
            hidden: false,
            down: [false; 256],
            eaten: [false; 256],
        }
    }
}
#[derive(Debug, PartialEq, Default)]
struct Verdict {
    swallow: bool,
    /// Slip a meaningless key in, so that releasing Win or Alt does not count as pressing it alone.
    mask: bool,
    key: Option<Key>,
}
struct On {
    win_only: bool,
    win: bool,
    alt_tab: bool,
    volume: bool,
    clips: bool,
    notes: bool,
    capture_shot: bool,
    capture_record: bool,
    switching: bool,
    capturing: bool,
    custom: [(u8, u8, u16); MAX_CUSTOM_BINDINGS],
    /// Windows refuses the keys we would slip in. Some games see to that, even while they are minimised. Then the only
    /// way to keep its Start menu closed is not to tell it about Win at all.
    deaf: bool,
}

/// The modifiers as Windows sees them.
#[derive(Clone, Copy)]
struct Held {
    win: bool,
    alt: bool,
    shift: bool,
    ctrl: bool,
}

impl Machine {
    /// Some releases never arrive: after Win+L they go to the lock screen, and a program
    /// running as administrator keeps its keys to itself. Without this the letters typed next
    /// would be taken for shortcuts.
    fn agree(&mut self, vk: u16, h: Held, now: u32) {
        let win = matches!(VIRTUAL_KEY(vk), VK_LWIN | VK_RWIN);
        if matches!(VIRTUAL_KEY(vk), VK_LMENU | VK_RMENU | VK_MENU | VK_LSHIFT | VK_RSHIFT | VK_SHIFT | VK_LCONTROL | VK_RCONTROL) {
            // These change with this very event.
            return;
        }
        if self.win && !win && self.hidden {
            // Windows is no help here. Long after the last key it was let go of where we could not see it.
            if now.wrapping_sub(self.win_at) >= 5000 {
                (self.win, self.used, self.hidden) = (false, true, false);
                self.down[VK_LWIN.0 as usize] = false;
                self.down[VK_RWIN.0 as usize] = false;
            }
        } else if self.win && !win {
            if h.win {
                self.win_async = true;
            } else if self.win_async || self.used || now.wrapping_sub(self.win_at) >= 2000 {
                self.used = true;
                self.win = false;
                self.win_async = false;
                self.down[VK_LWIN.0 as usize] = false;
                self.down[VK_RWIN.0 as usize] = false;
            }
        }
        self.alt &= h.alt;
        self.shift &= h.shift;
        if !h.ctrl {
            self.down[VK_LCONTROL.0 as usize] = false;
            self.down[VK_RCONTROL.0 as usize] = false;
        }
    }
    /// A release has to go where the press went. If Windows saw one and not the other, the key
    /// would stay down for every program.
    fn step(&mut self, vk: u16, down: bool, on: &On, now: u32, injected: bool) -> Verdict {
        let i = vk as usize & 255;
        if matches!(VIRTUAL_KEY(vk), VK_LWIN | VK_RWIN) {
            // Whoever keeps Win back for a moment sends it again while the finger is still on it. Without a finger on it,
            // it is a press like any other: from a remote desktop, or the button of a mouse.
            if injected && (self.win && self.by_hand || !down && !self.down[i]) {
                return Verdict::default();
            }
            if down && !self.win {
                self.by_hand = !injected;
            }
        }
        let was = std::mem::replace(&mut self.down[i], down);
        let mut out = self.decide(vk, down, was, on, now);
        if !down {
            out.swallow = std::mem::take(&mut self.eaten[i]);
        } else if !out.swallow {
            self.eaten[i] = false;
        } else if !was {
            self.eaten[i] = true;
        }
        out
    }
    fn decide(&mut self, vk: u16, down: bool, was: bool, on: &On, now: u32) -> Verdict {
        let v = VIRTUAL_KEY(vk);
        let mut out = Verdict::default();
        match v {
            VK_LWIN | VK_RWIN => {
                if down {
                    if !was && !self.win {
                        let with = self.alt || self.shift || self.down[VK_LCONTROL.0 as usize] || self.down[VK_RCONTROL.0 as usize];
                        (self.win, self.win_async, self.used, self.with, self.kept, self.win_at) = (true, false, false, with, false, now);
                        self.hidden = on.deaf && (on.win || on.win_only);
                    }
                    if self.hidden {
                        self.win_at = now;
                        out.swallow = true;
                    }
                } else if !self.down[VK_LWIN.0 as usize] && !self.down[VK_RWIN.0 as usize] {
                    self.win_async = false;
                    let active = std::mem::replace(&mut self.win, false);
                    if active && (!self.used || self.kept) && (on.win || on.win_only || self.kept) {
                        // Again, for those who hold Win back and give it to Windows only after the other key.
                        out.mask = true;
                        if !self.kept && !self.with && !self.used {
                            out.key = Some(Key::Win);
                        }
                    }
                }
                return out;
            }
            VK_LMENU | VK_RMENU | VK_MENU => {
                if !down {
                    if on.switching {
                        out.key = Some(Key::SwitchDone);
                    }
                    out.mask = std::mem::take(&mut self.alt_kept);
                }
                self.alt = down;
                if self.win {
                    self.used = true;
                }
                return out;
            }
            VK_LSHIFT | VK_RSHIFT | VK_SHIFT => {
                self.shift = down;
                self.with |= self.win && down;
                return out;
            }
            VK_LCONTROL | VK_RCONTROL | VK_CONTROL => {
                self.used |= self.win && down;
                return out;
            }
            _ => {}
        }
        // Build active modifier bitmask once for Shortcut Capture and customizable 2/3-key shortcuts.
        let ctrl = self.down[VK_LCONTROL.0 as usize] || self.down[VK_RCONTROL.0 as usize];
        let mod_mask = (if ctrl { MOD_CTRL } else { 0 })
            | (if self.alt { MOD_ALT } else { 0 })
            | (if self.shift { MOD_SHIFT } else { 0 })
            | (if self.win { MOD_WIN } else { 0 });

        // Shortcut Capture Mode: capture any 2-key / 3-key chord cleanly without firing actions.
        if on.capturing && !is_modifier_vk(vk) {
            if v == VK_ESCAPE && mod_mask == 0 {
                return Verdict { swallow: true, mask: false, key: (down && !was).then_some(Key::Captured(0, 0)) };
            }
            if mod_mask != 0 {
                if self.win {
                    self.kept = true;
                }
                if self.alt {
                    self.alt_kept = true;
                }
                return Verdict {
                    swallow: true,
                    mask: (self.win || self.alt) && down && !was,
                    key: (down && !was).then_some(Key::Captured(mod_mask, vk)),
                };
            }
        }

        // User-configurable 2-key / 3-key global shortcuts (lock-free table, works in games too!).
        if mod_mask != 0 && !is_modifier_vk(vk) && !on.switching {
            for &(action_id, want_mod, want_vk) in &on.custom {
                if want_mod != 0 && want_vk == vk && want_mod == mod_mask {
                    if self.win {
                        self.kept = true;
                    }
                    if self.alt {
                        self.alt_kept = true;
                    }
                    return Verdict {
                        swallow: true,
                        mask: (self.win || self.alt) && down && !was,
                        key: (down && !was).then_some(Key::Custom(action_id)),
                    };
                }
            }
        }

        // Bare PrintScreen (`VK_SNAPSHOT`, 0x2C) launches/toggles Lumo's native capture overlay when enabled,
        // and ALWAYS closes an open capture overlay even if `replace_win_shift_s` is disabled.
        if v == VK_SNAPSHOT && mod_mask == 0 && !on.switching {
            if crate::capture::is_capture_open() {
                if down && !was {
                    let _ = crate::capture::close_capture_overlay();
                }
                return Verdict { swallow: true, mask: false, key: None };
            }
            if on.capture_shot {
                return Verdict { swallow: true, mask: false, key: (down && !was).then_some(Key::Capture) };
            }
        }
        // Pressing F11 (which shares PrintScreen on many laptops) while the capture overlay is open
        // smoothly closes the overlay even if another window took focus!
        if v == VK_F11 && mod_mask == 0 && crate::capture::is_capture_open() {
            if down && !was {
                let _ = crate::capture::close_capture_overlay();
            }
            return Verdict { swallow: true, mask: false, key: None };
        }

        if on.volume && !self.win {
            let k = match v {
                VK_VOLUME_UP => Some(Key::VolumeUp),
                VK_VOLUME_DOWN => Some(Key::VolumeDown),
                VK_VOLUME_MUTE => Some(Key::Mute),
                _ => None,
            };
            if let Some(k) = k {
                return Verdict { swallow: true, mask: false, key: (down && !(was && k == Key::Mute)).then_some(k) };
            }
        }
        if v == VK_TAB && self.alt && !self.win && on.alt_tab {
            self.alt_kept = true;
            return Verdict { swallow: true, mask: false, key: down.then_some(Key::Switch(self.shift)) };
        }
        // Ctrl+Esc opens Start; Ctrl+Shift+Esc opens Lumo's built-in native Task Manager.
        if on.win && v == VK_ESCAPE && !self.win && !self.alt && (self.down[VK_LCONTROL.0 as usize] || self.down[VK_RCONTROL.0 as usize]) {
            let k = if self.shift { Key::TaskManager } else { Key::Win };
            return Verdict { swallow: true, mask: false, key: (down && !was).then_some(k) };
        }
        if on.switching && self.alt {
            self.alt_kept = true;
            return Verdict { swallow: true, mask: false, key: down.then_some(Key::SwitchKey(vk)) };
        }
        if self.win {
            let ctrl = self.down[VK_LCONTROL.0 as usize] || self.down[VK_RCONTROL.0 as usize];
            if self.alt && !ctrl && !self.shift && (0x31..=0x39).contains(&vk) && on.win {
                self.kept = true;
                self.alt_kept = true;
                return Verdict { swallow: true, mask: down && !was, key: (down && !was).then_some(Key::Space(vk as usize - 0x31)) };
            }
            if !self.alt && ctrl && !self.shift && vk == 0x56 && on.win {
                self.kept = true;
                return Verdict { swallow: true, mask: down && !was, key: (down && !was).then_some(Key::Sound) };
            }
            if !self.alt && !ctrl {
                let k = match vk {
                    0x53 if self.shift && on.capture_shot => Some(Key::Capture),
                    0x52 if self.shift && on.capture_record => Some(Key::CaptureRecord),
                    0x56 if on.clips && !self.shift => Some(Key::Clips),
                    _ if !on.win => None,
                    0x31..=0x39 => Some(Key::App(vk as usize - 0x31, self.shift)),
                    0x41 if !self.shift => Some(Key::Quick),
                    0x42 if !self.shift => Some(Key::Tray),
                    0x4E if on.notes && !self.shift => Some(Key::Notifications),
                    // Win+Shift+S stays with Windows when capture_shot is off.
                    0x53 | 0x51 if !self.shift => Some(Key::Search),
                    _ => None,
                };
                if let Some(k) = k {
                    self.kept = true;
                    // At once: under load the release of Win may get to Windows without us.
                    return Verdict { swallow: true, mask: down && !was, key: (down && !was).then_some(k) };
                }
            }
            if down {
                self.used = true;
            }
            if self.hidden {
                self.win_at = now;
                let alone = !self.alt && !self.down[VK_LCONTROL.0 as usize] && !self.down[VK_RCONTROL.0 as usize];
                if alone && native(v, self.shift) {
                    return Verdict { swallow: true, mask: false, key: (down && !was).then_some(Key::Native(vk, self.shift)) };
                }
            }
        }
        out
    }
}

/// The shortcuts of Windows that the shell can carry out by itself.
fn native(v: VIRTUAL_KEY, shift: bool) -> bool {
    if shift {
        v == VK_S
    } else {
        matches!(v, VK_D | VK_E | VK_G | VK_I | VK_L | VK_M | VK_P | VK_R | VK_UP | VK_DOWN)
    }
}

thread_local! {
    static STATE: RefCell<(Machine, Option<Post<Key>>)> = RefCell::new((Machine::default(), None));
}

const OURS: usize = 0x534d_4f4f;

/// False if Windows did not take it.
fn mask_key() -> bool {
    const NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
    unsafe { SendInput(&[press(NOTHING, false), press(NOTHING, true)], size_of::<INPUT>() as i32) == 2 }
}

/// Mandatory integrity RID of an open process token (`Medium = 0x2000`, `High = 0x3000`, `System = 0x4000`).
fn token_integrity_rid(token: HANDLE) -> Option<u32> {
    let mut buf = [0u8; 256];
    let mut len = 0u32;
    unsafe {
        if GetTokenInformation(token, TokenIntegrityLevel, Some(buf.as_mut_ptr() as *mut _), buf.len() as u32, &mut len).is_err() {
            return None;
        }
        let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let sid = label.Label.Sid;
        if sid.is_invalid() {
            return None;
        }
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(sid, u32::from(count - 1)))
    }
}

fn self_integrity_rid() -> u32 {
    static SELF_RID: OnceLock<u32> = OnceLock::new();
    *SELF_RID.get_or_init(|| unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_ok() {
            let rid = token_integrity_rid(tok).unwrap_or(0x2000);
            let _ = CloseHandle(tok);
            rid
        } else {
            0x2000
        }
    })
}

/// True when `pid` runs at a higher integrity level than Lumo (or blocks limited/token query via
/// UIPI / anti-cheat protection). Against such a foreground window, Windows silently drops
/// `SendInput` even while returning `2`, so `mask_key()` alone cannot prevent Windows' native
/// Start menu from opening unless we swallow `VK_LWIN`/`VK_RWIN` (`deaf = true`).
fn process_higher_integrity(pid: u32) -> bool {
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return false;
    }
    let my_rid = self_integrity_rid();
    unsafe {
        let proc_h = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => h,
            Err(e) => return e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        };
        let mut tok = HANDLE::default();
        let elevated = match OpenProcessToken(proc_h, TOKEN_QUERY, &mut tok) {
            Ok(()) => {
                let rid = token_integrity_rid(tok);
                let _ = CloseHandle(tok);
                rid.is_some_and(|r| r > my_rid)
            }
            Err(e) => e.code() == ERROR_ACCESS_DENIED.to_hresult(),
        };
        let _ = CloseHandle(proc_h);
        elevated
    }
}

fn foreground_elevated() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        process_higher_integrity(pid)
    }
}

fn press(v: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: v, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, dwExtraInfo: OURS, ..Default::default() } } }
}
/// Press Ctrl+V for the user.
pub fn paste() {
    unsafe {
        SendInput(&[press(VK_CONTROL, false), press(VK_V, false), press(VK_V, true), press(VK_CONTROL, true)], size_of::<INPUT>() as i32);
    }
}
/// Is something held down that would turn Ctrl+V into something else, or Enter, which would repeat?
pub fn busy() -> bool {
    [VK_LWIN, VK_RWIN, VK_SHIFT, VK_CONTROL, VK_MENU, VK_RETURN, VK_V].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
}

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
            if k.dwExtraInfo != OURS {
                let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                let injected = k.flags.contains(LLKHF_INJECTED);
                let win_only = WIN_ONLY.load(Relaxed);
                let win = WIN.load(Relaxed);
                let in_game = IN_GAME.load(Relaxed);
                let is_win_vk = matches!(VIRTUAL_KEY(k.vkCode as u16), VK_LWIN | VK_RWIN);
                let on = On {
                    win_only,
                    win,
                    alt_tab: ALT_TAB.load(Relaxed),
                    volume: VOLUME.load(Relaxed),
                    clips: CLIPS.load(Relaxed),
                    notes: NOTES.load(Relaxed),
                    capture_shot: CAPTURE_SHOT.load(Relaxed),
                    capture_record: CAPTURE_RECORD.load(Relaxed),
                    switching: SWITCHING.load(Relaxed),
                    capturing: CAPTURING.load(Relaxed),
                    custom: if CUSTOM_COUNT.load(Relaxed) > 0 { load_custom_bindings() } else { [(0, 0, 0); MAX_CUSTOM_BINDINGS] },
                    // While a fullscreen game is active, avoid calling `mask_key()` (`SendInput`) on
                    // `VK_LWIN` down (which can disrupt exclusive-fullscreen DXGI/Vulkan games or
                    // anti-cheat); treat elevated/game foreground windows as `deaf = true` so we
                    // swallow bare `VK_LWIN` cleanly without injecting synthetic input!
                    deaf: (win || win_only) && down && is_win_vk && (in_game || foreground_elevated() || !mask_key()),
                };
                let v = STATE.with_borrow_mut(|(m, post)| {
                    let held = |v: VIRTUAL_KEY| GetAsyncKeyState(v.0 as i32) < 0;
                    let v = VIRTUAL_KEY(k.vkCode as u16);
                    if v == VK_SNAPSHOT || down && v == VK_S && held(VK_SHIFT) && (held(VK_LWIN) || held(VK_RWIN)) {
                        SNIP.store(GetTickCount64(), Relaxed);
                    }
                    m.agree(k.vkCode as u16, Held { win: held(VK_LWIN) || held(VK_RWIN), alt: held(VK_MENU), shift: held(VK_SHIFT), ctrl: held(VK_CONTROL) }, k.time);
                    if on.switching && !m.alt && !held(VK_MENU) {
                        // Alt was released where we could not see it.
                        SWITCHING.store(false, Relaxed);
                        if let Some(p) = post.as_ref() {
                            p(Key::SwitchDone);
                        }
                    }
                    let v = m.step(k.vkCode as u16, down, &on, k.time, injected);
                    if v.key == Some(Key::Native(VK_S.0, true)) {
                        SNIP.store(GetTickCount64(), Relaxed);
                    }
                    if let (Some(key), Some(p)) = (v.key, post.as_ref()) {
                        // Before the shell gets to it, so the next key already goes to the switcher.
                        if matches!(key, Key::Switch(_)) {
                            SWITCHING.store(true, Relaxed);
                        }
                        p(key);
                    }
                    v
                });
                if v.mask {
                    mask_key();
                }
                if v.swallow {
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// Install the hook. Does nothing if it is already there.
pub fn start(post: Post<Key>) {
    if THREAD.load(Relaxed) != 0 {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    crate::util::thread("keys", move || unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        STATE.set((Machine::default(), Some(post)));
        let h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0);
        THREAD.store(GetCurrentThreadId(), Relaxed);
        let _ = tx.send(());
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {}
        if let Ok(h) = h {
            let _ = UnhookWindowsHookEx(h);
        }
        THREAD.store(0, Relaxed);
    });
    let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
}
/// Remove the hook entirely.
pub fn stop() {
    let t = THREAD.load(Relaxed);
    if t != 0 {
        unsafe {
            let _ = PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        for _ in 0..50 {
            if THREAD.load(Relaxed) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        SWITCHING.store(false, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const EMPTY_CUSTOM: [(u8, u8, u16); MAX_CUSTOM_BINDINGS] = [(0, 0, 0); MAX_CUSTOM_BINDINGS];
    const ALL: On = On {
        win_only: false,
        win: true,
        alt_tab: true,
        volume: true,
        clips: true,
        notes: true,
        capture_shot: false,
        capture_record: false,
        switching: false,
        capturing: false,
        custom: EMPTY_CUSTOM,
        deaf: false,
    };
    fn run(m: &mut Machine, on: &On, keys: &[(u16, bool)]) -> Vec<Verdict> {
        keys.iter().map(|k| m.step(k.0, k.1, on, 0, false)).collect()
    }
    const LWIN: u16 = VK_LWIN.0;
    const ALT: u16 = VK_LMENU.0;
    const TAB: u16 = VK_TAB.0;

    #[test]
    fn win_alone_opens_start_and_hides_it_from_windows() {
        let v = run(&mut Machine::default(), &ALL, &[(LWIN, true), (LWIN, true), (LWIN, false)]);
        assert_eq!(v[2], Verdict { swallow: false, mask: true, key: Some(Key::Win) });
        assert!(v.iter().all(|v| !v.swallow));
    }
    #[test]
    fn windows_shortcuts_stay_with_windows() {
        // Win+E, Win+Shift+S
        for keys in [&[(LWIN, true), (0x45, true), (0x45, false), (LWIN, false)][..], &[(LWIN, true), (VK_LSHIFT.0, true), (0x53, true), (0x53, false), (VK_LSHIFT.0, false), (LWIN, false)]] {
            assert!(run(&mut Machine::default(), &ALL, keys).iter().all(|v| *v == Verdict::default()));
        }
    }
    #[test]
    fn game_mode_keeps_win_combinations_native() {
        let on = On { win_only: true, win: false, alt_tab: false, volume: false, clips: false, notes: false, capture_shot: false, capture_record: false, switching: false, capturing: false, custom: EMPTY_CUSTOM, deaf: false };
        for win in [LWIN, VK_RWIN.0] {
            let press = [(win, true), (win, false)];
            assert_eq!(run(&mut Machine::default(), &on, &press)[1], Verdict { swallow: false, mask: true, key: Some(Key::Win) });
            for key in [VK_A.0, VK_S.0, VK_V.0, VK_E.0, VK_1.0] {
                let chord = [(win, true), (key, true), (key, false), (win, false)];
                assert!(run(&mut Machine::default(), &on, &chord).iter().all(|v| *v == Verdict::default()));
            }
        }
        let keys = [(ALT, true), (TAB, true), (TAB, false), (ALT, false), (VK_VOLUME_UP.0, true), (VK_VOLUME_UP.0, false)];
        assert!(run(&mut Machine::default(), &on, &keys).iter().all(|v| *v == Verdict::default()));
    }
    #[test]
    fn when_windows_takes_no_keys_from_us() {
        for on in [On { deaf: true, ..ALL }, On { deaf: true, win_only: true, win: false, clips: false, notes: false, ..ALL }] {
            // On its own: Windows hears nothing of it, so it cannot open its Start either.
            let v = run(&mut Machine::default(), &on, &[(LWIN, true), (LWIN, true), (LWIN, false)]);
            assert!(v.iter().all(|v| v.swallow));
            assert_eq!((v[0].key, v[1].key, v[2].key), (None, None, Some(Key::Win)));
            // What Windows would do with it is left to the shell, and what nobody can do goes to the game.
            let v = run(&mut Machine::default(), &on, &[(LWIN, true), (VK_E.0, true), (VK_E.0, false), (VK_W.0, true), (VK_W.0, false), (LWIN, false), (VK_E.0, true)]);
            assert_eq!((v[1].key, v[1].swallow, v[2].swallow), (Some(Key::Native(VK_E.0, false)), true, true));
            assert!(v[3..5].iter().all(|v| *v == Verdict::default()));
            assert_eq!((v[5].swallow, v[5].key), (true, None), "Start must not open afterwards");
            assert_eq!(v[6], Verdict::default());
        }
        let v = run(&mut Machine::default(), &On { deaf: true, ..ALL }, &[(LWIN, true), (0x33, true), (0x33, false), (LWIN, false)]);
        assert_eq!((v[1].key, v[3].key), (Some(Key::App(2, false)), None));
        // Win left to Windows stays with Windows, whatever becomes of our keys.
        let v = run(&mut Machine::default(), &On { deaf: true, win: false, ..ALL }, &[(LWIN, true), (LWIN, false)]);
        assert!(v.iter().all(|v| !v.swallow && v.key.is_none()));
        // Several while it is held, although Windows says that it is not.
        let mut m = Machine::default();
        let on = On { deaf: true, ..ALL };
        let none = Held { win: false, alt: false, shift: false, ctrl: false };
        let mut at = |vk: u16, down: bool, now: u32| {
            m.agree(vk, none, now);
            m.step(vk, down, &on, now, false)
        };
        at(LWIN, true, 0);
        for t in [1000, 3000, 6000] {
            assert_eq!(at(VK_UP.0, true, t).key, Some(Key::Native(VK_UP.0, false)));
            at(VK_UP.0, false, t + 50);
        }
        assert_eq!(at(VK_E.0, true, 20_000), Verdict::default(), "nobody holds it for that long");
    }
    #[test]
    fn game_switcher_works_with_or_without_start() {
        for win_only in [false, true] {
            let on = On { win_only, win: false, alt_tab: true, volume: false, clips: false, notes: false, capture_shot: false, capture_record: false, switching: false, capturing: false, custom: EMPTY_CUSTOM, deaf: false };
            let mut m = Machine::default();
            let start = run(&mut m, &on, &[(ALT, true), (TAB, true)]);
            assert_eq!(start[1], Verdict { swallow: true, mask: false, key: Some(Key::Switch(false)) });
            let switching = On { switching: true, ..on };
            let next = run(&mut m, &switching, &[(TAB, false), (VK_LSHIFT.0, true), (TAB, true), (TAB, false), (VK_LSHIFT.0, false), (ALT, false)]);
            assert!(next[0].swallow);
            assert_eq!(next[2].key, Some(Key::Switch(true)));
            assert_eq!(next[5].key, Some(Key::SwitchDone));
        }
    }
    #[test]
    fn numbered_apps() {
        let v = run(&mut Machine::default(), &ALL, &[(LWIN, true), (0x33, true), (0x33, true), (0x33, false), (LWIN, false)]);
        assert_eq!(v[1], Verdict { swallow: true, mask: true, key: Some(Key::App(2, false)) });
        assert_eq!(v[2], Verdict { swallow: true, ..Default::default() }, "holding the key does not repeat");
        assert_eq!(v[4], Verdict { swallow: false, mask: true, key: None }, "start must not open afterwards");
    }
    #[test]
    fn win_n_opens_notifications() {
        let v = run(&mut Machine::default(), &ALL, &[(LWIN, true), (0x4E, true), (0x4E, false), (LWIN, false)]);
        assert_eq!(v[1], Verdict { swallow: true, mask: true, key: Some(Key::Notifications) });
        assert!(v[2].swallow);
        assert_eq!(v[3], Verdict { swallow: false, mask: true, key: None });
        // With nothing to show here, it stays with Windows.
        let v = run(&mut Machine::default(), &On { notes: false, ..ALL }, &[(LWIN, true), (0x4E, true), (0x4E, false), (LWIN, false)]);
        assert!(v.iter().all(|v| *v == Verdict::default()));
    }
    #[test]
    fn what_was_copied() {
        const V: u16 = 0x56;
        let press = [(LWIN, true), (V, true), (V, true), (V, false), (LWIN, false)];
        // With and without the Windows key itself; neither opens the Start menu of Windows afterwards.
        for on in [ALL, On { win: false, ..ALL }] {
            let v = run(&mut Machine::default(), &on, &press);
            assert_eq!(v[1], Verdict { swallow: true, mask: true, key: Some(Key::Clips) });
            assert_eq!((v[2].key, v[2].swallow, v[3].swallow), (None, true, true));
            assert_eq!(v[4], Verdict { swallow: false, mask: true, key: None });
        }
        // Otherwise the list of Windows opens, and Win+Shift+V is somebody else's.
        for (on, keys) in [(On { clips: false, ..ALL }, &press[..]), (ALL, &[(LWIN, true), (VK_LSHIFT.0, true), (V, true), (V, false)])] {
            assert!(run(&mut Machine::default(), &on, keys).iter().all(|v| *v == Verdict::default()));
        }
        // Nothing else is touched when only this is on.
        let v = run(&mut Machine::default(), &On { win: false, ..ALL }, &[(LWIN, true), (0x33, true), (0x33, false), (LWIN, false)]);
        assert!(v.iter().all(|v| *v == Verdict::default()));
    }
    #[test]
    fn sound_shortcut() {
        const CTRL: u16 = VK_LCONTROL.0;
        const V: u16 = 0x56;
        // Ctrl then Win then V.
        let v = run(&mut Machine::default(), &ALL, &[(CTRL, true), (LWIN, true), (V, true), (V, true), (V, false), (LWIN, false), (CTRL, false)]);
        assert_eq!(v[2], Verdict { swallow: true, mask: true, key: Some(Key::Sound) });
        assert_eq!((v[3].key, v[3].swallow, v[4].swallow), (None, true, true));
        assert_eq!(v[5], Verdict { swallow: false, mask: true, key: None }, "start must not open afterwards");
        // Win then Ctrl then V.
        let v = run(&mut Machine::default(), &ALL, &[(LWIN, true), (CTRL, true), (V, true), (V, false), (CTRL, false), (LWIN, false)]);
        assert_eq!(v[2], Verdict { swallow: true, mask: true, key: Some(Key::Sound) });
        assert!(v[3].swallow);
        // Ctrl+Win+Shift+V and win: false stay with Windows.
        for (on, keys) in [
            (ALL, &[(CTRL, true), (LWIN, true), (VK_LSHIFT.0, true), (V, true), (V, false), (VK_LSHIFT.0, false), (LWIN, false), (CTRL, false)][..]),
            (On { win: false, ..ALL }, &[(CTRL, true), (LWIN, true), (V, true), (V, false), (LWIN, false), (CTRL, false)][..]),
        ] {
            assert!(run(&mut Machine::default(), &on, keys).iter().all(|v| *v == Verdict::default()));
        }
    }
    #[test]
    fn alt_tab() {
        let mut m = Machine::default();
        let v = run(&mut m, &ALL, &[(ALT, true), (TAB, true)]);
        assert_eq!(v[1].key, Some(Key::Switch(false)));
        let on = On { switching: true, ..ALL };
        let v = run(&mut m, &on, &[(TAB, false), (0x31, true), (ALT, false)]);
        assert_eq!(v[1], Verdict { swallow: true, mask: false, key: Some(Key::SwitchKey(0x31)) });
        assert_eq!(v[2], Verdict { swallow: false, mask: true, key: Some(Key::SwitchDone) });
    }
    #[test]
    fn releases_follow_their_presses() {
        const CTRL: u16 = VK_LCONTROL.0;
        const W: u16 = 0x57;
        let mut m = Machine::default();
        // AltGr is Ctrl and Alt together; W was held before.
        run(&mut m, &ALL, &[(W, true), (CTRL, true), (VK_RMENU.0, true), (TAB, true)]);
        let on = On { switching: true, ..ALL };
        let v = run(&mut m, &on, &[(W, true), (W, false), (CTRL, false), (TAB, false), (0x31, true), (VK_RMENU.0, false)]);
        assert!(v[0].swallow, "repeats belong to the switcher");
        assert!(!v[1].swallow && !v[2].swallow, "Windows saw these go down");
        assert!(v[3].swallow, "and this one it did not");
        assert!(run(&mut m, &ALL, &[(0x31, false)])[0].swallow, "even when the switcher is gone");
        // Win+3, and Win is let go first: what repeats now is typed.
        let v = run(&mut m, &ALL, &[(LWIN, true), (0x33, true), (LWIN, false), (0x33, true), (0x33, false)]);
        assert!(v[1].swallow && !v[3].swallow && !v[4].swallow);
    }
    #[test]
    fn a_release_that_never_came() {
        let mut m = Machine::default();
        // Win+L; Win is let go on the lock screen.
        run(&mut m, &ALL, &[(LWIN, true), (0x4C, true)]);
        m.agree(0x41, Held { win: false, alt: false, shift: false, ctrl: false }, 100);
        assert_eq!(m.step(0x41, true, &ALL, 100, false), Verdict::default(), "just the letter a");
    }
    #[test]
    fn deferred_win_and_injected_replay_for_win_space() {
        let no_win = Held { win: false, alt: false, shift: false, ctrl: false };
        let mut m = Machine::default();
        assert_eq!(m.step(LWIN, true, &ALL, 0, false), Verdict::default());
        m.agree(VK_SPACE.0, no_win, 110);
        assert_eq!(m.step(VK_SPACE.0, true, &ALL, 110, false), Verdict::default());
        // A downstream hook (e.g. PowerToys) re-injects Win down.
        assert_eq!(m.step(LWIN, true, &ALL, 110, true), Verdict::default());
        assert_eq!(m.step(LWIN, false, &ALL, 220, false), Verdict::default());
        m.agree(VK_SPACE.0, no_win, 236);
        assert_eq!(m.step(VK_SPACE.0, false, &ALL, 236, false), Verdict::default());
    }
    #[test]
    fn deferred_win_and_injected_replay_for_win_v_passthrough_and_kept() {
        const V: u16 = 0x56;
        let no_win = Held { win: false, alt: false, shift: false, ctrl: false };

        // Passthrough (clips: false): system Win+V opens and releasing Win neither masks nor opens Start.
        let mut m = Machine::default();
        let off = On { clips: false, ..ALL };
        assert_eq!(m.step(LWIN, true, &off, 0, false), Verdict::default());
        m.agree(V, no_win, 200);
        assert_eq!(m.step(V, true, &off, 200, false), Verdict::default());
        assert_eq!(m.step(LWIN, true, &off, 200, true), Verdict::default());
        assert_eq!(m.step(V, false, &off, 300, false), Verdict::default());
        assert_eq!(m.step(LWIN, false, &off, 360, false), Verdict::default());

        // Kept (clips: true): Win+V is swallowed and emits Key::Clips; releasing Win only masks.
        let mut m = Machine::default();
        assert_eq!(m.step(LWIN, true, &ALL, 0, false), Verdict::default());
        m.agree(V, no_win, 200);
        assert_eq!(m.step(V, true, &ALL, 200, false), Verdict { swallow: true, mask: true, key: Some(Key::Clips) });
        assert_eq!(m.step(LWIN, true, &ALL, 200, true), Verdict::default());
        assert_eq!(m.step(V, false, &ALL, 300, false), Verdict { swallow: true, mask: false, key: None });
        assert_eq!(m.step(LWIN, false, &ALL, 360, false), Verdict { swallow: false, mask: true, key: None });
    }
    #[test]
    fn a_win_key_sent_by_a_program() {
        let mut m = Machine::default();
        let mut sent = |vk, down| m.step(vk, down, &ALL, 0, true);
        assert_eq!(sent(LWIN, true), Verdict::default());
        assert_eq!(sent(LWIN, false), Verdict { swallow: false, mask: true, key: Some(Key::Win) });
        sent(LWIN, true);
        assert_eq!(sent(0x56, true), Verdict { swallow: true, mask: true, key: Some(Key::Clips) });
        sent(0x56, false);
        assert_eq!(sent(LWIN, false), Verdict { swallow: false, mask: true, key: None });
        // The next one is by hand again, and only the finger ends it.
        assert_eq!(m.step(LWIN, true, &ALL, 0, false), Verdict::default());
        assert_eq!(m.step(LWIN, false, &ALL, 0, true), Verdict::default());
        assert_eq!(m.step(LWIN, false, &ALL, 0, false).key, Some(Key::Win));
    }
    #[test]
    fn stray_win_release_does_not_open_start() {
        let v = run(&mut Machine::default(), &ALL, &[(LWIN, false)]);
        assert_eq!(v[0], Verdict::default());
    }
    #[test]
    fn agree_clearing_win_suppresses_start_on_release() {
        let mut m = Machine::default();
        assert_eq!(m.step(LWIN, true, &ALL, 0, false), Verdict::default());
        // After 2s without Windows reporting Win held, agree() clears win and marks used.
        m.agree(VK_SPACE.0, Held { win: false, alt: false, shift: false, ctrl: false }, 2500);
        assert_eq!(m.step(VK_SPACE.0, true, &ALL, 2500, false), Verdict::default());
        assert_eq!(m.step(VK_SPACE.0, false, &ALL, 2510, false), Verdict::default());
        assert_eq!(m.step(LWIN, false, &ALL, 2520, false), Verdict::default());
    }
    #[test]
    fn both_win_keys_held() {
        let mut m = Machine::default();
        let v = run(&mut m, &ALL, &[(LWIN, true), (VK_RWIN.0, true), (0x33, true), (VK_RWIN.0, false), (LWIN, false)]);
        assert_eq!(v[0], Verdict::default());
        assert_eq!(v[1], Verdict::default());
        assert_eq!(v[2], Verdict { swallow: true, mask: true, key: Some(Key::App(2, false)) });
        assert_eq!(v[3], Verdict::default());
        assert_eq!(v[4], Verdict { swallow: false, mask: true, key: None });
    }
    #[test]
    fn win_release_after_modifiers_or_without_press() {
        const CTRL: u16 = VK_LCONTROL.0;
        const SHIFT: u16 = VK_LSHIFT.0;
        // Modifiers held before Win, or Shift pressed with Win, must not open Start on Win release.
        for keys in [
            &[(CTRL, true), (LWIN, true), (LWIN, false), (CTRL, false)][..],
            &[(ALT, true), (LWIN, true), (LWIN, false), (ALT, false)][..],
            &[(SHIFT, true), (LWIN, true), (LWIN, false), (SHIFT, false)][..],
            &[(LWIN, true), (SHIFT, true), (SHIFT, false), (LWIN, false)][..],
        ] {
            assert!(run(&mut Machine::default(), &ALL, keys).iter().all(|v| v.key.is_none()));
        }
        // Win+Shift+1 still launches a new window and masks Windows Start on release, in either modifier order.
        for keys in [
            &[(LWIN, true), (SHIFT, true), (0x31, true), (0x31, false), (SHIFT, false), (LWIN, false)][..],
            &[(SHIFT, true), (LWIN, true), (0x31, true), (0x31, false), (LWIN, false), (SHIFT, false)][..],
        ] {
            let v = run(&mut Machine::default(), &ALL, keys);
            assert_eq!(v[2], Verdict { swallow: true, mask: true, key: Some(Key::App(0, true)) });
            let release = v.iter().zip(keys).find(|(_, k)| *k == &(LWIN, false)).unwrap().0;
            assert_eq!(*release, Verdict { swallow: false, mask: true, key: None });
        }
        // Alt was let go where we could not see it, over a program running as administrator.
        let mut m = Machine::default();
        m.step(ALT, true, &ALL, 0, false);
        m.agree(LWIN, Held { win: false, alt: false, shift: false, ctrl: false }, 0);
        assert_eq!(run(&mut m, &ALL, &[(LWIN, true), (LWIN, false)])[1].key, Some(Key::Win));
    }
    #[test]
    fn ctrl_esc_opens_start() {
        const CTRL: u16 = VK_LCONTROL.0;
        const ESC: u16 = VK_ESCAPE.0;
        let v = run(&mut Machine::default(), &ALL, &[(CTRL, true), (ESC, true), (ESC, true), (ESC, false), (CTRL, false)]);
        assert_eq!(v[1], Verdict { swallow: true, mask: false, key: Some(Key::Win) });
        assert_eq!(v[2], Verdict { swallow: true, ..Default::default() }, "holding the key does not repeat");
        assert!(v[3].swallow && !v[4].swallow);
        // Ctrl+Shift+Esc opens Lumo's built-in Task Manager; handing Win back to Windows leaves both alone.
        let v = run(&mut Machine::default(), &ALL, &[(CTRL, true), (VK_LSHIFT.0, true), (ESC, true), (ESC, false)]);
        assert_eq!(v[2], Verdict { swallow: true, mask: false, key: Some(Key::TaskManager) });
        assert!(v[3].swallow);
        let v = run(&mut Machine::default(), &On { win: false, ..ALL }, &[(CTRL, true), (VK_LSHIFT.0, true), (ESC, true), (ESC, false)]);
        assert!(v.iter().all(|v| *v == Verdict::default()));
        let v = run(&mut Machine::default(), &On { win: false, ..ALL }, &[(CTRL, true), (ESC, true), (ESC, false), (CTRL, false)]);
        assert!(v.iter().all(|v| *v == Verdict::default()));
    }
    #[test]
    fn win_alt_digits_trigger_spaces_in_either_modifier_order() {
        for keys in [
            &[(LWIN, true), (ALT, true), (0x31, true), (0x31, true), (0x31, false), (ALT, false), (LWIN, false)][..],
            &[(ALT, true), (LWIN, true), (0x31, true), (0x31, true), (0x31, false), (LWIN, false), (ALT, false)][..],
        ] {
            let v = run(&mut Machine::default(), &ALL, keys);
            assert_eq!(v[2], Verdict { swallow: true, mask: true, key: Some(Key::Space(0)) });
            assert_eq!((v[3].key, v[3].swallow, v[4].swallow), (None, true, true));
            let win_up = v.iter().zip(keys).find(|(_, k)| *k == &(LWIN, false)).unwrap().0;
            let alt_up = v.iter().zip(keys).find(|(_, k)| *k == &(ALT, false)).unwrap().0;
            assert_eq!(*win_up, Verdict { swallow: false, mask: true, key: None }, "Start must not open");
            assert_eq!(*alt_up, Verdict { swallow: false, mask: true, key: None }, "Alt menu must not activate");
        }
        // Win+Alt+9 -> Space(8).
        let v = run(&mut Machine::default(), &ALL, &[(LWIN, true), (ALT, true), (0x39, true), (0x39, false), (ALT, false), (LWIN, false)]);
        assert_eq!(v[2].key, Some(Key::Space(8)));
        // Win+Alt+Shift+1, Win+Ctrl+Alt+1, or win=false stay with Windows.
        for (on, keys) in [
            (ALL, &[(LWIN, true), (ALT, true), (VK_LSHIFT.0, true), (0x31, true), (0x31, false), (VK_LSHIFT.0, false), (ALT, false), (LWIN, false)][..]),
            (ALL, &[(LWIN, true), (ALT, true), (VK_LCONTROL.0, true), (0x31, true), (0x31, false), (VK_LCONTROL.0, false), (ALT, false), (LWIN, false)][..]),
            (On { win: false, ..ALL }, &[(LWIN, true), (ALT, true), (0x31, true), (0x31, false), (ALT, false), (LWIN, false)][..]),
        ] {
            assert!(run(&mut Machine::default(), &on, keys).iter().all(|v| v.key.is_none()));
        }
    }
    #[test]
    fn everything_off_changes_nothing() {
        let off = On { win: false, alt_tab: false, volume: false, clips: false, notes: false, ..ALL };
        let v = run(&mut Machine::default(), &off, &[(LWIN, true), (0x31, true), (0x56, true), (LWIN, false), (ALT, true), (TAB, true), (ALT, false), (VK_VOLUME_UP.0, true)]);
        assert!(v.iter().all(|v| *v == Verdict::default()));
    }
    #[test]
    fn elevated_game_win_toggle_swallows_both_presses_cleanly() {
        // Simulates an elevated/anti-cheat game (`deaf: true`, `win_only: true`) where Start opens
        // on Win press #1 (game foreground -> deaf=true) and closes on Win press #2 (Lumo input
        // foreground -> deaf=false), never leaking a bare Win press to Windows native Start.
        let mut m = Machine::default();
        let in_game = On { win_only: true, win: false, alt_tab: false, volume: false, clips: false, notes: false, capture_shot: false, capture_record: false, switching: false, capturing: false, custom: EMPTY_CUSTOM, deaf: true };
        let in_lumo = On { deaf: false, ..in_game };
        let open = run(&mut m, &in_game, &[(LWIN, true), (LWIN, false)]);
        assert!(open[0].swallow && open[1].swallow);
        assert_eq!(open[1].key, Some(Key::Win));
        let close = run(&mut m, &in_lumo, &[(LWIN, true), (LWIN, false)]);
        assert!(!close[0].swallow && !close[1].swallow);
        assert!(close[1].mask && close[1].key == Some(Key::Win));
    }
    #[test]
    fn integrity_check_does_not_flag_self_or_explorer() {
        let my_rid = self_integrity_rid();
        assert!(my_rid >= 0x1000, "unexpected integrity RID: {my_rid:#x}");
        assert!(!process_higher_integrity(0));
        assert!(!process_higher_integrity(unsafe { GetCurrentProcessId() }));
        // Explorer runs at standard Medium integrity (same as Lumo), so it must never trigger `deaf`.
        let tray = unsafe { FindWindowW(windows::core::w!("Shell_TrayWnd"), None) };
        if let Ok(hwnd) = tray {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            if pid != 0 {
                assert!(!process_higher_integrity(pid), "explorer pid {pid} should not appear higher integrity than self ({my_rid:#x})");
            }
        }
    }

    #[test]
    fn custom_two_key_and_three_key_shortcuts_and_capture_mode() {
        const CTRL: u16 = VK_LCONTROL.0;
        const F9: u16 = VK_F9.0;
        const M: u16 = 0x4D;

        let mut custom = EMPTY_CUSTOM;
        custom[0] = (custom_action::MUTE_MIC, MOD_CTRL, F9);
        custom[1] = (custom_action::VOICE_TOGGLE, MOD_ALT, M);
        let on = On { custom, ..ALL };

        // 2-key Ctrl+F9 fires Key::Custom(MUTE_MIC) once without repeat.
        let v = run(&mut Machine::default(), &on, &[(CTRL, true), (F9, true), (F9, true), (F9, false), (CTRL, false)]);
        assert_eq!(v[1], Verdict { swallow: true, mask: false, key: Some(Key::Custom(custom_action::MUTE_MIC)) });
        assert_eq!(v[2], Verdict { swallow: true, mask: false, key: None });
        assert!(v[3].swallow);

        // 2-key Alt+M fires Key::Custom(VOICE_TOGGLE) and masks Alt menu activation on Alt release!
        let v = run(&mut Machine::default(), &on, &[(ALT, true), (M, true), (M, false), (ALT, false)]);
        assert_eq!(v[1], Verdict { swallow: true, mask: true, key: Some(Key::Custom(custom_action::VOICE_TOGGLE)) });
        assert!(v[3].mask);

        // Atomic table update helper round-trips cleanly.
        set_custom_bindings(&[(custom_action::OPEN_VAULT, MOD_CTRL | MOD_SHIFT, 0x50)]);
        assert!(has_custom_bindings());
        let loaded = load_custom_bindings();
        assert_eq!(loaded[0], (custom_action::OPEN_VAULT, MOD_CTRL | MOD_SHIFT, 0x50));
        set_custom_bindings(&[]);
        assert!(!has_custom_bindings());

        // Capture mode records 2-key chord cleanly without firing existing custom shortcuts.
        let cap = On { capturing: true, custom, ..ALL };
        let v = run(&mut Machine::default(), &cap, &[(CTRL, true), (F9, true), (F9, false), (CTRL, false)]);
        assert_eq!(v[1], Verdict { swallow: true, mask: false, key: Some(Key::Captured(MOD_CTRL, F9)) });
        assert_eq!(format_shortcut(MOD_CTRL, F9), "Ctrl+F9");
        assert_eq!(format_shortcut(MOD_CTRL | MOD_SHIFT, M), "Ctrl+Shift+M");
    }

    #[test]
    fn native_capture_and_record_shortcuts_are_gated_and_mask_win() {
        const SHIFT: u16 = VK_LSHIFT.0;
        const S: u16 = 0x53;
        const R: u16 = 0x52;

        // When enabled, Win+Shift+S -> Key::Capture and Win+Shift+R -> Key::CaptureRecord (even if win=false!).
        for base in [ALL, On { win: false, ..ALL }] {
            let on = On { capture_shot: true, capture_record: true, ..base };
            let vs = run(&mut Machine::default(), &on, &[(LWIN, true), (SHIFT, true), (S, true), (S, true), (S, false), (SHIFT, false), (LWIN, false)]);
            assert_eq!(vs[2], Verdict { swallow: true, mask: true, key: Some(Key::Capture) });
            assert_eq!((vs[3].key, vs[3].swallow, vs[4].swallow), (None, true, true));
            assert_eq!(vs[6], Verdict { swallow: false, mask: true, key: None }, "Start must not open");

            let vr = run(&mut Machine::default(), &on, &[(LWIN, true), (SHIFT, true), (R, true), (R, false), (SHIFT, false), (LWIN, false)]);
            assert_eq!(vr[2], Verdict { swallow: true, mask: true, key: Some(Key::CaptureRecord) });
            assert!(vr[3].swallow);
            assert_eq!(vr[5], Verdict { swallow: false, mask: true, key: None });
        }

        // When gated off, both stay untouched with Windows.
        let off = On { capture_shot: false, capture_record: false, ..ALL };
        assert!(run(&mut Machine::default(), &off, &[(LWIN, true), (SHIFT, true), (S, true), (S, false), (SHIFT, false), (LWIN, false)]).iter().all(|v| *v == Verdict::default()));
        assert!(run(&mut Machine::default(), &off, &[(LWIN, true), (SHIFT, true), (R, true), (R, false), (SHIFT, false), (LWIN, false)]).iter().all(|v| *v == Verdict::default()));

        // Bare PrintScreen (`VK_SNAPSHOT`) triggers Key::Capture when capture_shot is enabled,
        // and leaves Alt+PrintScreen / Win+PrintScreen / disabled PrintScreen to Windows.
        const PRTSC: u16 = VK_SNAPSHOT.0;
        let on_shot = On { capture_shot: true, ..ALL };
        let vp = run(&mut Machine::default(), &on_shot, &[(PRTSC, true), (PRTSC, true), (PRTSC, false)]);
        assert_eq!(vp[0], Verdict { swallow: true, mask: false, key: Some(Key::Capture) });
        assert_eq!(vp[1], Verdict { swallow: true, mask: false, key: None }, "repeat must not re-fire");
        assert!(vp[2].swallow);

        // Modified PrintScreen (Alt+PrtSc) and disabled PrintScreen pass through cleanly.
        let alt_p = run(&mut Machine::default(), &on_shot, &[(ALT, true), (PRTSC, true), (PRTSC, false), (ALT, false)]);
        assert!(alt_p.iter().all(|v| *v == Verdict::default()));
        let off_p = run(&mut Machine::default(), &off, &[(PRTSC, true), (PRTSC, false)]);
        assert!(off_p.iter().all(|v| *v == Verdict::default()));
    }
}
