//! Lazy-allocated WASAPI real-time Voice Engine:
//! - Captures chosen microphone via WASAPI shared event/timer capture
//! - Processes through `VoiceDspChain` (lock-free live parameter swap mid-call!)
//! - Optionally captures 1 running app via Win11 WASAPI Process Loopback (`ActivateAudioInterfaceAsync`
//!   with `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS`) and mixes it at independent gain
//! - Outputs to chosen Virtual Audio Output (VB-Cable / Virtual Audio Cable / VoxMix/Coda)
//!   AND optional Monitor (sidetone) headphones/speakers at independent gain
//! - Zero memory / zero audio threads when stopped; `stop()` joins cleanly and calls `util::trim_memory()`.
use super::dsp::{VoiceDspChain, VoiceDspParams};
use std::collections::{HashMap, VecDeque};
use std::mem::{size_of, ManuallyDrop};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::{implement, Interface, HSTRING, PCWSTR, Result as WinResult};
use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, E_FAIL, HANDLE, PROPERTYKEY, S_OK, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, ActivateAudioInterfaceAsync, AudioSessionStateActive,
    AudioSessionStateInactive, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioCaptureClient, IAudioClient, IAudioRenderClient, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, DEVICE_STATE_ACTIVE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX, WAVE_FORMAT_PCM,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IAgileObject,
    IAgileObject_Impl, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    GetCurrentProcessId, SetEvent, WaitForSingleObject,
};
use windows::Win32::System::Variant::VT_BLOB;

const ENGINE_SR: u32 = 48_000;
const CHUNK_FRAMES: usize = 480; // 10 ms at 48 kHz

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_input: bool,
    pub is_default: bool,
    pub is_virtual: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutableApp {
    pub pid: u32,
    pub exe: String,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoiceRouteConfig {
    pub input_device_id: String,
    pub virtual_output_id: String,
    pub monitor_device_id: String,
    pub monitor_on: bool,
    pub monitor_gain: f32,
    pub routed_app_exe: Option<String>,
    pub routed_app_gain: f32,
    pub dsp: VoiceDspParams,
}

impl Default for VoiceRouteConfig {
    fn default() -> Self {
        Self {
            input_device_id: String::new(),
            virtual_output_id: String::new(),
            monitor_device_id: String::new(),
            monitor_on: false,
            monitor_gain: 0.75,
            routed_app_exe: None,
            routed_app_gain: 0.80,
            dsp: VoiceDspParams::clean_studio(),
        }
    }
}

/// Lock-free live meter readings polled ONLY while the Voice Mixer UI is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceMeters {
    pub in_db: f32,
    pub out_db: f32,
    pub gr_db: f32,
    pub gate_open: bool,
    pub running: bool,
    pub routed_app_active: bool,
}

impl Default for VoiceMeters {
    fn default() -> Self {
        Self {
            in_db: -90.0,
            out_db: -90.0,
            gr_db: 0.0,
            gate_open: false,
            running: false,
            routed_app_active: false,
        }
    }
}

struct AtomicMeters {
    in_db_bits: AtomicU32,
    out_db_bits: AtomicU32,
    gr_db_bits: AtomicU32,
    gate_open: AtomicBool,
    running: AtomicBool,
    routed_app_active: AtomicBool,
}

impl Default for AtomicMeters {
    fn default() -> Self {
        Self {
            in_db_bits: AtomicU32::new((-90.0f32).to_bits()),
            out_db_bits: AtomicU32::new((-90.0f32).to_bits()),
            gr_db_bits: AtomicU32::new(0.0f32.to_bits()),
            gate_open: AtomicBool::new(false),
            running: AtomicBool::new(false),
            routed_app_active: AtomicBool::new(false),
        }
    }
}

impl AtomicMeters {
    fn store(&self, m: VoiceMeters) {
        self.in_db_bits.store(m.in_db.to_bits(), Ordering::Relaxed);
        self.out_db_bits.store(m.out_db.to_bits(), Ordering::Relaxed);
        self.gr_db_bits.store(m.gr_db.to_bits(), Ordering::Relaxed);
        self.gate_open.store(m.gate_open, Ordering::Relaxed);
        self.running.store(m.running, Ordering::Relaxed);
        self.routed_app_active.store(m.routed_app_active, Ordering::Relaxed);
    }

