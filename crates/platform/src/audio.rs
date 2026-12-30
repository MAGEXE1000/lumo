//! Volume, outputs, inputs, per-app volume, call telemetry, and live audio levels.
#![allow(non_snake_case)] // for `IPolicyConfig`, whose names are not ours
use crate::util::{process_alive, process_path, take};
use crate::Post;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, PROPERTYKEY};
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub headphones: bool,
}
impl Device {
    /// Split Windows' `"Name (Driver)"` friendly name into `(primary, secondary)` for 2-line device
    /// rows (e.g. `"CABLE Output (VB-Audio Virtual Cable)"` -> `("CABLE Output", "VB-Audio Virtual Cable")`).
    pub fn parts(&self) -> (&str, &str) {
        let s = self.name.trim();
        if let Some(inner) = s.strip_suffix(')') {
            // Walk backwards matching balanced parentheses so `"Speakers (Realtek(R) Audio)"` splits cleanly.
            let mut depth = 1i32;
            for (idx, ch) in inner.char_indices().rev() {
                match ch {
                    ')' => depth += 1,
                    '(' => {
                        depth -= 1;
                        if depth == 0 {
                            let primary = inner[..idx].trim();
                            let secondary = inner[idx + 1..].trim();
                            if !primary.is_empty() && !secondary.is_empty() {
                                return (primary, secondary);
                            }
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
        (s, "")
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// Program path, or empty for system sounds.
    pub exe: String,
    pub volume: f32,
    pub muted: bool,
    pub playing: bool,
}
/// Identifies an active call/party app so we can read its `Others` peak meter and mute/deafen
/// only the call's audio session without muting unrelated music or games.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallTarget {
    pub pid: u32,
    pub exe: String,
    pub aumid: String,
}
/// Real-time call audio levels (`You` mic peak + `Others` call render peak) and mute states.
/// Polled ONLY while the Call panel is open (`watch_call_levels` / `stop_call_levels`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct CallLevels {
    /// Default microphone peak level in `0.0..=1.0` (`0.0` when muted).
    pub you: f32,
    /// Active call/party render session peak level in `0.0..=1.0` (`0.0` when deafened).
    pub others: f32,
    pub mic_muted: bool,
    pub call_muted: bool,
}
/// Rich information about an active WASAPI capture (`eCapture`) session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureSession {
    pub pid: u32,
    pub exe: String,
    pub aumid: String,
    pub display_name: String,
    pub session_id: String,
}
/// Feedback from an instant per-app scroll volume step (`Cmd::SessionStep`).
/// `seq` increments on every step so repeated steps at 0% or 100% still refresh the inline pill OSD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppVolumeOsd {
    pub seq: u64,
    /// App identifier passed to `Cmd::SessionStep` (AUMID, exe path, or stem).
    pub app: String,
    /// Matched executable path (empty when no session matched and master volume was stepped).
    pub exe: String,
    /// Resulting volume percentage `0..=100`.
    pub level: u8,
    pub muted: bool,
    /// `true` when an active per-app WASAPI render session was stepped; `false` when it fell back to master.
    pub matched_app: bool,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Sound {
    pub volume: f32,
    pub muted: bool,
    /// Whether the default capture (microphone) endpoint is muted.
    pub mic_muted: bool,
    /// Whether the active call/party audio output (render session or comm fallback) is muted/deafened.
    pub call_muted: bool,
    /// Id of the output (`Listen on`) in use; empty when there is none.
    pub device: String,
    pub devices: Vec<Device>,
    /// Id of the capture (`Speak into`) device in use; empty when there is none.
    pub input_device: String,
    pub input_devices: Vec<Device>,
    pub sessions: Vec<Session>,
    /// Latest per-app scroll volume OSD event from `Cmd::SessionStep`.
    pub app_osd: Option<AppVolumeOsd>,
}
#[derive(Clone, Debug)]
pub enum Cmd {
    Refresh,
    Volume(f32),
    /// Change by hundredths.
    Step(i32),
    ToggleMute,
    ToggleMicMute,
    SetMicMute(bool),
    /// Switch default output (`Listen on`) across console, multimedia, and communications roles.
    Device(String),
    /// Switch default input (`Speak into`) across console, multimedia, and communications roles.
    InputDevice(String),
    Session(String, f32),
    SessionMute(String, bool),
    /// Fast-path per-app relative volume step (`delta` in percentage points, e.g. `+4` / `-4`).
    /// Matches exact exe path, exe stem, AUMID, browser/Steam/Discord aliases, or active call target;
    /// falls back cleanly to master volume when no matching audio session exists.
    SessionStep { app: String, delta: i32 },
    /// Track the active call/party target so `Sound.call_muted` reflects its real render mute state.
    CallTarget(Option<CallTarget>),
    /// Toggle mute/deafen on the active call's render session (falling back to communications output mute).
    ToggleCallMute,
    /// Explicitly mute/unmute the active call's render session (or communications output fallback).
    SetCallMute(bool),
    /// Keep the per-app list fresh; only while someone is looking at it.
    Watch(bool),
}

#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn a(&self) -> HRESULT;
    fn b(&self) -> HRESULT;
    fn c(&self) -> HRESULT;
    fn d(&self) -> HRESULT;
    fn e(&self) -> HRESULT;
    fn f(&self) -> HRESULT;
    fn g(&self) -> HRESULT;
    fn h(&self) -> HRESULT;
    fn i(&self) -> HRESULT;
    fn j(&self) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
}
const POLICY: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

#[implement(IAudioEndpointVolumeCallback, IMMNotificationClient, IAudioSessionNotification, IAudioSessionEvents)]
struct Listener(Box<dyn Fn()>);
impl IAudioEndpointVolumeCallback_Impl for Listener_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.0();
        Ok(())
    }
}
impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}
impl IAudioSessionNotification_Impl for Listener_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        self.0();
        Ok(())
    }
}
impl IAudioSessionEvents_Impl for Listener_Impl {
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        self.0();
        Ok(())
    }
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}
fn devices_for(e: &IMMDeviceEnumerator, flow: EDataFlow) -> Result<Vec<Device>> {
    unsafe {
        let c = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let mut out = vec![];
        for i in 0..c.GetCount()? {
            let d = c.Item(i)?;
            let p = d.OpenPropertyStore(STGM_READ)?;
            let key = PROPERTYKEY { fmtid: DEVPKEY_Device_FriendlyName.fmtid, pid: DEVPKEY_Device_FriendlyName.pid };
            let form = p.GetValue(&PKEY_AudioEndpoint_FormFactor).ok().and_then(|v| u32::try_from(&v).ok()).unwrap_or(1);
            out.push(Device { id: take(d.GetId()?), name: p.GetValue(&key)?.to_string(), headphones: matches!(form as i32, 3 | 5) });
        }
        Ok(out)
    }
}
fn process_aumid(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let (mut b, mut n) = ([0u16; 256], 256u32);
        let r = GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr())));
        let _ = CloseHandle(p);
        if r.is_ok() {
            crate::util::text(&b)
        } else {
            String::new()
        }
    }
}

