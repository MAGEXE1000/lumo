//! Lazy-allocated Coda / VoxMix WASAPI real-time multi-bus Voice Engine:
//! - Captures chosen microphone via WASAPI shared mode (`GetMixFormat()` native first +
//!   `StereoResampler` + multi-format decoder, falling back to `AUTOCONVERTPCM`)
//! - Processes 256-frame (5.33 ms) blocks through `VoiceDspChain` (lock-free live parameter swap!)
//! - Optionally captures 1 running app via Win11 WASAPI Process Loopback (`ActivateAudioInterfaceAsync`
//!   with `AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS`) and mixes it independently to `A1` / `B1`
//! - Outputs concurrently to up to 4 real WASAPI render buses:
//!   `A1` (Hardware Monitor 1), `A2` (Hardware Monitor 2),
//!   `B1` (Virtual Mic 1 — auto-selects `Coda Virtual Mic` / `CABLE Input`), `B2` (Virtual Mic 2)
//! - Zero memory / zero audio threads when stopped; `stop()` joins cleanly and calls `util::trim_memory()`.
use super::dsp::{VoiceDspChain, VoiceDspParams};
use std::collections::{HashMap, VecDeque};
use std::mem::{size_of, ManuallyDrop};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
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
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
    AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, DEVICE_STATE_ACTIVE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM,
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
    CreateWaitableTimerExW, GetCurrentProcessId, SetEvent, SetWaitableTimer, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
};
use windows::Win32::System::Variant::VT_BLOB;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

const ENGINE_SR: u32 = 48_000;
const CHUNK_FRAMES: usize = 256; // 5.33 ms at 48 kHz (matches VoxMix low-latency block size)
const WASAPI_BUFFER_HNS: i64 = 160_000; // 16 ms shared buffer: crisp low-latency monitor without slapback echo!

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

/// Lock-free hot-swappable live mixer parameters (updated without restarting WASAPI streams).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceLiveControls {
    pub dsp: VoiceDspParams,
    pub send_a1: bool,
    pub send_a2: bool,
    pub send_b1: bool,
    pub send_b2: bool,
    pub mic_mute: bool,
    pub mic_mono: bool,
    pub mic_pan: f32,
    pub monitor_gain: f32,
    pub routed_app_gain: f32,
    pub app_send_a1: bool,
    pub app_send_b1: bool,
    // Push-to-Talk (PTT)
    pub ptt_enabled: bool,
    pub ptt_vk: u32,
    pub ptt_release_ms: u32,
}

impl Default for VoiceLiveControls {
    fn default() -> Self {
        Self {
            dsp: VoiceDspParams::clean_studio(),
            send_a1: false,
            send_a2: false,
            send_b1: true,
            send_b2: false,
            mic_mute: false,
            mic_mono: true,
            mic_pan: 0.0,
            monitor_gain: 0.75,
            routed_app_gain: 0.80,
            app_send_a1: false,
            app_send_b1: true,
            ptt_enabled: false,
            ptt_vk: 0x56, // 'V'
            ptt_release_ms: 160,
        }
    }
}

impl VoiceLiveControls {
    pub fn from_core(cfg: &lumo_core::config::VoiceMixerConfig) -> Self {
        let mut dsp = VoiceDspParams::from_core(&cfg.dsp, cfg.input_gain_db);
        dsp.bypassed = !cfg.fx_enabled;
        Self {
            dsp,
            send_a1: cfg.send_a1,
            send_a2: cfg.send_a2,
            send_b1: cfg.send_b1,
            send_b2: cfg.send_b2,
            mic_mute: cfg.mic_mute,
            mic_mono: cfg.mic_mono,
            mic_pan: cfg.mic_pan.clamp(-1.0, 1.0),
            monitor_gain: cfg.monitor_gain.clamp(0.0, 2.0),
            routed_app_gain: cfg.routed_app_gain.clamp(0.0, 1.5),
            app_send_a1: cfg.app_send_a1,
            app_send_b1: cfg.app_send_b1,
            ptt_enabled: cfg.ptt_enabled,
            ptt_vk: cfg.ptt_vk,
            ptt_release_ms: cfg.ptt_release_ms,
        }
    }
}

/// Complete multi-bus route + live DSP configuration for `VoiceEngine::start`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VoiceRouteConfig {
    pub input_device_id: String,
    /// Hardware Output Bus A1 (Speakers / Headphones monitor; empty = default non-virtual render device).
    pub out_a1_device_id: String,
    /// Optional Hardware Output Bus A2.
    pub out_a2_device_id: String,
    /// Virtual Output Bus B1 (empty = auto-selects `Coda Virtual Mic` / `CABLE Input` if installed!).
    pub out_b1_device_id: String,
    /// Optional Virtual Output Bus B2.
    pub out_b2_device_id: String,
    pub routed_app_exe: Option<String>,
    pub live: VoiceLiveControls,
}