    fn load(&self) -> VoiceMeters {
        VoiceMeters {
            in_db: f32::from_bits(self.in_db_bits.load(Ordering::Relaxed)),
            out_db: f32::from_bits(self.out_db_bits.load(Ordering::Relaxed)),
            gr_db: f32::from_bits(self.gr_db_bits.load(Ordering::Relaxed)),
            gate_open: self.gate_open.load(Ordering::Relaxed),
            running: self.running.load(Ordering::Relaxed),
            routed_app_active: self.routed_app_active.load(Ordering::Relaxed),
        }
    }
}

/// Detect known virtual audio cable/driver endpoints (VB-Cable, VoiceMeeter, VoxMix/Coda, Virtual).
pub fn is_virtual_audio_device(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    [
        "cable input",
        "cable output",
        "vb-audio",
        "voicemeeter",
        "virtual audio",
        "virtual cable",
        "voxmix",
        "coda virtual",
        "lumo virtual",
    ]
    .iter()
    .any(|k| low.contains(k))
}

fn friendly_name_key() -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: DEVPKEY_Device_FriendlyName.fmtid,
        pid: DEVPKEY_Device_FriendlyName.pid,
    }
}

unsafe fn device_name(dev: &IMMDevice) -> String {
    unsafe {
        let Ok(store) = dev.OpenPropertyStore(STGM_READ) else { return "Audio Device".into() };
        let Ok(prop) = store.GetValue(&friendly_name_key()) else { return "Audio Device".into() };
        let s = prop.to_string();
        if s.trim().is_empty() { "Audio Device".into() } else { s }
    }
}

/// Enumerate active Windows WASAPI capture (microphones) and render (outputs + virtual cables) devices.
pub fn enumerate_devices() -> Vec<AudioDevice> {
    let mut out = Vec::new();
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) {
            for (flow, is_input) in [(eCapture, true), (eRender, false)] {
                let default_id = enumerator
                    .GetDefaultAudioEndpoint(flow, eConsole)
                    .ok()
                    .and_then(|d| d.GetId().ok())
                    .and_then(|pw| {
                        let s = pw.to_string().ok();
                        CoTaskMemFree(Some(pw.0 as *const _));
                        s
                    });
                let Ok(col) = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { continue };
                for i in 0..col.GetCount().unwrap_or(0) {
                    let Ok(dev) = col.Item(i) else { continue };
                    let Ok(pw) = dev.GetId() else { continue };
                    let id = pw.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(pw.0 as *const _));
                    if id.is_empty() {
                        continue;
                    }
                    let name = device_name(&dev);
                    let is_default = default_id.as_deref() == Some(id.as_str());
                    let is_virtual = is_virtual_audio_device(&name);
                    out.push(AudioDevice { id, name, is_input, is_default, is_virtual });
                }
            }
        }
        if init {
            CoUninitialize();
        }
    }
    out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
    out
}

/// Enumerate currently running audio apps (active/inactive WASAPI render sessions) that can be
/// selected for single-app routing into the virtual microphone output.
pub fn enumerate_routable_apps() -> Vec<RoutableApp> {
    let mut by_exe: HashMap<String, RoutableApp> = HashMap::new();
    let self_pid = unsafe { GetCurrentProcessId() };
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) {
            if let Ok(col) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                for di in 0..col.GetCount().unwrap_or(0) {
                    let Ok(dev) = col.Item(di) else { continue };
                    let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                    let Ok(sessions) = mgr.GetSessionEnumerator() else { continue };
                    for si in 0..sessions.GetCount().unwrap_or(0) {
                        let Ok(ctrl) = sessions.GetSession(si) else { continue };
                        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else { continue };
                        if ctrl2.IsSystemSoundsSession() == S_OK {
                            continue;
                        }
                        let Ok(pid) = ctrl2.GetProcessId() else { continue };
                        if pid == 0 || pid == self_pid {
                            continue;
                        }
                        let state = ctrl2.GetState().unwrap_or(AudioSessionStateInactive);
                        let active = state == AudioSessionStateActive;
                        let Some(path) = crate::util::process_path(pid) else { continue };
                        let exe = path.rsplit('\\').next().unwrap_or(&path).to_string();
                        if exe.is_empty() || exe.eq_ignore_ascii_case("lumo.exe") {
                            continue;
                        }
                        let key = exe.to_ascii_lowercase();
                        let stem = exe.strip_suffix(".exe").or_else(|| exe.strip_suffix(".EXE")).unwrap_or(&exe);
                        let mut chars = stem.chars();
                        let clean_name = match chars.next() {
                            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                            None => exe.clone(),
                        };
                        by_exe
                            .entry(key)
                            .and_modify(|e| {
                                if active && !e.active {
                                    e.active = true;
                                    e.pid = pid;
                                }
                            })
                            .or_insert(RoutableApp { pid, exe, name: clean_name, active });
                    }
                }
            }
        }
        if init {
            CoUninitialize();
        }
    }
    let mut out: Vec<RoutableApp> = by_exe.into_values().collect();
    out.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
    out
}