type Control = (IAudioSessionControl2, ISimpleAudioVolume, String);
fn controls(d: &IMMDevice) -> Result<Vec<Control>> {
    unsafe {
        let m: IAudioSessionManager2 = d.Activate(CLSCTX_ALL, None)?;
        let l = m.GetSessionEnumerator()?;
        let mut out = vec![];
        for i in 0..l.GetCount()? {
            let c: IAudioSessionControl2 = l.GetSession(i)?.cast()?;
            if c.GetState()? == AudioSessionStateExpired {
                continue;
            }
            let exe = if c.IsSystemSoundsSession().0 == 0 { String::new() } else { c.GetProcessId().ok().and_then(process_path).unwrap_or_default() };
            if exe.is_empty() && c.IsSystemSoundsSession().0 != 0 {
                continue;
            }
            let v = c.cast()?;
            out.push((c, v, exe));
        }
        Ok(out)
    }
}
fn sessions(d: &IMMDevice) -> Vec<Session> {
    let mut out: Vec<Session> = vec![];
    for (c, v, exe) in controls(d).unwrap_or_default() {
        unsafe {
            let s = Session { exe, volume: v.GetMasterVolume().unwrap_or(1.0), muted: v.GetMute().is_ok_and(|m| m.as_bool()), playing: c.GetState().is_ok_and(|s| s == AudioSessionStateActive) };
            match out.iter_mut().find(|o| o.exe == s.exe) {
                Some(o) => o.playing |= s.playing,
                None => out.push(s),
            }
        }
    }
    out.sort_by_key(|s| (s.exe.is_empty(), !s.playing, s.exe.to_lowercase()));
    out
}

fn is_xbox_family(s: &str) -> bool {
    let low = s.to_ascii_lowercase();
    ["xboxgamingoverlay", "gamebar", "xboxpcapp", "gamingapp", "xboxpartychat", "xboxapp", "xboxlive"]
        .iter()
        .any(|k| low.contains(k))
}

fn package_family(aumid: &str) -> &str {
    aumid.split('!').next().unwrap_or("")
}

fn canonical_audio_family(raw: &str) -> String {
    let low = raw.trim().to_ascii_lowercase();
    if low.is_empty() {
        return String::new();
    }
    if low.contains("steamwebhelper") || crate::apps::exe_stem(raw) == "steam" || low == "steam" {
        return "steam".into();
    }
    if is_xbox_family(&low) {
        return "xbox".into();
    }
    crate::wins::canonical_media_alias(raw)
}

/// Whether a WASAPI render session belongs to `query` (exact exe path, AUMID, package family,
/// exe stem, or multi-process alias such as `steam` <-> `steamwebhelper`, `BraveNightly` <-> `brave`,
/// Firefox AUMID hash, Discord/Yapfast/Xbox family).
pub fn matches_app_session(query: &str, _pid: u32, exe: &str, aumid: &str, session_id: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return false;
    }
    if !exe.is_empty() && crate::apps::normalize_path(q) == crate::apps::normalize_path(exe) {
        return true;
    }
    if !aumid.is_empty() && q.eq_ignore_ascii_case(aumid) {
        return true;
    }
    let q_fam = package_family(q);
    let a_fam = package_family(aumid);
    if !q_fam.is_empty() && q_fam.contains('_') && !a_fam.is_empty() && q_fam.eq_ignore_ascii_case(a_fam) {
        return true;
    }
    let q_stem = crate::apps::exe_stem(q);
    let e_stem = crate::apps::exe_stem(exe);
    if !q_stem.is_empty() && !e_stem.is_empty() && q_stem == e_stem {
        return true;
    }
    let q_alias = canonical_audio_family(q);
    let e_alias = canonical_audio_family(exe);
    let a_alias = canonical_audio_family(aumid);
    if !q_alias.is_empty() && (q_alias == e_alias || q_alias == a_alias) {
        return true;
    }
    if !session_id.is_empty() {
        let sid_low = session_id.to_ascii_lowercase();
        if !q_fam.is_empty() && q_fam.contains('_') && sid_low.contains(&q_fam.to_ascii_lowercase()) {
            return true;
        }
        if q_alias.len() >= 4 && sid_low.contains(&q_alias) {
            return true;
        }
    }
    false
}

fn step_app_sessions(
    e: &IMMDeviceEnumerator,
    primary: &IMMDevice,
    app: &str,
    delta: i32,
    call_target: Option<&CallTarget>,
) -> Option<(String, u8, bool)> {
    let mut devices: Vec<IMMDevice> = vec![primary.clone()];
    let primary_id = unsafe { primary.GetId().ok().map(take).unwrap_or_default() };
    if let Ok(comm) = unsafe { e.GetDefaultAudioEndpoint(eRender, eCommunications) } {
        let comm_id = unsafe { comm.GetId().ok().map(take).unwrap_or_default() };
        if !comm_id.is_empty() && comm_id != primary_id {
            devices.push(comm);
        }
    }

    let use_call_target = call_target.is_some_and(|ct| {
        matches_app_session(app, ct.pid, &ct.exe, &ct.aumid, "")
            || (!ct.exe.is_empty() && canonical_audio_family(app) == canonical_audio_family(&ct.exe))
    });

    let mut matched: Vec<(ISimpleAudioVolume, String, bool)> = Vec::new();
    for dev in &devices {
        for (c, v, exe) in controls(dev).unwrap_or_default() {
            let pid = unsafe { c.GetProcessId().unwrap_or(0) };
            let mut hit = matches_app_session(app, pid, &exe, "", "");
            if !hit {
                let aumid = process_aumid(pid);
                let sid = unsafe { c.GetSessionIdentifier().ok().map(take).unwrap_or_default() };
                hit = matches_app_session(app, pid, &exe, &aumid, &sid)
                    || (use_call_target && call_target.is_some_and(|ct| matches_call_session(ct, pid, &exe, &aumid, &sid)));
            }
            if hit {
                let active = unsafe { c.GetState().is_ok_and(|s| s == AudioSessionStateActive) };
                matched.push((v, exe, active));
            }
        }
    }
    if matched.is_empty() {
        return None;
    }

    // Prefer active session volume as baseline so stale silent helper sessions never skew the readout.
    let baseline = matched
        .iter()
        .filter(|(_, _, active)| *active)
        .filter_map(|(v, _, _)| unsafe { v.GetMasterVolume().ok() })
        .fold(None::<f32>, |acc, x| Some(acc.map_or(x, |a| a.max(x))))
        .or_else(|| unsafe { matched[0].0.GetMasterVolume().ok() })
        .unwrap_or(1.0);
    let pct = ((baseline * 100.0).round() as i32 + delta).clamp(0, 100) as u8;
    let scalar = pct as f32 / 100.0;
    let muted = pct == 0;
    let matched_exe = matched
        .iter()
        .find(|(_, exe, active)| *active && !exe.is_empty())
        .or_else(|| matched.iter().find(|(_, exe, _)| !exe.is_empty()))
        .map(|(_, exe, _)| exe.clone())
        .unwrap_or_default();

    for (v, _, _) in &matched {
        unsafe {
            let _ = v.SetMasterVolume(scalar, std::ptr::null());
            let _ = v.SetMute(muted, std::ptr::null());
        }
    }
    Some((matched_exe, pct, muted))
}

/// Whether an `eRender` session belongs to `target` (matching PID, exe path, UWP package family,
/// or Xbox Party / GameBar host family so Electron/UWP multi-process audio is always matched).
pub fn matches_call_session(target: &CallTarget, pid: u32, exe: &str, aumid: &str, session_id: &str) -> bool {
    if target.pid != 0 && pid == target.pid {
        return true;
    }
    if !target.exe.is_empty() && !exe.is_empty() {
        if exe.eq_ignore_ascii_case(&target.exe) {
            return true;
        }
        // Multi-process Electron/Chromium call apps (Discord, Teams, Slack, Zoom) often host
        // voice capture and voice playback in sibling processes with the same executable stem.
        let t_stem = crate::apps::exe_stem(&target.exe);
        let e_stem = crate::apps::exe_stem(exe);
        if !t_stem.is_empty() && t_stem == e_stem {
            return true;
        }
    }
    let fam = package_family(&target.aumid);
    if !fam.is_empty() && fam.contains('_') {
        let fam_low = fam.to_ascii_lowercase();
        if aumid.to_ascii_lowercase().starts_with(&fam_low) || session_id.to_ascii_lowercase().contains(&fam_low) {
            return true;
        }
    }
    (is_xbox_family(&target.exe) || is_xbox_family(&target.aumid))
        && (is_xbox_family(exe) || is_xbox_family(aumid) || is_xbox_family(session_id))
}