impl VoiceRouteConfig {
    pub fn from_core(cfg: &lumo_core::config::VoiceMixerConfig) -> Self {
        Self {
            input_device_id: cfg.input_device.clone(),
            out_a1_device_id: cfg.out_a1_device.clone(),
            out_a2_device_id: cfg.out_a2_device.clone(),
            out_b1_device_id: cfg.out_b1_device.clone(),
            out_b2_device_id: cfg.out_b2_device.clone(),
            routed_app_exe: cfg.routed_app.clone(),
            live: VoiceLiveControls::from_core(cfg),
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
    /// Live Push-to-Talk open state (for UI indicator glow!).
    pub ptt_active: bool,
    /// Live open status for `[A1, A2, B1, B2]` output buses.
    pub bus_active: [bool; 4],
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
            ptt_active: false,
            bus_active: [false; 4],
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
    ptt_active: AtomicBool,
    bus_mask: AtomicU8,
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
            ptt_active: AtomicBool::new(false),
            bus_mask: AtomicU8::new(0),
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
        self.ptt_active.store(m.ptt_active, Ordering::Relaxed);
        let mask = (m.bus_active[0] as u8)
            | ((m.bus_active[1] as u8) << 1)
            | ((m.bus_active[2] as u8) << 2)
            | ((m.bus_active[3] as u8) << 3);
        self.bus_mask.store(mask, Ordering::Relaxed);
    }

    fn load(&self) -> VoiceMeters {
        let mask = self.bus_mask.load(Ordering::Relaxed);
        VoiceMeters {
            in_db: f32::from_bits(self.in_db_bits.load(Ordering::Relaxed)),
            out_db: f32::from_bits(self.out_db_bits.load(Ordering::Relaxed)),
            gr_db: f32::from_bits(self.gr_db_bits.load(Ordering::Relaxed)),
            gate_open: self.gate_open.load(Ordering::Relaxed),
            running: self.running.load(Ordering::Relaxed),
            routed_app_active: self.routed_app_active.load(Ordering::Relaxed),
            ptt_active: self.ptt_active.load(Ordering::Relaxed),
            bus_active: [
                (mask & 1) != 0,
                (mask & 2) != 0,
                (mask & 4) != 0,
                (mask & 8) != 0,
            ],
        }
    }
}

/// Clickless Push-to-Talk gate with configurable release-tail hold and 12 ms gain ramp.
#[derive(Clone, Debug)]
pub struct PttGate {
    sr: f32,
    gain: f32,
    tail_samples: u32,
    active: bool,
}

impl PttGate {
    pub fn new(sample_rate: f32) -> Self {
        Self { sr: sample_rate.max(8000.0), gain: 1.0, tail_samples: 0, active: false }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Process a stereo block in-place given current `ptt_enabled`, `key_held`, and `release_ms`.
    pub fn process_block(&mut self, left: &mut [f32], right: &mut [f32], ptt_enabled: bool, key_held: bool, release_ms: u32) {
        let len = left.len().min(right.len());
        if !ptt_enabled {
            self.active = false;
            self.tail_samples = 0;
            self.gain = 1.0;
            return;
        }
        let hold_total = ((release_ms.min(2000) as f32 * 0.001) * self.sr) as u32;
        if key_held {
            self.tail_samples = hold_total;
        }
        // 12 ms clickless linear ramp step per sample
        let ramp_step = 1.0 / (0.012 * self.sr).max(1.0);
        for i in 0..len {
            let open = if key_held {
                true
            } else if self.tail_samples > 0 {
                self.tail_samples -= 1;
                true
            } else {
                false
            };
            let target = if open { 1.0 } else { 0.0 };
            if self.gain < target {
                self.gain = (self.gain + ramp_step).min(1.0);
            } else if self.gain > target {
                self.gain = (self.gain - ramp_step).max(0.0);
            }
            left[i] *= self.gain;
            right[i] *= self.gain;
        }
        self.active = key_held || self.tail_samples > 0 || self.gain > 0.02;
    }
}

/// Detect virtual audio cable/driver endpoints (`Coda Virtual Mic`, `Coda`, `VB-Audio`, `CABLE Input`,
/// `VoiceMeeter`, `VoxMix`, `Lumo Virtual`, `Virtual`).
pub fn is_virtual_audio_device(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    [
        "coda virtual",
        "coda",
        "cable input",
        "cable output",
        "vb-audio",
        "voicemeeter",
        "virtual audio",
        "virtual cable",
        "virtual mic",
        "voxmix",
        "lumo virtual",
        "virtual",
    ]
    .iter()
    .any(|k| low.contains(k))
}

/// Pick the best installed virtual render endpoint for `B1` (`Coda Virtual Mic` -> `Lumo/VoxMix` ->
/// `CABLE Input` -> `VoiceMeeter` -> any virtual render endpoint).
pub fn preferred_virtual_output(devices: &[AudioDevice]) -> Option<&AudioDevice> {
    let priority = |name: &str| -> u8 {
        let low = name.to_ascii_lowercase();
        if low.contains("coda virtual") || low.contains("coda") {
            0
        } else if low.contains("lumo virtual") || low.contains("voxmix") {
            1
        } else if low.contains("cable input") || low.contains("vb-audio") {
            2
        } else if low.contains("voicemeeter") {
            3
        } else {
            4
        }
    };
    devices
        .iter()
        .filter(|d| !d.is_input && d.is_virtual)
        .min_by_key(|d| (priority(&d.name), d.name.to_ascii_lowercase()))
}

/// Pick the default hardware (non-virtual) playback endpoint for `A1`.
pub fn default_hardware_output(devices: &[AudioDevice]) -> Option<&AudioDevice> {
    devices
        .iter()
        .find(|d| !d.is_input && !d.is_virtual && d.is_default)
        .or_else(|| devices.iter().find(|d| !d.is_input && !d.is_virtual))
}

/// Pick the default capture (microphone) endpoint.
pub fn default_capture_device(devices: &[AudioDevice]) -> Option<&AudioDevice> {
    devices
        .iter()
        .find(|d| d.is_input && d.is_default)
        .or_else(|| devices.iter().find(|d| d.is_input))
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

/// Enumerate active Windows WASAPI capture (microphones) and render (hardware + virtual outputs) devices.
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
// Stateful Stereo Linear Resampler + Multi-Format WASAPI Codec (from VoxMix)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SampleEncoding {
    Float32,
    Pcm16,
    Pcm24In32,
    Pcm32,
}

#[derive(Clone, Copy, Debug)]
struct ParsedWaveFormat {
    sample_rate: u32,
    channels: usize,
    encoding: SampleEncoding,
}

#[inline]
fn extract_stereo(frame: &[f32]) -> (f32, f32) {
    match frame.len() {
        0 => (0.0, 0.0),
        1 => (frame[0], frame[0]),
        _ => (frame[0], frame[1]),
    }
}

#[derive(Clone, Debug)]
struct StereoResampler {
    in_rate: f64,
    out_rate: f64,
    step: f64,
    phase: f64,
    prev_l: f32,
    prev_r: f32,
    has_prev: bool,
}

impl StereoResampler {
    fn new(in_rate: u32, out_rate: u32) -> Self {
        let in_r = in_rate.max(1000) as f64;
        let out_r = out_rate.max(1000) as f64;
        Self {
            in_rate: in_r,
            out_rate: out_r,
            step: in_r / out_r,
            phase: 0.0,
            prev_l: 0.0,
            prev_r: 0.0,
            has_prev: false,
        }
    }