/// Open VB-Audio Virtual Cable download page if the user does not have a virtual output installed yet.
pub fn open_virtual_cable_setup() -> bool {
    crate::util::open("https://vb-audio.com/Cable/")
}

// ---------------------------------------------------------------------------
// Real-Time Engine Handle (Zero RAM/Threads While Stopped!)
// ---------------------------------------------------------------------------

struct SharedControl {
    dsp: Mutex<VoiceDspParams>,
    monitor_on: AtomicBool,
    monitor_gain_bits: AtomicU32,
    routed_app_gain_bits: AtomicU32,
    dsp_rev: AtomicU32,
}

pub struct VoiceEngine {
    stop: Arc<AtomicBool>,
    meters: Arc<AtomicMeters>,
    ctrl: Arc<SharedControl>,
    worker: Option<JoinHandle<()>>,
    active_route: Option<(String, String, String, Option<String>)>,
}

impl Default for VoiceEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceEngine {
    /// Creates an inert handle (0 threads, 0 audio buffers allocated).
    pub fn new() -> Self {
        Self {
            stop: Arc::new(AtomicBool::new(true)),
            meters: Arc::new(AtomicMeters::default()),
            ctrl: Arc::new(SharedControl {
                dsp: Mutex::new(VoiceDspParams::default()),
                monitor_on: AtomicBool::new(false),
                monitor_gain_bits: AtomicU32::new(0.75f32.to_bits()),
                routed_app_gain_bits: AtomicU32::new(0.80f32.to_bits()),
                dsp_rev: AtomicU32::new(0),
            }),
            worker: None,
            active_route: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.worker.is_some() && !self.stop.load(Ordering::Relaxed)
    }

    /// Lock-free live meter snapshot (only call while Voice Mixer panel is visible).
    pub fn meters(&self) -> VoiceMeters {
        self.meters.load()
    }

    /// Live glitch-free parameter update (does NOT restart WASAPI streams!).
    pub fn update_live(&self, dsp: VoiceDspParams, monitor_on: bool, monitor_gain: f32, routed_app_gain: f32) {
        if let Ok(mut g) = self.ctrl.dsp.lock() {
            *g = dsp;
            self.ctrl.dsp_rev.fetch_add(1, Ordering::Release);
        }
        self.ctrl.monitor_on.store(monitor_on, Ordering::Relaxed);
        self.ctrl.monitor_gain_bits.store(monitor_gain.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
        self.ctrl.routed_app_gain_bits.store(routed_app_gain.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    /// Start (or restart if devices/routed app changed) the WASAPI processing thread.
    pub fn start(&mut self, cfg: VoiceRouteConfig) {
        let route_key = (
            cfg.input_device_id.clone(),
            cfg.virtual_output_id.clone(),
            cfg.monitor_device_id.clone(),
            cfg.routed_app_exe.clone(),
        );
        self.update_live(cfg.dsp, cfg.monitor_on, cfg.monitor_gain, cfg.routed_app_gain);
        if self.is_running() && self.active_route.as_ref() == Some(&route_key) {
            return;
        }
        self.stop();

        self.stop = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&self.stop);
        let meters = Arc::clone(&self.meters);
        let ctrl = Arc::clone(&self.ctrl);
        self.active_route = Some(route_key);

        let handle = thread::Builder::new()
            .name("lumo-voice-dsp".into())
            .spawn(move || run_voice_worker(cfg, stop, meters, ctrl))
            .ok();
        self.worker = handle;
    }

    /// Stop the WASAPI engine, release all COM/audio buffers, and trim idle process RAM.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        self.active_route = None;
        self.meters.store(VoiceMeters::default());
        crate::util::trim_memory();
    }
}

impl Drop for VoiceEngine {
    fn drop(&mut self) {
        self.stop();
    }
}

// ---------------------------------------------------------------------------
// WASAPI Worker Loop (Capture + Optional Process Loopback + DSP + Dual Render)
// ---------------------------------------------------------------------------

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct LoopbackActivationHandler {
    event: HANDLE,
}

impl IAgileObject_Impl for LoopbackActivationHandler_Impl {}

impl IActivateAudioInterfaceCompletionHandler_Impl for LoopbackActivationHandler_Impl {
    fn ActivateCompleted(&self, _: windows::core::Ref<IActivateAudioInterfaceAsyncOperation>) -> WinResult<()> {
        unsafe {
            let _ = SetEvent(self.event);
        }
        Ok(())
    }
}

fn wfx_48k_stereo_f32() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: 2,
        nSamplesPerSec: ENGINE_SR,
        nAvgBytesPerSec: ENGINE_SR * 2 * 4,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

unsafe fn open_capture_48k(enumerator: &IMMDeviceEnumerator, dev_id: &str) -> Option<(IAudioClient, IAudioCaptureClient)> {
    unsafe {
        let dev = if dev_id.trim().is_empty() {
            enumerator.GetDefaultAudioEndpoint(eCapture, eConsole).ok()?
        } else {
            enumerator.GetDevice(PCWSTR(HSTRING::from(dev_id).as_ptr())).ok()?
        };
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
        let wfx = wfx_48k_stereo_f32();
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 400_000, 0, &wfx, None).ok()?;
        let cap: IAudioCaptureClient = client.GetService().ok()?;
        client.Start().ok()?;
        Some((client, cap))
    }
}

unsafe fn open_render_48k(enumerator: &IMMDeviceEnumerator, dev_id: &str) -> Option<(IAudioClient, IAudioRenderClient, u32)> {
    unsafe {
        if dev_id.trim().is_empty() {
            return None;
        }
        let dev = enumerator.GetDevice(PCWSTR(HSTRING::from(dev_id).as_ptr())).ok()?;
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
        let wfx = wfx_48k_stereo_f32();
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 400_000, 0, &wfx, None).ok()?;
        let buf_frames = client.GetBufferSize().ok()?;
        let render: IAudioRenderClient = client.GetService().ok()?;
        client.Start().ok()?;
        Some((client, render, buf_frames))
    }
}