/// Find all non-expired `eRender` audio sessions belonging to `target` across active output devices.
unsafe fn call_render_sessions(e: &IMMDeviceEnumerator, target: &CallTarget) -> Vec<(IAudioSessionControl2, ISimpleAudioVolume)> {
    let mut out = Vec::new();
    let Ok(all) = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return out };
    let count = all.GetCount().unwrap_or(0);
    for idx in 0..count {
        let Ok(dev) = all.Item(idx) else { continue };
        let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
        let Ok(list) = mgr.GetSessionEnumerator() else { continue };
        let n = list.GetCount().unwrap_or(0);
        for i in 0..n {
            let Ok(ctrl) = list.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            if ctrl.GetState().is_ok_and(|s| s == AudioSessionStateExpired) {
                continue;
            }
            if ctrl.IsSystemSoundsSession().0 == 0 {
                continue;
            }
            let pid = ctrl.GetProcessId().unwrap_or(0);
            if pid == 0 {
                continue;
            }
            let exe = process_path(pid).unwrap_or_default();
            let aumid = process_aumid(pid);
            let sid = ctrl.GetSessionIdentifier().map(take).unwrap_or_default();
            if matches_call_session(target, pid, &exe, &aumid, &sid) {
                if let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() {
                    out.push((ctrl, vol));
                }
            }
        }
    }
    out
}

unsafe fn query_call_muted(e: &IMMDeviceEnumerator, target: Option<&CallTarget>, comm_render: Option<&IAudioEndpointVolume>) -> bool {
    if let Some(t) = target {
        let list = call_render_sessions(e, t);
        if !list.is_empty() {
            return list.iter().all(|(_, v)| v.GetMute().is_ok_and(|m| m.as_bool()));
        }
    }
    comm_render.is_some_and(|v| v.GetMute().is_ok_and(|m| m.as_bool()))
}

unsafe fn apply_call_mute(e: &IMMDeviceEnumerator, target: Option<&CallTarget>, comm_render: Option<&IAudioEndpointVolume>, mute: Option<bool>) -> bool {
    if let Some(t) = target {
        let list = call_render_sessions(e, t);
        if !list.is_empty() {
            let next = mute.unwrap_or_else(|| !list.iter().all(|(_, v)| v.GetMute().is_ok_and(|m| m.as_bool())));
            for (_, v) in &list {
                let _ = v.SetMute(next, std::ptr::null());
            }
            return next;
        }
    }
    if let Some(v) = comm_render {
        let next = mute.unwrap_or_else(|| !v.GetMute().is_ok_and(|m| m.as_bool()));
        let _ = v.SetMute(next, std::ptr::null());
        return next;
    }
    false
}

/// Tracks which programs use a microphone via WASAPI active capture (`eCapture`) sessions.
pub struct Ears {
    e: IMMDeviceEnumerator,
    listener: ComObject<Listener>,
    /// Our event subscriptions. Must be kept alive, and renewed on each call to `active_captures`.
    held: Vec<(IAudioSessionManager2, Vec<IAudioSessionControl2>)>,
}
impl Drop for Ears {
    fn drop(&mut self) {
        let (on_new, on_state): (IAudioSessionNotification, IAudioSessionEvents) = (self.listener.to_interface(), self.listener.to_interface());
        let on_dev: IMMNotificationClient = self.listener.to_interface();
        unsafe {
            for (m, list) in self.held.drain(..) {
                let _ = m.UnregisterSessionNotification(&on_new);
                list.iter().for_each(|c| drop(c.UnregisterAudioSessionNotification(&on_state)));
            }
            let _ = self.e.UnregisterEndpointNotificationCallback(&on_dev);
        }
    }
}
impl Ears {
    /// `changed` is called on other threads and must return at once. After it, ask `active_captures` again.
    pub fn new(changed: impl Fn() + 'static) -> Result<Ears> {
        let ears = Ears { e: enumerator()?, listener: ComObject::new(Listener(Box::new(changed))), held: vec![] };
        unsafe { ears.e.RegisterEndpointNotificationCallback(&ears.listener.to_interface::<IMMNotificationClient>())? };
        Ok(ears)
    }

    /// Active WASAPI capture (`eCapture`) sessions with full PID/exe/AUMID/display-name metadata.
    /// Subscriptions are registered before reading so transitions (`Active` ↔ `Inactive`/`Expired`)
    /// are never missed.
    pub fn active_captures(&mut self) -> Vec<CaptureSession> {
        let (on_new, on_state): (IAudioSessionNotification, IAudioSessionEvents) = (self.listener.to_interface(), self.listener.to_interface());
        let mut out: Vec<CaptureSession> = vec![];
        let self_pid = unsafe { GetCurrentProcessId() };
        unsafe {
            for (m, list) in self.held.drain(..) {
                let _ = m.UnregisterSessionNotification(&on_new);
                list.iter().for_each(|c| drop(c.UnregisterAudioSessionNotification(&on_state)));
            }
            let Ok(all) = self.e.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else { return out };
            for d in (0..all.GetCount().unwrap_or(0)).filter_map(|i| all.Item(i).ok()) {
                let Ok(m) = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let _ = m.RegisterSessionNotification(&on_new);
                let Ok(list_enum) = m.GetSessionEnumerator() else {
                    self.held.push((m, vec![]));
                    continue;
                };
                let count = list_enum.GetCount().unwrap_or(0);
                let mut watched = Vec::with_capacity(count as usize);
                for i in 0..count {
                    let Ok(c) = list_enum.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
                    let Ok(state) = c.GetState() else { continue };
                    if state == AudioSessionStateExpired {
                        continue;
                    }
                    let _ = c.RegisterAudioSessionNotification(&on_state);
                    if state == AudioSessionStateActive && c.IsSystemSoundsSession().0 != 0 {
                        let pid = c.GetProcessId().unwrap_or(0);
                        if pid != 0 && pid != self_pid && process_alive(pid) {
                            let exe = process_path(pid).unwrap_or_default();
                            let aumid = process_aumid(pid);
                            let display_name = c.GetDisplayName().map(take).unwrap_or_default();
                            let session_id = c.GetSessionIdentifier().map(take).unwrap_or_default();
                            if (!exe.is_empty() || !aumid.is_empty() || !display_name.is_empty())
                                && !out.iter().any(|o| o.pid == pid && o.exe.eq_ignore_ascii_case(&exe))
                            {
                                out.push(CaptureSession { pid, exe, aumid, display_name, session_id });
                            }
                        }
                    }
                    watched.push(c);
                }
                self.held.push((m, watched));
            }
        }
        out
    }