    fn is_passthrough(&self) -> bool {
        (self.in_rate - self.out_rate).abs() < 0.5
    }

    fn process_interleaved(&mut self, input: &[f32], channels: usize, out: &mut Vec<f32>) {
        if channels == 0 || input.len() < channels {
            return;
        }
        let frames = input.len() / channels;
        if self.is_passthrough() {
            out.reserve(frames * 2);
            for f in 0..frames {
                let b = f * channels;
                let (l, r) = extract_stereo(&input[b..b + channels]);
                out.push(l);
                out.push(r);
            }
            if frames > 0 {
                let b = (frames - 1) * channels;
                let (l, r) = extract_stereo(&input[b..b + channels]);
                self.prev_l = l;
                self.prev_r = r;
                self.has_prev = true;
            }
            return;
        }

        let est = ((frames as f64 / self.step) as usize + 4) * 2;
        out.reserve(est);

        let (prev_l, prev_r) = if self.has_prev {
            (self.prev_l, self.prev_r)
        } else {
            extract_stereo(&input[0..channels])
        };

        while self.phase < (frames as f64) {
            let idx = self.phase.floor() as isize;
            let frac = (self.phase - idx as f64) as f32;
            let (s0_l, s0_r) = if idx < 0 {
                (prev_l, prev_r)
            } else {
                let b = (idx as usize) * channels;
                extract_stereo(&input[b..b + channels])
            };
            let next = idx + 1;
            let (s1_l, s1_r) = if next >= frames as isize {
                let b = (frames - 1) * channels;
                extract_stereo(&input[b..b + channels])
            } else if next < 0 {
                (prev_l, prev_r)
            } else {
                let b = (next as usize) * channels;
                extract_stereo(&input[b..b + channels])
            };
            out.push(s0_l + (s1_l - s0_l) * frac);
            out.push(s0_r + (s1_r - s0_r) * frac);
            self.phase += self.step;
        }
        self.phase -= frames as f64;
        let last_b = (frames - 1) * channels;
        let (ll, lr) = extract_stereo(&input[last_b..last_b + channels]);
        self.prev_l = ll;
        self.prev_r = lr;
        self.has_prev = true;
    }
}

unsafe fn parse_wave_format(fmt_ptr: *const WAVEFORMATEX) -> Option<ParsedWaveFormat> {
    unsafe {
        if fmt_ptr.is_null() {
            return None;
        }
        let fmt = &*fmt_ptr;
        let tag = fmt.wFormatTag as u32;
        let channels = fmt.nChannels as usize;
        let sample_rate = fmt.nSamplesPerSec;
        let bits = fmt.wBitsPerSample;
        if channels == 0 || sample_rate == 0 {
            return None;
        }
        let encoding = if tag == WAVE_FORMAT_IEEE_FLOAT && bits == 32 {
            SampleEncoding::Float32
        } else if tag == WAVE_FORMAT_PCM && bits == 16 {
            SampleEncoding::Pcm16
        } else if tag == WAVE_FORMAT_PCM && bits == 32 {
            SampleEncoding::Pcm32
        } else if tag == WAVE_FORMAT_EXTENSIBLE {
            let ext = &*(fmt_ptr as *const WAVEFORMATEXTENSIBLE);
            let sub = ext.SubFormat;
            if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
                SampleEncoding::Float32
            } else if sub == KSDATAFORMAT_SUBTYPE_PCM && bits == 16 {
                SampleEncoding::Pcm16
            } else if sub == KSDATAFORMAT_SUBTYPE_PCM && bits == 32 {
                if ext.Samples.wValidBitsPerSample == 24 {
                    SampleEncoding::Pcm24In32
                } else {
                    SampleEncoding::Pcm32
                }
            } else {
                return None;
            }
        } else {
            return None;
        };
        Some(ParsedWaveFormat { sample_rate, channels, encoding })
    }
}

unsafe fn decode_wasapi_to_f32(data: *const u8, frames: usize, fmt: ParsedWaveFormat, scratch: &mut Vec<f32>) {
    unsafe {
        scratch.clear();
        let total = frames * fmt.channels;
        scratch.reserve(total);
        match fmt.encoding {
            SampleEncoding::Float32 => {
                let slice = std::slice::from_raw_parts(data as *const f32, total);
                for &s in slice {
                    scratch.push(if s.is_finite() { s } else { 0.0 });
                }
            }
            SampleEncoding::Pcm16 => {
                let slice = std::slice::from_raw_parts(data as *const i16, total);
                let scale = 1.0 / 32768.0_f32;
                for &s in slice {
                    scratch.push(s as f32 * scale);
                }
            }
            SampleEncoding::Pcm24In32 => {
                let slice = std::slice::from_raw_parts(data as *const i32, total);
                let scale = 1.0 / 2_147_483_648.0_f32;
                for &s in slice {
                    scratch.push(((s >> 8) << 8) as f32 * scale);
                }
            }
            SampleEncoding::Pcm32 => {
                let slice = std::slice::from_raw_parts(data as *const i32, total);
                let scale = 1.0 / 2_147_483_648.0_f32;
                for &s in slice {
                    scratch.push(s as f32 * scale);
                }
            }
        }
    }
}

unsafe fn encode_f32_to_wasapi(stereo: &[f32], frames: usize, out_ptr: *mut u8, fmt: ParsedWaveFormat) {
    unsafe {
        let ch = fmt.channels;
        match fmt.encoding {
            SampleEncoding::Float32 => {
                let out = std::slice::from_raw_parts_mut(out_ptr as *mut f32, frames * ch);
                for f in 0..frames {
                    let l = stereo.get(f * 2).copied().unwrap_or(0.0).clamp(-1.0, 1.0);
                    let r = stereo.get(f * 2 + 1).copied().unwrap_or(0.0).clamp(-1.0, 1.0);
                    let b = f * ch;
                    if ch == 1 {
                        out[b] = 0.5 * (l + r);
                    } else {
                        out[b] = l;
                        out[b + 1] = r;
                        for extra in 2..ch {
                            out[b + extra] = 0.0;
                        }
                    }
                }
            }
            SampleEncoding::Pcm16 => {
                let out = std::slice::from_raw_parts_mut(out_ptr as *mut i16, frames * ch);
                for f in 0..frames {
                    let l = (stereo.get(f * 2).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0) as i16;
                    let r = (stereo.get(f * 2 + 1).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0) as i16;
                    let b = f * ch;
                    if ch == 1 {
                        out[b] = ((l as i32 + r as i32) / 2) as i16;
                    } else {
                        out[b] = l;
                        out[b + 1] = r;
                        for extra in 2..ch {
                            out[b + extra] = 0;
                        }
                    }
                }
            }
            SampleEncoding::Pcm24In32 | SampleEncoding::Pcm32 => {
                let out = std::slice::from_raw_parts_mut(out_ptr as *mut i32, frames * ch);
                for f in 0..frames {
                    let l = (stereo.get(f * 2).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 2_147_483_647.0) as i32;
                    let r = (stereo.get(f * 2 + 1).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 2_147_483_647.0) as i32;
                    let b = f * ch;
                    if ch == 1 {
                        out[b] = (l / 2) + (r / 2);
                    } else {
                        out[b] = l;
                        out[b + 1] = r;
                        for extra in 2..ch {
                            out[b + extra] = 0;
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Real-Time Engine Handle (Zero RAM/Threads While Stopped!)
// ---------------------------------------------------------------------------

type RouteKey = (String, String, String, String, String, Option<String>);

struct SharedControl {
    live: Mutex<VoiceLiveControls>,
    rev: AtomicU32,
}

pub struct VoiceEngine {
    stop: Arc<AtomicBool>,
    meters: Arc<AtomicMeters>,
    ctrl: Arc<SharedControl>,
    worker: Option<JoinHandle<()>>,
    active_route: Option<RouteKey>,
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
                live: Mutex::new(VoiceLiveControls::default()),
                rev: AtomicU32::new(0),
            }),
            worker: None,
            active_route: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.worker.is_some() && !self.stop.load(Ordering::Relaxed)
    }

    /// Live lock-free Push-to-Talk indicator (for Voice Mixer UI glow).
    pub fn ptt_active(&self) -> bool {
        self.meters.ptt_active.load(Ordering::Relaxed)
    }

    /// Lock-free live meter snapshot (only call while Voice Mixer panel is visible).
    pub fn meters(&self) -> VoiceMeters {
        self.meters.load()
    }

    /// Glitch-free live parameter & bus-routing update (does NOT restart WASAPI streams!).
    pub fn update_live_controls(&self, live: VoiceLiveControls) {
        if let Ok(mut g) = self.ctrl.live.lock() {
            *g = live;
            self.ctrl.rev.fetch_add(1, Ordering::Release);
        }
    }

    /// Convenience live update directly from `lumo_core::config::VoiceMixerConfig`.
    pub fn update_from_core(&self, cfg: &lumo_core::config::VoiceMixerConfig) {
        self.update_live_controls(VoiceLiveControls::from_core(cfg));
    }

    /// Backwards-compatible live update helper.
    pub fn update_live(&self, dsp: VoiceDspParams, monitor_on: bool, monitor_gain: f32, routed_app_gain: f32) {
        if let Ok(mut g) = self.ctrl.live.lock() {
            g.dsp = dsp;
            g.send_a1 = monitor_on;
            g.monitor_gain = monitor_gain.clamp(0.0, 2.0);
            g.routed_app_gain = routed_app_gain.clamp(0.0, 1.5);
            self.ctrl.rev.fetch_add(1, Ordering::Release);
        }
    }

    /// Start (or cleanly hot-restart if device IDs or routed app changed) the WASAPI processing thread.
    pub fn start(&mut self, cfg: VoiceRouteConfig) {
        let route_key: RouteKey = (
            cfg.input_device_id.clone(),
            cfg.out_a1_device_id.clone(),
            cfg.out_a2_device_id.clone(),
            cfg.out_b1_device_id.clone(),
            cfg.out_b2_device_id.clone(),
            cfg.routed_app_exe.clone(),
        );
        self.update_live_controls(cfg.live);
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
// WASAPI Multi-Bus Streams (Native MixFormat + Resampler + Auto-Reconnect)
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

unsafe fn initialize_native_or_autoconvert(client: &IAudioClient) -> Option<ParsedWaveFormat> {
    unsafe {
        if let Ok(mix_ptr) = client.GetMixFormat() {
            let parsed = parse_wave_format(mix_ptr);
            if let Some(fmt) = parsed {
                let res = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, WASAPI_BUFFER_HNS, 0, mix_ptr, None);
                CoTaskMemFree(Some(mix_ptr as *const _));
                if res.is_ok() {
                    return Some(fmt);
                }
            } else {
                CoTaskMemFree(Some(mix_ptr as *const _));
            }
        }
        let wfx = wfx_48k_stereo_f32();
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, WASAPI_BUFFER_HNS, 0, &wfx, None).ok()?;
        Some(ParsedWaveFormat {
            sample_rate: ENGINE_SR,
            channels: 2,
            encoding: SampleEncoding::Float32,
        })
    }
}

struct CaptureStream {
    client: IAudioClient,
    cap: IAudioCaptureClient,
    fmt: ParsedWaveFormat,
    resampler: StereoResampler,
    scratch_in: Vec<f32>,
    scratch_out: Vec<f32>,
}

impl CaptureStream {
    unsafe fn open(enumerator: &IMMDeviceEnumerator, dev_id: &str) -> Option<Self> {
        unsafe {
            let dev = if dev_id.trim().is_empty() {
                let devs = enumerate_devices();
                if let Some(hw) = default_capture_device(&devs) {
                    enumerator
                        .GetDevice(PCWSTR(HSTRING::from(&hw.id).as_ptr()))
                        .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))
                        .ok()?
                } else {
                    enumerator.GetDefaultAudioEndpoint(eCapture, eConsole).ok()?
                }
            } else {
                enumerator
                    .GetDevice(PCWSTR(HSTRING::from(dev_id).as_ptr()))
                    .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))
                    .ok()?
            };
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
            let fmt = initialize_native_or_autoconvert(&client)?;
            let cap: IAudioCaptureClient = client.GetService().ok()?;
            client.Start().ok()?;
            Some(Self {
                client,
                cap,
                fmt,
                resampler: StereoResampler::new(fmt.sample_rate, ENGINE_SR),
                scratch_in: Vec::with_capacity(2048),
                scratch_out: Vec::with_capacity(2048),
            })
        }
    }

    /// Drain available capture packets into 48 kHz planar `q_l`/`q_r`. Returns `Err(())` if stream invalidated.
    unsafe fn drain(&mut self, q_l: &mut VecDeque<f32>, q_r: &mut VecDeque<f32>, max_q: usize) -> Result<bool, ()> {
        unsafe {
            let mut got_audio = false;
            loop {
                let pkt = self.cap.GetNextPacketSize().map_err(|_| ())?;
                if pkt == 0 {
                    break;
                }
                let mut ptr = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                self.cap.GetBuffer(&mut ptr, &mut frames, &mut flags, None, None).map_err(|_| ())?;
                let n = frames as usize;
                if n > 0 {
                    if (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || ptr.is_null() {
                        self.scratch_in.clear();
                        self.scratch_in.resize(n * self.fmt.channels, 0.0);
                    } else {
                        got_audio = true;
                        decode_wasapi_to_f32(ptr, n, self.fmt, &mut self.scratch_in);
                    }
                    self.scratch_out.clear();
                    self.resampler.process_interleaved(&self.scratch_in, self.fmt.channels, &mut self.scratch_out);
                    for pair in self.scratch_out.as_chunks::<2>().0 {
                        q_l.push_back(pair[0]);
                        q_r.push_back(pair[1]);
                    }
                }
                self.cap.ReleaseBuffer(frames).map_err(|_| ())?;
                if q_l.len() > max_q {
                    let drop_n = q_l.len() - (max_q / 2);
                    q_l.drain(..drop_n);
                    q_r.drain(..drop_n);
                }
            }
            Ok(got_audio)
        }
    }

    unsafe fn stop(self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

struct RenderBus {
    dev_id: String,
    client: IAudioClient,
    render: IAudioRenderClient,
    fmt: ParsedWaveFormat,
    buf_frames: usize,
    resampler: StereoResampler,
    in_interleaved: Vec<f32>,
    resampled: Vec<f32>,
    out_fifo: VecDeque<f32>,
    write_scratch: Vec<f32>,
}

impl RenderBus {
    unsafe fn open(enumerator: &IMMDeviceEnumerator, dev_id: &str) -> Option<Self> {
        unsafe {
            if dev_id.trim().is_empty() {
                return None;
            }
            let dev = enumerator.GetDevice(PCWSTR(HSTRING::from(dev_id).as_ptr())).ok()?;
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
            let fmt = initialize_native_or_autoconvert(&client)?;
            let buf_frames = client.GetBufferSize().ok()? as usize;
            let render: IAudioRenderClient = client.GetService().ok()?;

            // Pre-fill only 1 chunk (~5.3 ms) of silence so initial Start() is click-free with minimal monitor latency!
            let prefill = CHUNK_FRAMES.min(buf_frames);
            if let Ok(buf) = render.GetBuffer(prefill as u32) {
                let sample_bytes = match fmt.encoding {
                    SampleEncoding::Pcm16 => 2,
                    _ => 4,
                };
                std::ptr::write_bytes(buf, 0, prefill * fmt.channels * sample_bytes);
                let _ = render.ReleaseBuffer(prefill as u32, 0);
            }
            client.Start().ok()?;

            Some(Self {
                dev_id: dev_id.to_string(),
                client,
                render,
                fmt,
                buf_frames,
                resampler: StereoResampler::new(ENGINE_SR, fmt.sample_rate),
                in_interleaved: Vec::with_capacity(CHUNK_FRAMES * 2),
                resampled: Vec::with_capacity(CHUNK_FRAMES * 4),
                out_fifo: VecDeque::with_capacity(4096),
                write_scratch: Vec::with_capacity(2048),
            })
        }
    }

    /// Push a 48 kHz stereo block into this render bus (resampling & encoding to the endpoint's exact native MixFormat).
    /// Returns `Err(())` if the endpoint was invalidated.
    unsafe fn push_block(&mut self, left: &[f32], right: &[f32]) -> Result<(), ()> {
        unsafe {
            let n = left.len().min(right.len());
            self.in_interleaved.clear();
            self.in_interleaved.reserve(n * 2);
            for i in 0..n {
                self.in_interleaved.push(left[i]);
                self.in_interleaved.push(right[i]);
            }
            self.resampled.clear();
            self.resampler.process_interleaved(&self.in_interleaved, 2, &mut self.resampled);
            self.out_fifo.extend(self.resampled.iter().copied());

            // Bound FIFO latency (~75 ms max) to absorb clock drift without growing delay
            let max_samples = ((self.fmt.sample_rate as usize * 75) / 1000).max(512) * 2;
            let keep_samples = ((self.fmt.sample_rate as usize * 30) / 1000).max(256) * 2;
            if self.out_fifo.len() > max_samples {
                let drop_n = (self.out_fifo.len() - keep_samples) & !1;
                self.out_fifo.drain(..drop_n);
            }

            let padding = self.client.GetCurrentPadding().map_err(|_| ())? as usize;
            let avail = self.buf_frames.saturating_sub(padding);
            let queued_frames = self.out_fifo.len() / 2;
            let frames = avail.min(queued_frames);
            if frames == 0 {
                return Ok(());
            }

            self.write_scratch.clear();
            self.write_scratch.reserve(frames * 2);
            for _ in 0..(frames * 2) {
                self.write_scratch.push(self.out_fifo.pop_front().unwrap_or(0.0));
            }
            let ptr = self.render.GetBuffer(frames as u32).map_err(|_| ())?;
            encode_f32_to_wasapi(&self.write_scratch, frames, ptr, self.fmt);
            self.render.ReleaseBuffer(frames as u32, 0).map_err(|_| ())?;
            Ok(())
        }
    }

    unsafe fn stop(self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

unsafe fn open_process_loopback(pid: u32, stop: &AtomicBool) -> Option<CaptureStream> {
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
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 600_000, 0, &wfx, None).ok()?;
        let cap: IAudioCaptureClient = client.GetService().ok()?;
        client.Start().ok()?;
        Some(CaptureStream {
            client,
            cap,
            fmt: ParsedWaveFormat {
                sample_rate: ENGINE_SR,
                channels: 2,
                encoding: SampleEncoding::Float32,
            },
            resampler: StereoResampler::new(ENGINE_SR, ENGINE_SR),
            scratch_in: Vec::with_capacity(2048),
            scratch_out: Vec::with_capacity(2048),
        })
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

/// Resolve `[A1, A2, B1, B2]` target device IDs cleanly (auto-selecting default hardware for `A1`
/// and preferred virtual cable such as `Coda Virtual Mic` / `CABLE Input` for `B1` when unset).
fn resolve_bus_device_ids(cfg: &VoiceRouteConfig) -> [String; 4] {
    let devices = enumerate_devices();
    let a1 = if cfg.out_a1_device_id.trim().is_empty() {
        default_hardware_output(&devices).map(|d| d.id.clone()).unwrap_or_default()
    } else {
        cfg.out_a1_device_id.clone()
    };
    let a2 = cfg.out_a2_device_id.clone();
    let b1 = if cfg.out_b1_device_id.trim().is_empty() {
        preferred_virtual_output(&devices).map(|d| d.id.clone()).unwrap_or_default()
    } else {
        cfg.out_b1_device_id.clone()
    };
    let b2 = cfg.out_b2_device_id.clone();
    [a1, a2, b1, b2]
}

fn run_voice_worker(cfg: VoiceRouteConfig, stop: Arc<AtomicBool>, meters: Arc<AtomicMeters>, ctrl: Arc<SharedControl>) {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mut task_idx = 0u32;
        let mmcss = AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task_idx).ok();

        let timer = CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0).ok();

        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            if let Some(t) = timer { let _ = CloseHandle(t); }
            if let Some(h) = mmcss { let _ = AvRevertMmThreadCharacteristics(h); }
            if com_ok { CoUninitialize(); }
            return;
        };

        let mut cap = CaptureStream::open(&enumerator, &cfg.input_device_id);
        let bus_ids = resolve_bus_device_ids(&cfg);

        // Open distinct render buses for [A1, A2, B1, B2] without double-opening identical endpoint IDs.
        let mut buses: [Option<RenderBus>; 4] = [None, None, None, None];
        for i in 0..4 {
            let id = bus_ids[i].trim();
            if id.is_empty() {
                continue;
            }
            let duplicate = (0..i).any(|j| bus_ids[j].trim().eq_ignore_ascii_case(id));
            if !duplicate {
                buses[i] = RenderBus::open(&enumerator, id);
            }
        }

        let mut loopback: Option<CaptureStream> = cfg
            .routed_app_exe
            .as_deref()
            .and_then(find_pid_for_exe)
            .and_then(|pid| open_process_loopback(pid, &stop));
        let mut last_retry = Instant::now();

        let mut dsp = VoiceDspChain::new(ENGINE_SR as f32);
        let mut live = cfg.live;
        dsp.set_params(live.dsp);
        let mut applied_rev = ctrl.rev.load(Ordering::Acquire);

        let mut mic_l: VecDeque<f32> = VecDeque::with_capacity(CHUNK_FRAMES * 8);
        let mut mic_r: VecDeque<f32> = VecDeque::with_capacity(CHUNK_FRAMES * 8);
        let mut app_l: VecDeque<f32> = VecDeque::with_capacity(CHUNK_FRAMES * 8);
        let mut app_r: VecDeque<f32> = VecDeque::with_capacity(CHUNK_FRAMES * 8);
        let mut blk_l = vec![0.0f32; CHUNK_FRAMES];
        let mut blk_r = vec![0.0f32; CHUNK_FRAMES];
        let mut routed_l = vec![0.0f32; CHUNK_FRAMES];
        let mut routed_r = vec![0.0f32; CHUNK_FRAMES];
        let mut bus_l = vec![0.0f32; CHUNK_FRAMES];
        let mut bus_r = vec![0.0f32; CHUNK_FRAMES];
        let mut cur_mon_gain = live.monitor_gain;
        let mut cur_pan = live.mic_pan;
        let mut ptt = PttGate::new(ENGINE_SR as f32);

        while !stop.load(Ordering::Acquire) {
            let rev = ctrl.rev.load(Ordering::Acquire);
            if rev != applied_rev {
                if let Ok(g) = ctrl.live.lock() {
                    live = *g;
                    dsp.set_params(live.dsp);
                    applied_rev = rev;
                }
            }

            // Reconnect capture or invalidated render buses periodically if a Windows device changed
            if last_retry.elapsed() >= Duration::from_secs(1) {
                last_retry = Instant::now();
                if cap.is_none() {
                    cap = CaptureStream::open(&enumerator, &cfg.input_device_id);
                }
                for i in 0..4 {
                    let id = bus_ids[i].trim();
                    if buses[i].is_none() && !id.is_empty() {
                        let duplicate = (0..i).any(|j| bus_ids[j].trim().eq_ignore_ascii_case(id));
                        if !duplicate {
                            buses[i] = RenderBus::open(&enumerator, id);
                        }
                    }
                }
                if loopback.is_none() {
                    if let Some(exe) = cfg.routed_app_exe.as_deref() {
                        if let Some(pid) = find_pid_for_exe(exe) {
                            loopback = open_process_loopback(pid, &stop);
                        }
                    }
                }
            }

            if let Some(ref mut c) = cap {
                if c.drain(&mut mic_l, &mut mic_r, CHUNK_FRAMES * 8).is_err() {
                    if let Some(dead) = cap.take() {
                        dead.stop();
                    }
                }
            }

            let mut app_active = false;
            if let Some(ref mut lb) = loopback {
                match lb.drain(&mut app_l, &mut app_r, CHUNK_FRAMES * 8) {
                    Ok(got) => app_active = got,
                    Err(()) => {
                        if let Some(dead) = loopback.take() {
                            dead.stop();
                        }
                    }
                }
            }

            while mic_l.len() >= CHUNK_FRAMES {
                for i in 0..CHUNK_FRAMES {
                    let l = mic_l.pop_front().unwrap_or(0.0);
                    let r = mic_r.pop_front().unwrap_or(0.0);
                    if live.mic_mono {
                        let m = 0.5 * (l + r);
                        blk_l[i] = m;
                        blk_r[i] = m;
                    } else {
                        blk_l[i] = l;
                        blk_r[i] = r;
                    }
                }

                let snap = dsp.process_block(&mut blk_l, &mut blk_r);

                // Smoothly apply mute, Push-to-Talk (12 ms clickless ramp + release tail), & equal-power pan
                let key_held = if live.ptt_enabled && live.ptt_vk != 0 {
                    (GetAsyncKeyState(live.ptt_vk as i32) as u16 & 0x8000) != 0
                } else {
                    false
                };
                ptt.process_block(&mut blk_l, &mut blk_r, live.ptt_enabled, key_held, live.ptt_release_ms);
                let ptt_active = ptt.is_active();

                let mute_mult = if live.mic_mute { 0.0 } else { 1.0 };
                let target_pan = live.mic_pan.clamp(-1.0, 1.0);
                for i in 0..CHUNK_FRAMES {
                    cur_pan += 0.02 * (target_pan - cur_pan);
                    let angle = (cur_pan + 1.0) * 0.25 * std::f32::consts::PI;
                    let pl = angle.cos() * std::f32::consts::SQRT_2 * mute_mult;
                    let pr = angle.sin() * std::f32::consts::SQRT_2 * mute_mult;
                    blk_l[i] = (blk_l[i] * pl).clamp(-1.0, 1.0);
                    blk_r[i] = (blk_r[i] * pr).clamp(-1.0, 1.0);
                }

                let has_app = app_l.len() >= CHUNK_FRAMES;
                let app_gain = live.routed_app_gain.clamp(0.0, 1.5);
                for i in 0..CHUNK_FRAMES {
                    if has_app {
                        routed_l[i] = app_l.pop_front().unwrap_or(0.0) * app_gain;
                        routed_r[i] = app_r.pop_front().unwrap_or(0.0) * app_gain;
                    } else {
                        routed_l[i] = 0.0;
                        routed_r[i] = 0.0;
                    }
                }

                let sends = [live.send_a1, live.send_a2, live.send_b1, live.send_b2];
                let app_sends = [live.app_send_a1, false, live.app_send_b1, false];
                let target_mon = live.monitor_gain.clamp(0.0, 2.0);
                cur_mon_gain += 0.15 * (target_mon - cur_mon_gain);

                let mut bus_active = [false; 4];
                for b_idx in 0..4 {
                    let Some(ref mut bus) = buses[b_idx] else { continue };
                    // Combine sends if another bus slot points to the exact same endpoint ID
                    let mut mic_on = sends[b_idx];
                    let mut app_on = app_sends[b_idx];
                    for other in (b_idx + 1)..4 {
                        if bus_ids[other].trim().eq_ignore_ascii_case(&bus.dev_id) {
                            mic_on |= sends[other];
                            app_on |= app_sends[other];
                        }
                    }
                    let is_hardware_bus = b_idx < 2;
                    let mic_gain = if mic_on {
                        if is_hardware_bus { cur_mon_gain } else { 1.0 }
                    } else {
                        0.0
                    };
                    let app_mult = if app_on { 1.0 } else { 0.0 };
                    for i in 0..CHUNK_FRAMES {
                        bus_l[i] = (blk_l[i] * mic_gain + routed_l[i] * app_mult).clamp(-1.0, 1.0);
                        bus_r[i] = (blk_r[i] * mic_gain + routed_r[i] * app_mult).clamp(-1.0, 1.0);
                    }
                    if bus.push_block(&bus_l, &bus_r).is_ok() {
                        bus_active[b_idx] = true;
                    } else if let Some(dead) = buses[b_idx].take() {
                        dead.stop();
                    }
                }

                let mic_muted_eff = live.mic_mute || (live.ptt_enabled && !ptt_active);
                meters.store(VoiceMeters {
                    in_db: snap.in_db,
                    out_db: if mic_muted_eff { -90.0 } else { snap.out_db },
                    gr_db: snap.gr_db,
                    gate_open: snap.gate_open && !mic_muted_eff,
                    running: cap.is_some(),
                    routed_app_active: app_active || has_app,
                    ptt_active,
                    bus_active,
                });
            }

            if let Some(t) = timer {
                let due: i64 = -40_000; // 4 ms relative high-res timer
                if SetWaitableTimer(t, &due, 0, None, None, false).is_ok() {
                    let _ = WaitForSingleObject(t, 10);
                } else {
                    thread::sleep(Duration::from_millis(4));
                }
            } else {
                thread::sleep(Duration::from_millis(4));
            }
        }

        if let Some(c) = cap.take() {
            c.stop();
        }
        for b in &mut buses {
            if let Some(bus) = b.take() {
                bus.stop();
            }
        }
        if let Some(lb) = loopback.take() {
            lb.stop();
        }
        meters.store(VoiceMeters::default());
        if let Some(t) = timer {
            let _ = CloseHandle(t);
        }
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
    use std::f32::consts::PI;

    #[test]
    fn detects_virtual_audio_devices_prioritizes_coda_and_zero_idle_overhead() {
        assert!(is_virtual_audio_device("Coda Virtual Mic"));
        assert!(is_virtual_audio_device("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_virtual_audio_device("VoiceMeeter Aux Input"));
        assert!(is_virtual_audio_device("VoxMix Virtual Output"));
        assert!(!is_virtual_audio_device("Speakers (Realtek(R) Audio)"));

        let devs = vec![
            AudioDevice { id: "spk".into(), name: "Speakers (Realtek(R) Audio)".into(), is_input: false, is_default: true, is_virtual: false },
            AudioDevice { id: "vb".into(), name: "CABLE Input (VB-Audio Virtual Cable)".into(), is_input: false, is_default: false, is_virtual: true },
            AudioDevice { id: "coda".into(), name: "Coda Virtual Mic".into(), is_input: false, is_default: false, is_virtual: true },
            AudioDevice { id: "mic".into(), name: "Microphone (Realtek(R) Audio)".into(), is_input: true, is_default: true, is_virtual: false },
        ];
        assert_eq!(preferred_virtual_output(&devs).map(|d| d.id.as_str()), Some("coda"));
        assert_eq!(default_hardware_output(&devs).map(|d| d.id.as_str()), Some("spk"));
        assert_eq!(default_capture_device(&devs).map(|d| d.id.as_str()), Some("mic"));

        let eng = VoiceEngine::new();
        assert!(!eng.is_running());
        assert!(!eng.meters().running);
        assert_eq!(eng.meters().in_db, -90.0);
        assert_eq!(eng.meters().bus_active, [false; 4]);
    }

    #[test]
    fn resampler_handles_44100_mono_to_48000_stereo_cleanly() {
        let mut r = StereoResampler::new(44_100, 48_000);
        let input: Vec<f32> = (0..4410)
            .map(|i| 0.5 * (2.0 * PI * 440.0 * i as f32 / 44_100.0).sin())
            .collect();
        let mut out = Vec::new();
        for chunk in input.chunks(256) {
            r.process_interleaved(chunk, 1, &mut out);
        }
        let frames = out.len() / 2;
        assert!((frames as isize - 4800).abs() <= 4, "expected ~4800 frames, got {frames}");
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 0.55));
    }

    #[test]
    fn ptt_gate_ramps_open_holds_release_tail_and_mutes_cleanly() {
        let mut ptt = PttGate::new(48_000.0);
        // Key NOT held -> ramps down to silence cleanly
        let mut l = vec![0.5f32; 2048];
        let mut r = vec![0.5f32; 2048];
        ptt.process_block(&mut l, &mut r, true, false, 50);
        assert!(!ptt.is_active());
        assert!(l.last().copied().unwrap().abs() < 1e-4);

        // Key held -> ramps smoothly open and marks ptt_active
        l.fill(0.5);
        r.fill(0.5);
        ptt.process_block(&mut l, &mut r, true, true, 50);
        assert!(ptt.is_active());
        assert!((l.last().copied().unwrap() - 0.5).abs() < 1e-3);

        // Key released -> stays open during 50 ms tail (2400 samples), then closes after tail expires!
        l.fill(0.5);
        r.fill(0.5);
        ptt.process_block(&mut l, &mut r, true, false, 50);
        assert!(ptt.is_active(), "should stay active within 50ms release tail");
        l.fill(0.5);
        r.fill(0.5);
        ptt.process_block(&mut l, &mut r, true, false, 50);
        assert!(!ptt.is_active(), "should close once release tail + ramp complete");
        assert!(l.last().copied().unwrap().abs() < 1e-4);
    }
}