unsafe fn open_process_loopback(pid: u32, stop: &AtomicBool) -> Option<(IAudioClient, IAudioCaptureClient)> {
    unsafe {
        let ready = CreateEventW(None, false, false, None).ok()?;
        let handler: IActivateAudioInterfaceCompletionHandler = LoopbackActivationHandler { event: ready }.into();
        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        #[repr(C)]
        struct RawBlob {
            vt: u16,
            r1: u16,
            r2: u16,
            r3: u16,
            cb_size: u32,
            pad: u32,
            ptr: *mut u8,
        }
        const _: () = assert!(size_of::<RawBlob>() == size_of::<PROPVARIANT>());
        let raw = RawBlob {
            vt: VT_BLOB.0,
            r1: 0,
            r2: 0,
            r3: 0,
            cb_size: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            pad: 0,
            ptr: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS) as *mut u8,
        };
        let prop: ManuallyDrop<PROPVARIANT> = std::mem::transmute(raw);
        let op = match ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*prop as *const PROPVARIANT),
            &handler,
        ) {
            Ok(op) => op,
            Err(_) => {
                let _ = CloseHandle(ready);
                return None;
            }
        };
        let mut ok = false;
        for _ in 0..30 {
            if stop.load(Ordering::Relaxed) {
                let _ = CloseHandle(ready);
                return None;
            }
            if WaitForSingleObject(ready, 40) == WAIT_OBJECT_0 {
                ok = true;
                break;
            }
        }
        let _ = CloseHandle(ready);
        if !ok {
            return None;
        }
        let mut hr = E_FAIL;
        let mut unk = None;
        if op.GetActivateResult(&mut hr, &mut unk).is_err() || hr != S_OK {
            return None;
        }
        let client: IAudioClient = unk?.cast().ok()?;
        let wfx = wfx_48k_stereo_f32();
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 800_000, 0, &wfx, None).ok()?;
        let cap: IAudioCaptureClient = client.GetService().ok()?;
        client.Start().ok()?;
        Some((client, cap))
    }
}