    /// Active WASAPI render (`eRender`) PIDs and whether a dedicated Xbox Party voice host
    /// (`XboxPartyChatHost.exe` / `GameBarFTServer.exe` / `XboxGameBarWidgets.exe` — specifically
    /// NOT unrelated `XboxPcApp.exe` trailer/store audio) currently has an active render session.
    /// Also subscribes `IAudioSessionEvents` so leaving a party fires immediately.
    pub fn active_renders(&mut self, watch_pids: &[u32]) -> (std::collections::HashSet<u32>, bool) {
        let (on_new, on_state): (IAudioSessionNotification, IAudioSessionEvents) = (self.listener.to_interface(), self.listener.to_interface());
        let mut pids = std::collections::HashSet::new();
        let mut party_host_render = false;
        let self_pid = unsafe { GetCurrentProcessId() };
        unsafe {
            let Ok(all) = self.e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return (pids, false) };
            for d in (0..all.GetCount().unwrap_or(0)).filter_map(|i| all.Item(i).ok()) {
                let Ok(m) = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let _ = m.RegisterSessionNotification(&on_new);
                let Ok(list_enum) = m.GetSessionEnumerator() else {
                    self.held.push((m, vec![]));
                    continue;
                };
                let count = list_enum.GetCount().unwrap_or(0);
                let mut watched = Vec::new();
                for i in 0..count {
                    let Ok(c) = list_enum.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
                    let Ok(state) = c.GetState() else { continue };
                    if state == AudioSessionStateExpired || c.IsSystemSoundsSession().0 == 0 {
                        continue;
                    }
                    let pid = c.GetProcessId().unwrap_or(0);
                    if pid == 0 || pid == self_pid || !process_alive(pid) {
                        continue;
                    }
                    let exe_low = process_path(pid).unwrap_or_default().to_ascii_lowercase();
                    let aumid_low = process_aumid(pid).to_ascii_lowercase();
                    let party_host = exe_low.ends_with("\\xboxpartychathost.exe")
                        || exe_low.contains("partychat")
                        || exe_low.ends_with("\\gamebarftserver.exe")
                        || exe_low.ends_with("\\xboxgamebarwidgets.exe")
                        || aumid_low.contains("xboxgamingoverlay");
                    if state == AudioSessionStateActive {
                        pids.insert(pid);
                        party_host_render |= party_host;
                    }
                    if watch_pids.contains(&pid) || party_host {
                        let _ = c.RegisterAudioSessionNotification(&on_state);
                        watched.push(c);
                    }
                }
                self.held.push((m, watched));
            }
        }
        (pids, party_host_render)
    }

    /// Zero-allocation liveness check on already-held `IAudioSessionControl2` references.
    /// Returns `true` when every PID in `pids` is still alive and holds an active capture session,
    /// avoiding repeated `Activate::<IAudioSessionManager2>` / RPC subscription churn during calls.
    pub fn held_captures_still_live(&self, pids: &[u32]) -> bool {
        if pids.is_empty() || self.held.is_empty() {
            return false;
        }
        for &pid in pids {
            if pid == 0 || !process_alive(pid) {
                return false;
            }
            let mut found_active = false;
            for (_, list) in &self.held {
                for c in list {
                    unsafe {
                        if c.GetProcessId().ok() == Some(pid) && c.GetState().ok() == Some(AudioSessionStateActive) {
                            found_active = true;
                            break;
                        }
                    }
                }
                if found_active {
                    break;
                }
            }
            if !found_active {
                return false;
            }
        }
        true
    }

    /// Lowercase executable stems currently producing active `eRender` audio (used to distinguish
    /// bidirectional browser WebRTC calls in background tabs from one-way dictation).
    pub fn active_render_stems(&mut self) -> std::collections::HashSet<String> {
        let mut stems = std::collections::HashSet::new();
        let self_pid = unsafe { GetCurrentProcessId() };
        unsafe {
            let Ok(all) = self.e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return stems };
            for d in (0..all.GetCount().unwrap_or(0)).filter_map(|i| all.Item(i).ok()) {
                let Ok(m) = d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let Ok(list_enum) = m.GetSessionEnumerator() else { continue };
                for i in 0..list_enum.GetCount().unwrap_or(0) {
                    let Ok(c) = list_enum.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
                    if c.GetState().ok() != Some(AudioSessionStateActive) || c.IsSystemSoundsSession().0 == 0 {
                        continue;
                    }
                    let pid = c.GetProcessId().unwrap_or(0);
                    if pid != 0 && pid != self_pid {
                        if let Some(path) = process_path(pid) {
                            let stem = crate::apps::exe_stem(&path);
                            if !stem.is_empty() {
                                stems.insert(stem);
                            }
                        }
                    }
                }
            }
        }
        stems
    }

    /// Legacy list of executable paths currently recording on any microphone.
    pub fn recording(&mut self) -> Vec<String> {
        let mut out: Vec<String> = self.active_captures().into_iter().filter_map(|c| (!c.exe.is_empty()).then_some(c.exe)).collect();
        out.sort();
        out.dedup();
        out
    }
}

/// Runs until the sender is dropped.
pub fn start(post: Post<Sound>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let own = tx.clone();
    crate::util::thread("sound", move || unsafe {
        let Ok(e) = enumerator() else { return };
        let refresh = || {
            let own = own.clone();
            Listener(Box::new(move || drop(own.send(Cmd::Refresh))))
        };
        let on_volume: IAudioEndpointVolumeCallback = refresh().into();
        let on_device: IMMNotificationClient = refresh().into();
        let _ = e.RegisterEndpointNotificationCallback(&on_device);
        let mut open: Option<(IMMDevice, IAudioEndpointVolume, String)> = None;
        let mut comm_open: Option<(IAudioEndpointVolume, String)> = None;
        let mut mic_open: Option<(IAudioEndpointVolume, String)> = None;
        let mut call_target: Option<CallTarget> = None;
        let mut osd_seq: u64 = 0;
        let mut last_osd: Option<AppVolumeOsd> = None;
        let mut last = Sound::default();
        let mut cached_outputs: Vec<Device> = vec![];
        let mut cached_inputs: Vec<Device> = vec![];
        let mut watch = false;
        let mut next = Cmd::Refresh;
        // Taken from the queue, but not yet its turn.
        let mut kept = None;
        loop {
            // Fast path for dragged volume/session/step sliders: skip enumerating all endpoints &
            // opening every property store on every drag tick so volume changes land in < 0.5 ms!
            let fast_scalar = matches!(
                next,
                Cmd::Volume(_)
                    | Cmd::Step(_)
                    | Cmd::ToggleMute
                    | Cmd::ToggleMicMute
                    | Cmd::SetMicMute(_)
                    | Cmd::Session(_, _)
                    | Cmd::SessionMute(_, _)
                    | Cmd::SessionStep { .. }
            ) && open.is_some();
            if !fast_scalar {
                let current = e.GetDefaultAudioEndpoint(eRender, eMultimedia).ok();
                let id = current.as_ref().and_then(|d| d.GetId().ok()).map(take).unwrap_or_default();
                if open.as_ref().map_or("", |o| o.2.as_str()) != id {
                    if let Some(o) = open.take() {
                        let _ = o.1.UnregisterControlChangeNotify(&on_volume);
                    }
                    if let Some(d) = current {
                        if let Ok(v) = d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                            let _ = v.RegisterControlChangeNotify(&on_volume);
                            open = Some((d, v, id.clone()));
                        }
                    }
                }
                let current_comm = e.GetDefaultAudioEndpoint(eRender, eCommunications).or_else(|_| e.GetDefaultAudioEndpoint(eRender, eMultimedia)).ok();
                let comm_id = current_comm.as_ref().and_then(|d| d.GetId().ok()).map(take).unwrap_or_default();
                if comm_open.as_ref().map_or("", |o| o.1.as_str()) != comm_id {
                    if let Some(o) = comm_open.take() {
                        let _ = o.0.UnregisterControlChangeNotify(&on_volume);
                    }
                    if let Some(d) = current_comm {
                        if let Ok(v) = d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                            let _ = v.RegisterControlChangeNotify(&on_volume);
                            comm_open = Some((v, comm_id.clone()));
                        }
                    }
                }
                let current_mic = e.GetDefaultAudioEndpoint(eCapture, eCommunications).or_else(|_| e.GetDefaultAudioEndpoint(eCapture, eConsole)).ok();
                let mic_id = current_mic.as_ref().and_then(|d| d.GetId().ok()).map(take).unwrap_or_default();
                if mic_open.as_ref().map_or("", |o| o.1.as_str()) != mic_id {
                    if let Some(o) = mic_open.take() {
                        let _ = o.0.UnregisterControlChangeNotify(&on_volume);
                    }
                    if let Some(d) = current_mic {
                        if let Ok(v) = d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                            let _ = v.RegisterControlChangeNotify(&on_volume);
                            mic_open = Some((v, mic_id.clone()));
                        }
                    }
                }
                cached_outputs = devices_for(&e, eRender).unwrap_or_default();
                cached_inputs = devices_for(&e, eCapture).unwrap_or_default();
            }
            if let Some((v, _)) = &mic_open {
                match next {
                    Cmd::ToggleMicMute => {
                        let m = v.GetMute().is_ok_and(|m| m.as_bool());
                        let _ = v.SetMute(!m, std::ptr::null());
                    }
                    Cmd::SetMicMute(m) => {
                        let _ = v.SetMute(m, std::ptr::null());
                    }
                    _ => {}
                }
            }
            if let Some((d, v, _)) = &open {
                match &next {
                    Cmd::Volume(x) => {
                        let _ = v.SetMasterVolumeLevelScalar(x.clamp(0.0, 1.0), std::ptr::null());
                        let _ = v.SetMute(*x <= 0.001, std::ptr::null());
                    }
                    Cmd::Step(n) => {
                        let now = v.GetMasterVolumeLevelScalar().unwrap_or(0.0);
                        let x = ((now * 100.0).round() + *n as f32) / 100.0;
                        let _ = v.SetMasterVolumeLevelScalar(x.clamp(0.0, 1.0), std::ptr::null());
                        let _ = v.SetMute(x <= 0.001, std::ptr::null());
                    }
                    Cmd::ToggleMute => {
                        let m = v.GetMute().is_ok_and(|m| m.as_bool());
                        let _ = v.SetMute(!m, std::ptr::null());
                    }
                    Cmd::Session(exe, x) => {
                        let list = controls(d).unwrap_or_default();
                        let mut any = false;
                        for (_, s, _) in list.iter().filter(|c| c.2 == *exe) {
                            let _ = s.SetMasterVolume(x.clamp(0.0, 1.0), std::ptr::null());
                            let _ = s.SetMute(false, std::ptr::null());
                            any = true;
                        }
                        if !any {
                            for (c, s, p) in &list {
                                let pid = c.GetProcessId().unwrap_or(0);
                                if matches_app_session(exe, pid, p, "", "") {
                                    let _ = s.SetMasterVolume(x.clamp(0.0, 1.0), std::ptr::null());
                                    let _ = s.SetMute(false, std::ptr::null());
                                }
                            }
                        }
                    }
                    Cmd::SessionMute(exe, m) => {
                        let list = controls(d).unwrap_or_default();
                        let mut any = false;
                        for (_, s, _) in list.iter().filter(|c| c.2 == *exe) {
                            let _ = s.SetMute(*m, std::ptr::null());
                            any = true;
                        }
                        if !any {
                            for (c, s, p) in &list {
                                let pid = c.GetProcessId().unwrap_or(0);
                                if matches_app_session(exe, pid, p, "", "") {
                                    let _ = s.SetMute(*m, std::ptr::null());
                                }
                            }
                        }
                    }
                    Cmd::SessionStep { app, delta } => {
                        osd_seq = osd_seq.wrapping_add(1).max(1);
                        if let Some((matched_exe, level, muted)) = step_app_sessions(&e, d, app, *delta, call_target.as_ref()) {
                            last_osd = Some(AppVolumeOsd {
                                seq: osd_seq,
                                app: app.clone(),
                                exe: matched_exe,
                                level,
                                muted,
                                matched_app: true,
                            });
                        } else {
                            // Graceful fallback: step master volume so scrolling always responds immediately.
                            let cur = v.GetMasterVolumeLevelScalar().unwrap_or(0.0);
                            let pct = ((cur * 100.0).round() as i32 + *delta).clamp(0, 100) as u8;
                            let scalar = pct as f32 / 100.0;
                            let _ = v.SetMasterVolumeLevelScalar(scalar, std::ptr::null());
                            let _ = v.SetMute(pct == 0, std::ptr::null());
                            last_osd = Some(AppVolumeOsd {
                                seq: osd_seq,
                                app: app.clone(),
                                exe: String::new(),
                                level: pct,
                                muted: pct == 0,
                                matched_app: false,
                            });
                        }
                    }
                    _ => {}
                }
            }
            match &next {
                Cmd::Device(id) | Cmd::InputDevice(id) => {
                    if let Ok(p) = CoCreateInstance::<_, IPolicyConfig>(&POLICY, None, CLSCTX_ALL) {
                        let id = HSTRING::from(id);
                        for role in [eConsole, eMultimedia, eCommunications] {
                            let _ = p.SetDefaultEndpoint(PCWSTR(id.as_ptr()), role).ok();
                        }
                    }
                    cached_outputs = devices_for(&e, eRender).unwrap_or_default();
                    cached_inputs = devices_for(&e, eCapture).unwrap_or_default();
                }
                Cmd::CallTarget(t) => call_target = t.clone(),
                Cmd::ToggleCallMute => {
                    let _ = apply_call_mute(&e, call_target.as_ref(), comm_open.as_ref().map(|c| &c.0), None);
                }
                Cmd::SetCallMute(m) => {
                    let _ = apply_call_mute(&e, call_target.as_ref(), comm_open.as_ref().map(|c| &c.0), Some(*m));
                }
                Cmd::Watch(w) => watch = *w,
                _ => {}
            }
            let mut now = Sound {
                device: open.as_ref().map_or_else(String::new, |o| o.2.clone()),
                devices: cached_outputs.clone(),
                input_device: mic_open.as_ref().map_or_else(String::new, |o| o.1.clone()),
                input_devices: cached_inputs.clone(),
                app_osd: last_osd.clone(),
                ..Default::default()
            };
            if let Some((d, v, _)) = &open {
                now.volume = v.GetMasterVolumeLevelScalar().unwrap_or(0.0);
                now.muted = v.GetMute().is_ok_and(|m| m.as_bool());
                if watch {
                    now.sessions = sessions(d);
                }
            }
            if let Some((v, _)) = &mic_open {
                now.mic_muted = v.GetMute().is_ok_and(|m| m.as_bool());
            }
            if call_target.is_some() {
                now.call_muted = query_call_muted(&e, call_target.as_ref(), comm_open.as_ref().map(|c| &c.0));
            }
            if now != last {
                last = now.clone();
                post(now);
            }
            next = match kept.take() {
                Some(c) => c,
                None => match if watch { rx.recv_timeout(Duration::from_millis(900)) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => Cmd::Refresh,
                    Err(_) => break,
                },
            };
            // A dragged slider sends many values; only the latest matters.
            while let Ok(c) = rx.try_recv() {
                match (&next, &c) {
                    (_, Cmd::Refresh) => {}
                    (Cmd::Refresh, _) | (Cmd::Volume(_), Cmd::Volume(_)) => next = c,
                    (Cmd::Session(a, _), Cmd::Session(b, _)) if a == b => next = c,
                    (Cmd::SessionStep { app: a, delta: da }, Cmd::SessionStep { app: b, delta: db }) if a == b => {
                        next = Cmd::SessionStep { app: a.clone(), delta: da + db };
                    }
                    (Cmd::Step(a), Cmd::Step(b)) => next = Cmd::Step(a + b),
                    _ => {
                        kept = Some(c);
                        break;
                    }
                }
            }
        }
        if let Some(o) = open.take() {
            let _ = o.1.UnregisterControlChangeNotify(&on_volume);
        }
        if let Some(o) = comm_open.take() {
            let _ = o.0.UnregisterControlChangeNotify(&on_volume);
        }
        if let Some(o) = mic_open.take() {
            let _ = o.0.UnregisterControlChangeNotify(&on_volume);
        }
        let _ = e.UnregisterEndpointNotificationCallback(&on_device);
    });
    tx
}
pub const BANDS: usize = 5;
static LISTENING: AtomicU32 = AtomicU32::new(0);
static CALL_LISTENING: AtomicU32 = AtomicU32::new(0);