unsafe fn drain_f32_stereo(cap: &IAudioCaptureClient, q_l: &mut VecDeque<f32>, q_r: &mut VecDeque<f32>, max_q: usize) -> bool {
    unsafe {
        let mut got_audio = false;
        while let Ok(pkt) = cap.GetNextPacketSize() {
            if pkt == 0 {
                break;
            }
            let mut ptr = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            if cap.GetBuffer(&mut ptr, &mut frames, &mut flags, None, None).is_err() {
                break;
            }
            let n = frames as usize;
            if n > 0 {
                if (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || ptr.is_null() {
                    for _ in 0..n {
                        q_l.push_back(0.0);
                        q_r.push_back(0.0);
                    }
                } else {
                    got_audio = true;
                    let slice = std::slice::from_raw_parts(ptr as *const f32, n * 2);
                    for pair in slice.as_chunks::<2>().0 {
                        q_l.push_back(if pair[0].is_finite() { pair[0] } else { 0.0 });
                        q_r.push_back(if pair[1].is_finite() { pair[1] } else { 0.0 });
                    }
                }
            }
            let _ = cap.ReleaseBuffer(frames);
            if q_l.len() > max_q {
                let drop_n = q_l.len() - max_q;
                q_l.drain(..drop_n);
                q_r.drain(..drop_n);
            }
        }
        got_audio
    }
}

unsafe fn push_f32_stereo(client: &IAudioClient, render: &IAudioRenderClient, buf_frames: u32, left: &[f32], right: &[f32], gain: f32) {
    unsafe {
        let Ok(padding) = client.GetCurrentPadding() else { return };
        let avail = buf_frames.saturating_sub(padding) as usize;
        let frames = left.len().min(right.len()).min(avail);
        if frames == 0 {
            return;
        }
        let Ok(ptr) = render.GetBuffer(frames as u32) else { return };
        let out = std::slice::from_raw_parts_mut(ptr as *mut f32, frames * 2);
        for i in 0..frames {
            out[i * 2] = (left[i] * gain).clamp(-1.0, 1.0);
            out[i * 2 + 1] = (right[i] * gain).clamp(-1.0, 1.0);
        }
        let _ = render.ReleaseBuffer(frames as u32, 0);
    }
}

fn find_pid_for_exe(exe_name: &str) -> Option<u32> {
    let want = exe_name.trim().to_ascii_lowercase();
    if want.is_empty() {
        return None;
    }
    enumerate_routable_apps()
        .into_iter()
        .find(|a| a.exe.eq_ignore_ascii_case(&want) || a.name.eq_ignore_ascii_case(&want))
        .map(|a| a.pid)
}

fn run_voice_worker(cfg: VoiceRouteConfig, stop: Arc<AtomicBool>, meters: Arc<AtomicMeters>, ctrl: Arc<SharedControl>) {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mut task_idx = 0u32;
        let mmcss = AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task_idx).ok();

        let _unused = (WAVE_FORMAT_PCM, WAVE_FORMAT_EXTENSIBLE, KSDATAFORMAT_SUBTYPE_PCM, KSDATAFORMAT_SUBTYPE_IEEE_FLOAT);

        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            if let Some(h) = mmcss {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
            if com_ok {
                CoUninitialize();
            }
            return;
        };

        let Some((cap_client, cap)) = open_capture_48k(&enumerator, &cfg.input_device_id) else {
            meters.store(VoiceMeters::default());
            if let Some(h) = mmcss {
                let _ = AvRevertMmThreadCharacteristics(h);
            }
            if com_ok {
                CoUninitialize();
            }
            return;
        };

        let mut virt_out = open_render_48k(&enumerator, &cfg.virtual_output_id);
        let mon_id = if cfg.monitor_device_id.trim().is_empty() {
            enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok()
                .and_then(|d| d.GetId().ok())
                .and_then(|pw| {
                    let s = pw.to_string().ok();
                    CoTaskMemFree(Some(pw.0 as *const _));
                    s
                })
                .unwrap_or_default()
        } else {
            cfg.monitor_device_id.clone()
        };
        let mut mon_out = if !mon_id.is_empty() && mon_id != cfg.virtual_output_id {
            open_render_48k(&enumerator, &mon_id)
        } else {
            None
        };

        let mut loopback: Option<(IAudioClient, IAudioCaptureClient)> = cfg
            .routed_app_exe
            .as_deref()
            .and_then(find_pid_for_exe)
            .and_then(|pid| open_process_loopback(pid, &stop));
        let mut last_lb_retry = Instant::now();

        let mut dsp = VoiceDspChain::new(ENGINE_SR as f32);
        let mut applied_rev = u32::MAX;
        let mut mic_l: VecDeque<f32> = VecDeque::with_capacity(CHUNK_FRAMES * 6);
        let mut mic_r: VecDeque<f32> = VecDeque::with_capacity(CHUNK_FRAMES * 6);
        let mut app_l: VecDeque<f32> = VecDeque::with_capacity(CHUNK_FRAMES * 6);
        let mut app_r: VecDeque<f32> = VecDeque::with_capacity(CHUNK_FRAMES * 6);
        let mut blk_l = vec![0.0f32; CHUNK_FRAMES];
        let mut blk_r = vec![0.0f32; CHUNK_FRAMES];
        let mut mix_l = vec![0.0f32; CHUNK_FRAMES];
        let mut mix_r = vec![0.0f32; CHUNK_FRAMES];

        while !stop.load(Ordering::Acquire) {
            let rev = ctrl.dsp_rev.load(Ordering::Acquire);
            if rev != applied_rev {
                if let Ok(g) = ctrl.dsp.lock() {
                    dsp.set_params(*g);
                    applied_rev = rev;
                }
            }

            let _ = drain_f32_stereo(&cap, &mut mic_l, &mut mic_r, CHUNK_FRAMES * 6);
            let mut app_active = false;
            if let Some((_, ref lb_cap)) = loopback {
                app_active = drain_f32_stereo(lb_cap, &mut app_l, &mut app_r, CHUNK_FRAMES * 6);
            } else if let Some(exe) = cfg.routed_app_exe.as_deref() {
                if last_lb_retry.elapsed() >= Duration::from_secs(2) {
                    last_lb_retry = Instant::now();
                    if let Some(pid) = find_pid_for_exe(exe) {
                        loopback = open_process_loopback(pid, &stop);
                    }
                }
            }

            while mic_l.len() >= CHUNK_FRAMES {
                for i in 0..CHUNK_FRAMES {
                    blk_l[i] = mic_l.pop_front().unwrap_or(0.0);
                    blk_r[i] = mic_r.pop_front().unwrap_or(0.0);
                }
                let snap = dsp.process_block(&mut blk_l, &mut blk_r);

                let app_gain = f32::from_bits(ctrl.routed_app_gain_bits.load(Ordering::Relaxed));
                let has_app = app_l.len() >= CHUNK_FRAMES;
                for i in 0..CHUNK_FRAMES {
                    let (al, ar) = if has_app {
                        (app_l.pop_front().unwrap_or(0.0) * app_gain, app_r.pop_front().unwrap_or(0.0) * app_gain)
                    } else {
                        (0.0, 0.0)
                    };
                    mix_l[i] = (blk_l[i] + al).clamp(-1.0, 1.0);
                    mix_r[i] = (blk_r[i] + ar).clamp(-1.0, 1.0);
                }

                if let Some((ref cli, ref ren, bf)) = virt_out {
                    push_f32_stereo(cli, ren, bf, &mix_l, &mix_r, 1.0);
                }
                if ctrl.monitor_on.load(Ordering::Relaxed) {
                    let mon_gain = f32::from_bits(ctrl.monitor_gain_bits.load(Ordering::Relaxed));
                    if let Some((ref cli, ref ren, bf)) = mon_out {
                        push_f32_stereo(cli, ren, bf, &blk_l, &blk_r, mon_gain);
                    }
                }

                meters.store(VoiceMeters {
                    in_db: snap.in_db,
                    out_db: snap.out_db,
                    gr_db: snap.gr_db,
                    gate_open: snap.gate_open,
                    running: true,
                    routed_app_active: app_active || has_app,
                });
            }

            thread::sleep(Duration::from_millis(5));
        }

        let _ = cap_client.Stop();
        if let Some((cli, _, _)) = virt_out.take() {
            let _ = cli.Stop();
        }
        if let Some((cli, _, _)) = mon_out.take() {
            let _ = cli.Stop();
        }
        if let Some((cli, _)) = loopback.take() {
            let _ = cli.Stop();
        }
        meters.store(VoiceMeters::default());
        if let Some(h) = mmcss {
            let _ = AvRevertMmThreadCharacteristics(h);
        }
        if com_ok {
            CoUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_virtual_audio_devices_and_inactive_engine_has_zero_overhead() {
        assert!(is_virtual_audio_device("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_virtual_audio_device("VoiceMeeter Aux Input"));
        assert!(is_virtual_audio_device("VoxMix Virtual Output"));
        assert!(!is_virtual_audio_device("Realtek(R) Audio Speakers"));

        let eng = VoiceEngine::new();
        assert!(!eng.is_running());
        assert!(!eng.meters().running);
        assert_eq!(eng.meters().in_db, -90.0);
    }
}