/// Listen to what `app` plays and report how much each band moves, about 30 times a second. `app` is the name the
/// player has in the media controls.
/// Only the levels leave this function; the sound itself is thrown away.
pub fn listen(app: String, post: Post<[f32; BANDS]>) {
    let me = LISTENING.fetch_add(1, Relaxed) + 1;
    crate::util::thread("levels", move || {
        let mut flat = true;
        while LISTENING.load(Relaxed) == me {
            // The output may change or vanish; start over with whatever is there.
            let _ = capture(me, &app, &post, &mut flat);
            if LISTENING.load(Relaxed) != me {
                break;
            }
            if !flat {
                post([0.0; BANDS]);
                flat = true;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}
pub fn stop_listening() {
    LISTENING.fetch_add(1, Relaxed);
}

fn shape_peak(raw: f32) -> f32 {
    if raw < 0.004 {
        0.0
    } else {
        (raw * 2.2).powf(0.75).clamp(0.0, 1.0)
    }
}

/// Watch real-time `You` (mic) and `Others` (call render session) levels ONLY while the Call panel
/// is open. Zero COM churn per frame, zero capture stream opened (Windows never flags Smooth as
/// using the microphone), and zero threads/polling after `stop_call_levels()`.
pub fn watch_call_levels(target: CallTarget, post: Post<CallLevels>) {
    let me = CALL_LISTENING.fetch_add(1, Relaxed) + 1;
    crate::util::thread("call-levels", move || unsafe {
        let Ok(e) = enumerator() else { return };
        let mut mic: Option<(IAudioEndpointVolume, IAudioMeterInformation)> = None;
        let mut comm: Option<IAudioEndpointVolume> = None;
        let mut render_meters: Vec<(IAudioMeterInformation, ISimpleAudioVolume)> = Vec::new();
        let mut last_refresh = Instant::now() - Duration::from_secs(10);
        let mut last_sent: Option<CallLevels> = None;
        let mut smooth_you = 0.0f32;
        let mut smooth_others = 0.0f32;

        while CALL_LISTENING.load(Relaxed) == me {
            let needs_refresh = last_refresh.elapsed() >= Duration::from_millis(1200) || mic.is_none();
            if needs_refresh {
                last_refresh = Instant::now();
                mic = e
                    .GetDefaultAudioEndpoint(eCapture, eCommunications)
                    .or_else(|_| e.GetDefaultAudioEndpoint(eCapture, eConsole))
                    .ok()
                    .and_then(|d| Some((d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()?, d.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).ok()?)));
                comm = e
                    .GetDefaultAudioEndpoint(eRender, eCommunications)
                    .or_else(|_| e.GetDefaultAudioEndpoint(eRender, eMultimedia))
                    .ok()
                    .and_then(|d| d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok());
                render_meters = call_render_sessions(&e, &target)
                    .into_iter()
                    .filter_map(|(c, v)| Some((c.cast::<IAudioMeterInformation>().ok()?, v)))
                    .collect();
            }

            let mut failed = false;
            let (raw_you, mic_muted) = match &mic {
                Some((vol, meter)) => {
                    let muted = match vol.GetMute() {
                        Ok(m) => m.as_bool(),
                        Err(_) => {
                            failed = true;
                            false
                        }
                    };
                    let peak = if muted {
                        0.0
                    } else {
                        match meter.GetPeakValue() {
                            Ok(p) => shape_peak(p),
                            Err(_) => {
                                failed = true;
                                0.0
                            }
                        }
                    };
                    (peak, muted)
                }
                None => (0.0, false),
            };

            let (raw_others, call_muted) = if !render_meters.is_empty() {
                let mut all_muted = true;
                let mut max_p = 0.0f32;
                for (meter, vol) in &render_meters {
                    let m = vol.GetMute().is_ok_and(|b| b.as_bool());
                    all_muted &= m;
                    if !m {
                        match meter.GetPeakValue() {
                            Ok(p) => max_p = max_p.max(p),
                            Err(_) => failed = true,
                        }
                    }
                }
                (if all_muted { 0.0 } else { shape_peak(max_p) }, all_muted)
            } else {
                let m = comm.as_ref().is_some_and(|v| v.GetMute().is_ok_and(|b| b.as_bool()));
                (0.0, m)
            };

            if failed {
                mic = None;
                render_meters.clear();
            }

            smooth_you = if raw_you > smooth_you {
                smooth_you + (raw_you - smooth_you) * 0.72
            } else {
                smooth_you * 0.68 + raw_you * 0.32
            };
            if smooth_you < 0.005 {
                smooth_you = 0.0;
            }
            smooth_others = if raw_others > smooth_others {
                smooth_others + (raw_others - smooth_others) * 0.72
            } else {
                smooth_others * 0.68 + raw_others * 0.32
            };
            if smooth_others < 0.005 {
                smooth_others = 0.0;
            }

            let cur = CallLevels { you: smooth_you, others: smooth_others, mic_muted, call_muted };
            let changed = last_sent.is_none_or(|prev| {
                prev.mic_muted != cur.mic_muted
                    || prev.call_muted != cur.call_muted
                    || (prev.you - cur.you).abs() > 0.008
                    || (prev.others - cur.others).abs() > 0.008
                    || (cur.you == 0.0 && prev.you != 0.0)
                    || (cur.others == 0.0 && prev.others != 0.0)
            });
            if changed && CALL_LISTENING.load(Relaxed) == me {
                last_sent = Some(cur);
                post(cur);
            }
            std::thread::sleep(Duration::from_millis(33));
        }
    });
}

/// Stop polling call audio levels immediately (zero background CPU/polling when closed).
pub fn stop_call_levels() {
    CALL_LISTENING.fetch_add(1, Relaxed);
}

/// Passively read the default microphone meter (`IAudioMeterInformation`) without opening a capture
/// stream (so Windows never flags Smooth as a microphone user), driving a 5-bar call waveform.
pub fn listen_mic(post: Post<[f32; BANDS]>) {
    let me = LISTENING.fetch_add(1, Relaxed) + 1;
    crate::util::thread("mic-levels", move || unsafe {
        let Ok(e) = enumerator() else { return };
        let mut cached: Option<(IAudioEndpointVolume, IAudioMeterInformation)> = None;
        let mut last_refresh = Instant::now() - Duration::from_secs(10);
        let mut phase = 0.0f32;
        let mut smooth = [0.0f32; BANDS];
        while LISTENING.load(Relaxed) == me {
            if cached.is_none() || last_refresh.elapsed() >= Duration::from_millis(1500) {
                last_refresh = Instant::now();
                cached = e
                    .GetDefaultAudioEndpoint(eCapture, eCommunications)
                    .or_else(|_| e.GetDefaultAudioEndpoint(eCapture, eConsole))
                    .ok()
                    .and_then(|dev| Some((dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()?, dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).ok()?)));
            }
            let (level, muted) = match &cached {
                Some((vol, meter)) => {
                    let muted = vol.GetMute().is_ok_and(|m| m.as_bool());
                    let p = if muted {
                        0.0
                    } else {
                        match meter.GetPeakValue() {
                            Ok(v) => v,
                            Err(_) => {
                                cached = None;
                                0.0
                            }
                        }
                    };
                    (p, muted)
                }
                None => (0.0, false),
            };
            phase += 0.34;
            for (i, s) in smooth.iter_mut().enumerate() {
                let target = if muted {
                    0.0
                } else {
                    let env = [0.62, 0.88, 1.0, 0.84, 0.58][i];
                    let ripple = 0.5 + 0.5 * (phase * (1.0 + i as f32 * 0.23) + i as f32 * 1.15).sin();
                    let voice = (level * 3.8).clamp(0.0, 1.0);
                    ((0.14 + 0.16 * ripple + voice * (0.55 + 0.45 * ripple)) * env).clamp(0.08, 1.0)
                };
                *s = if target > *s { *s + (target - *s) * 0.65 } else { *s * 0.72 + target * 0.28 };
            }
            if LISTENING.load(Relaxed) == me {
                post(smooth);
            }
            std::thread::sleep(Duration::from_millis(42));
        }
    });
}

/// The output that `app` plays on. Many players hide behind a name that says nothing, and then it is the usual output,
/// or the loudest one if the usual one is silent.
fn output_of(e: &IMMDeviceEnumerator, app: &str) -> Result<IMMDevice> {
    unsafe {
        let usual = e.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let all = e.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        if all.GetCount()? < 2 {
            return Ok(usual);
        }
        let mut best = (rank(app, &sessions(&usual), peak(&usual), true), usual);
        for d in (0..all.GetCount()?).filter_map(|i| all.Item(i).ok()) {
            let r = rank(app, &sessions(&d), peak(&d), false);
            if r > best.0 {
                best = (r, d);
            }
        }
        Ok(best.1)
    }
}
fn peak(d: &IMMDevice) -> f32 {
    unsafe { d.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).and_then(|m| m.GetPeakValue()).unwrap_or(0.0) }
}
/// The player itself, then the usual output with any sound at all, then the loudest.
fn rank(app: &str, playing: &[Session], peak: f32, usual: bool) -> (bool, bool, f32) {
    let app = app.to_lowercase();
    let its = |s: &Session| {
        let stem = std::path::Path::new(&s.exe).file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        s.playing && stem.len() > 2 && app.contains(&stem)
    };
    (playing.iter().any(its), usual && peak > 0.0, peak)
}

const N: usize = 1024;
fn capture(me: u32, app: &str, post: &Post<[f32; BANDS]>, flat: &mut bool) -> Result<()> {
    unsafe {
        let e = enumerator()?;
        let d = output_of(&e, app)?;
        let here = take(d.GetId()?);
        let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let f = c.GetMixFormat()?;
        let (channels, rate, bits) = ((*f).nChannels as usize, (*f).nSamplesPerSec as f32, (*f).wBitsPerSample);
        let r = c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, f, None);
        CoTaskMemFree(Some(f as _));
        r?;
        // The shared mix is always 32-bit float.
        if bits != 32 || channels == 0 {
            return Ok(());
        }
        let cap: IAudioCaptureClient = c.GetService()?;
        c.Start()?;
        let mut ring = vec![0f32; N];
        let mut at = 0;
        let mut dance = Dance::default();
        while LISTENING.load(Relaxed) == me {
            std::thread::sleep(Duration::from_millis(33));
            if LISTENING.load(Relaxed) != me {
                break;
            }
            let mut any = false;
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                cap.GetBuffer(&mut p, &mut n, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null();
                for i in 0..n as usize {
                    let s = if silent { 0.0 } else { (0..channels).map(|k| *(p as *const f32).add(i * channels + k)).sum::<f32>() / channels as f32 };
                    ring[at] = s;
                    at = (at + 1) % N;
                }
                any |= n > 0 && !silent;
                cap.ReleaseBuffer(n)?;
            }
            if let Some(levels) = dance.step(if any { bands(&ring, at, rate) } else { [SILENCE; BANDS] }) {
                if LISTENING.load(Relaxed) == me {
                    *flat = levels == [0.0; BANDS];
                    post(levels);
                }
            }
            // Nothing to hear for two seconds: is it playing somewhere else by now?
            if dance.quiet > 0 && dance.quiet % 60 == 0 && take(output_of(&e, app)?.GetId()?) != here {
                break;
            }
        }
        c.Stop()
    }
}

const SILENCE: f32 = -120.0;
/// How far below its loudest moments a band can drop before its bar lies flat, in dB. Music as it is sold today stays
/// within a few dB, so measured against full scale the bars would hardly move.
const SPAN: f32 = 22.0;
/// Anything whose peaks are lower than this is shown as quiet, not blown up.
const FAINT: f32 = -38.0;

/// Turns loudness into the height of the bars.
struct Dance {
    /// The loudest each band has been lately.
    top: [f32; BANDS],
    out: [f32; BANDS],
    quiet: u32,
}
impl Default for Dance {
    fn default() -> Dance {
        Dance { top: [FAINT; BANDS], out: [0.0; BANDS], quiet: 0 }
    }
}
impl Dance {
    /// Called about 30 times a second. `None`: still flat, nothing new to show.
    fn step(&mut self, db: [f32; BANDS]) -> Option<[f32; BANDS]> {
        for (t, db) in self.top.iter_mut().zip(db) {
            // It takes some ten seconds to get used to a quieter song.
            *t = (*t - 0.1).max(db).max(FAINT);
        }
        let loudest = self.top.iter().copied().fold(FAINT, f32::max);
        for ((o, db), t) in self.out.iter_mut().zip(db).zip(self.top) {
            // Mostly against its own peaks, and a little against the loudest band, so that a deep voice still looks deep.
            let top = t * 0.8 + loudest * 0.2;
            let now = ((db - top) / SPAN + 1.0).clamp(0.0, 1.0);
            // Up at once, down gently.
            *o = if now > *o { *o + (now - *o) * 0.65 } else { *o * 0.7 + now * 0.3 };
        }
        if self.out.iter().all(|v| *v < 0.01) {
            self.out = [0.0; BANDS];
            self.quiet = self.quiet.saturating_add(1);
        } else {
            self.quiet = 0;
        }
        (self.quiet <= 1).then_some(self.out)
    }
}

/// Loudness of five bands in dB, from the last `N` samples.
fn bands(ring: &[f32], at: usize, rate: f32) -> [f32; BANDS] {
    let mut re: Vec<f32> = (0..N).map(|i| ring[(at + i) % N] * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos())).collect();
    let mut im = vec![0f32; N];
    fft(&mut re, &mut im);
    const EDGES: [f32; BANDS + 1] = [50.0, 160.0, 400.0, 1000.0, 3000.0, 10000.0];
    std::array::from_fn(|b| {
        let i = |hz: f32| ((hz * N as f32 / rate) as usize).clamp(1, N / 2 - 1);
        let (lo, hi) = (i(EDGES[b]), i(EDGES[b + 1]).max(i(EDGES[b]) + 1));
        let peak = (lo..hi).map(|k| re[k].hypot(im[k])).fold(0.0, f32::max) / (N as f32 / 4.0);
        // Music gets quieter towards the treble; lift it so that all bars dance.
        20.0 * (peak * (1.0 + b as f32 * 0.9)).max(1e-6).log10()
    })
}
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let (ws, wc) = (-std::f32::consts::TAU / len as f32).sin_cos();
        for s in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in s..s + len / 2 {
                let m = k + len / 2;
                let (tr, ti) = (re[m] * cr - im[m] * ci, re[m] * ci + im[m] * cr);
                (re[m], im[m]) = (re[k] - tr, im[k] - ti);
                re[k] += tr;
                im[k] += ti;
                (cr, ci) = (cr * wc - ci * ws, cr * ws + ci * wc);
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_tone_lights_up_its_band() {
        for (hz, band) in [(90.0, 0), (250.0, 1), (700.0, 2), (2000.0, 3), (6000.0, 4)] {
            let ring: Vec<f32> = (0..N).map(|i| (std::f32::consts::TAU * hz * i as f32 / 48000.0).sin() * 0.5).collect();
            let b = bands(&ring, 0, 48000.0);
            let top = (0..BANDS).max_by(|x, y| b[*x].total_cmp(&b[*y])).unwrap();
            assert_eq!(top, band, "{hz} Hz: {b:?}");
        }
        assert!(bands(&vec![0.0; N], 0, 48000.0).iter().all(|db| *db < SILENCE + 1.0));
    }
    #[test]
    fn silence_settles_to_exact_zero_and_goes_idle() {
        let mut d = Dance { out: [0.8, 0.6, 0.9, 0.4, 0.5], ..Default::default() };
        let sent: Vec<_> = (0..40).filter_map(|_| d.step([SILENCE; BANDS])).collect();
        assert_eq!(sent.last().copied(), Some([0.0; BANDS]));
        assert_eq!(d.step([SILENCE; BANDS]), None);
    }
    #[test]
    fn the_bars_move_as_much_in_a_quiet_song_as_in_a_loud_one() {
        // A beat twice a second that falls by 12 dB in between, after the bars got used to a loud one.
        let swing = |level: f32| {
            let mut d = Dance { top: [0.0; BANDS], ..Default::default() };
            let heights: Vec<f32> = (0..900).filter_map(|i| d.step([level - (i % 15) as f32 * 0.8; BANDS])).skip(600).map(|v| v[0]).collect();
            heights.iter().copied().fold(0.0, f32::max) - heights.iter().copied().fold(1.0, f32::min)
        };
        let (loud, quiet) = (swing(-6.0), swing(-26.0));
        assert!(loud > 0.25 && (loud - quiet).abs() < 0.05, "{loud} {quiet}");
        // But a whisper stays a whisper.
        let mut d = Dance::default();
        let v = (0..90).filter_map(|_| d.step([-55.0; BANDS])).last().unwrap();
        assert!(v[0] < 0.3, "{v:?}");
    }
    #[test]
    fn the_player_decides_which_output() {
        let s = |exe: &str, playing| Session { exe: exe.into(), volume: 1.0, muted: false, playing };
        let spotify = [s(r"C:\Apps\Spotify\Spotify.exe", true)];
        let game = [s(r"C:\Games\game.exe", true)];
        let app = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify";
        assert!(rank(app, &spotify, 0.1, false) > rank(app, &game, 0.9, true));
        // Paused there, or a name that says nothing.
        assert!(rank(app, &[s("Spotify.exe", false)], 0.0, false) < rank(app, &game, 0.9, true));
        assert!(rank("308046B0AF4A39CB", &spotify, 0.9, false) < rank("308046B0AF4A39CB", &game, 0.1, true));
        assert!(rank("308046B0AF4A39CB", &spotify, 0.9, false) > rank("308046B0AF4A39CB", &[], 0.0, true));
    }
    #[test]
    fn call_session_matching_handles_xbox_electron_and_excludes_music() {
        let xbox = CallTarget {
            pid: 100,
            exe: r"C:\Program Files\WindowsApps\Microsoft.XboxGamingOverlay_7.0\GameBar.exe".into(),
            aumid: "Microsoft.XboxGamingOverlay_8wekyb3d8bbwe!App".into(),
        };
        assert!(matches_call_session(&xbox, 200, r"C:\Program Files\WindowsApps\Microsoft.XboxGamingOverlay_7.0\GameBarFTServer.exe", "", ""));
        assert!(matches_call_session(&xbox, 300, r"C:\Program Files\WindowsApps\Microsoft.GamingApp_27\XboxPcApp.exe", "", ""));
        assert!(!matches_call_session(&xbox, 400, r"C:\Apps\Spotify\Spotify.exe", "", ""));

        let discord = CallTarget {
            pid: 500,
            exe: r"C:\Users\Ada\AppData\Local\Discord\app-1.0\Discord.exe".into(),
            aumid: String::new(),
        };
        assert!(matches_call_session(&discord, 501, r"C:\Users\Ada\AppData\Local\Discord\app-1.0\Discord.exe", "", ""));
        assert!(!matches_call_session(&discord, 502, r"C:\Apps\Spotify\Spotify.exe", "", ""));
    }
    #[test]
    fn peak_shaping_gates_silence_and_clamps() {
        assert_eq!(shape_peak(0.0), 0.0);
        assert_eq!(shape_peak(0.002), 0.0);
        assert!(shape_peak(0.15) > 0.3 && shape_peak(0.15) < 0.7);
        assert_eq!(shape_peak(1.0), 1.0);
    }
    #[test]
    fn device_parts_splits_friendly_name_with_nested_parens() {
        let d = |n: &str| Device { id: String::new(), name: n.into(), headphones: false };
        assert_eq!(d("CABLE Output (VB-Audio Virtual Cable)").parts(), ("CABLE Output", "VB-Audio Virtual Cable"));
        assert_eq!(d("Speakers (Realtek(R) Audio)").parts(), ("Speakers", "Realtek(R) Audio"));
        assert_eq!(d("USB Microphone").parts(), ("USB Microphone", ""));
    }
    #[test]
    fn app_session_matching_handles_steam_browsers_discord_yapfast_and_uwp() {
        // Steam plays audio via steamwebhelper.exe!
        assert!(matches_app_session(
            r"C:\Program Files (x86)\Steam\steam.exe",
            10,
            r"C:\Program Files (x86)\Steam\bin\cef\cef.win7x64\steamwebhelper.exe",
            "",
            ""
        ));
        // Browser SMTC IDs match live browser processes.
        assert!(matches_app_session("BraveNightly", 20, r"C:\Program Files\BraveSoftware\Brave-Browser-Nightly\Application\brave.exe", "", ""));
        assert!(matches_app_session("308046B0AF4A39CB", 21, r"C:\Program Files\Mozilla Firefox\firefox.exe", "", ""));
        assert!(matches_app_session("MSEdge", 22, r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", "", ""));
        // Discord / Yapfast / Spotify UWP
        assert!(matches_app_session("com.squirrel.Discord.Discord", 30, r"C:\Users\Me\AppData\Local\Discord\app-1.0\Discord.exe", "", ""));
        assert!(matches_app_session("yapfast", 31, r"C:\Users\Me\AppData\Local\Yapfast\yapfast.exe", "", ""));
        assert!(matches_app_session(
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            32,
            r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.2\Spotify.exe",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            ""
        ));
        // Unrelated apps must never cross-match.
        assert!(!matches_app_session("BraveNightly", 40, r"C:\Apps\Spotify\Spotify.exe", "", ""));
        assert!(!matches_app_session("yapfast", 41, r"C:\Windows\System32\notepad.exe", "", ""));
    }
}
