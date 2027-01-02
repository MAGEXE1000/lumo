//! Native Windows hardware-accelerated screen recorder (`DXGI Desktop Duplication` + automatic
//! GDI `BitBlt` fallback -> `Media Foundation IMFSinkWriter` H.264/MP4 + optional WASAPI
//! loopback system audio & microphone AAC mixing).
use lumo_core::config::CaptureConfig;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{w, Interface, GUID, HSTRING};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVE_FORMAT_PCM,
};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaBuffer, IMFSample, IMFSinkWriter, MFCreateAttributes,
    MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL,
    MFShutdown, MFStartup, MFAudioFormat_AAC, MFAudioFormat_PCM, MFMediaType_Audio,
    MFMediaType_Video, MFVideoFormat_H264, MFVideoFormat_RGB32, MFVideoInterlace_Progressive,
    MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_AVG_BITRATE,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SINK_WRITER_DISABLE_THROTTLING, MF_VERSION, MFSTARTUP_NOSOCKET,
};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};

#[link(name = "kernel32")]
extern "system" {
    fn QueryPerformanceCounter(lp_performance_count: *mut i64) -> i32;
    fn QueryPerformanceFrequency(lp_frequency: *mut i64) -> i32;
}

const HNS_PER_SEC: i64 = 10_000_000;
const AUDIO_SR: u32 = 48_000;
const AUDIO_CH: u16 = 2;
const AUDIO_BITS: u16 = 16;

/// Pack two `u32` values into a Media Foundation `u64` attribute (frame size, frame rate, aspect ratio).
#[inline]
pub fn pack_mf_ratio(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

/// Convert a QPC tick delta `(now - start)` into Media Foundation 100-nanosecond units (`HNS`)
/// without overflow using `u128` intermediate math.
#[inline]
pub fn qpc_delta_to_hns(delta_ticks: i64, freq: i64) -> i64 {
    if delta_ticks <= 0 || freq <= 0 {
        return 0;
    }
    ((delta_ticks as u128 * HNS_PER_SEC as u128) / (freq as u128)) as i64
}

/// Compute even-pixel capture crop rectangle (relative to `mon_rect`) and output `(enc_w, enc_h)`
/// clamped via `cfg.rec_resolution`.
pub fn compute_recording_geometry(
    mon_rect: (i32, i32, i32, i32),
    region: Option<(i32, i32, i32, i32)>,
    cfg: &CaptureConfig,
) -> ((u32, u32, u32, u32), (u32, u32)) {
    let mon_w = (mon_rect.2 - mon_rect.0).max(2) as u32;
    let mon_h = (mon_rect.3 - mon_rect.1).max(2) as u32;
    let (rx, ry, rw, rh) = if let Some((rl, rt, rr, rb)) = region {
        let x0 = (rl.max(mon_rect.0) - mon_rect.0).max(0) as u32;
        let y0 = (rt.max(mon_rect.1) - mon_rect.1).max(0) as u32;
        let x1 = (rr.min(mon_rect.2) - mon_rect.0).clamp(x0 as i32 + 2, mon_w as i32) as u32;
        let y1 = (rb.min(mon_rect.3) - mon_rect.1).clamp(y0 as i32 + 2, mon_h as i32) as u32;
        let w = ((x1 - x0) & !1).max(2);
        let h = ((y1 - y0) & !1).max(2);
        (x0.min(mon_w - w), y0.min(mon_h - h), w, h)
    } else {
        (0, 0, (mon_w & !1).max(2), (mon_h & !1).max(2))
    };
    let (enc_w, enc_h) = cfg.rec_resolution.fit(rw, rh);
    ((rx, ry, rw, rh), (enc_w, enc_h))
}

struct SharedState {
    stop: AtomicBool,
    paused: AtomicBool,
    active: AtomicBool,
    elapsed_ms: AtomicU64,
    fps_x10: AtomicU32,
}

/// Active native hardware-accelerated screen recording session.
pub struct NativeRecorder {
    shared: Arc<SharedState>,
    handle: Option<JoinHandle<()>>,
}

impl NativeRecorder {
    /// Start recording `mon_rect` (or sub-`region`) to `%USERPROFILE%\Videos\Captures\Lumo YYYY-MM-DD HHMMSS.mp4`.
    pub fn start(
        mon_rect: (i32, i32, i32, i32),
        region: Option<(i32, i32, i32, i32)>,
        cfg: CaptureConfig,
        on_finished: impl FnOnce(std::result::Result<PathBuf, String>) + Send + 'static,
    ) -> std::result::Result<NativeRecorder, String> {
        let out_dir = default_captures_dir();
        std::fs::create_dir_all(&out_dir)
            .map_err(|e| format!("Could not create Captures folder: {e}"))?;
        let out_path = unique_capture_path(&out_dir);

        let shared = Arc::new(SharedState {
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            active: AtomicBool::new(true),
            elapsed_ms: AtomicU64::new(0),
            fps_x10: AtomicU32::new(0),
        });
        let s_thread = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("lumo-recorder".into())
            .spawn(move || {
                let res = record_worker(mon_rect, region, cfg, out_path, &s_thread);
                s_thread.active.store(false, Ordering::SeqCst);
                on_finished(res);
            })
            .map_err(|e| format!("Could not spawn recorder thread: {e}"))?;

        Ok(NativeRecorder {
            shared,
            handle: Some(handle),
        })
    }

    pub fn toggle_pause(&self) -> bool {
        let prev = self.shared.paused.load(Ordering::SeqCst);
        let next = !prev;
        self.shared.paused.store(next, Ordering::SeqCst);
        next
    }

    pub fn is_paused(&self) -> bool {
        self.shared.paused.load(Ordering::Relaxed)
    }

    pub fn stop(mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }

    pub fn elapsed(&self) -> Duration {
        Duration::from_millis(self.shared.elapsed_ms.load(Ordering::Relaxed))
    }

    pub fn fps(&self) -> f32 {
        self.shared.fps_x10.load(Ordering::Relaxed) as f32 / 10.0
    }

    pub fn is_active(&self) -> bool {
        self.shared.active.load(Ordering::Relaxed)
    }
}

impl Drop for NativeRecorder {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

fn default_captures_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join("Videos").join("Captures")
}

fn unique_capture_path(dir: &Path) -> PathBuf {
    let st = unsafe { GetLocalTime() };
    let stamp = format!(
        "Lumo {:04}-{:02}-{:02} {:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    );
    let first = dir.join(format!("{stamp}.mp4"));
    if !first.exists() {
        return first;
    }
    for n in 2..=999 {
        let c = dir.join(format!("{stamp}-{n}.mp4"));
        if !c.exists() {
            return c;
        }
    }
    dir.join(format!("{stamp}-out.mp4"))
}

// ---------------------------------------------------------------------------
// DXGI Desktop Duplication + Instant GDI Fallback Capture Backend
// ---------------------------------------------------------------------------

struct DxgiCapture {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dupl: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    mon_w: u32,
    mon_h: u32,
}

impl DxgiCapture {
    fn try_new(mon_rect: (i32, i32, i32, i32)) -> Option<Self> {
        unsafe {
            let mut device = None;
            let mut ctx = None;
            let levels = [D3D_FEATURE_LEVEL_11_0];
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .ok()?;
            let device = device?;
            let ctx = ctx?;
            let dxgi_dev: IDXGIDevice = device.cast().ok()?;
            let adapter = dxgi_dev.GetAdapter().ok()?;

            // Pick the output whose desktop coordinates match `mon_rect` (fallback output 0).
            let mut chosen: Option<IDXGIOutput1> = None;
            let mut first: Option<IDXGIOutput1> = None;
            let mut idx = 0u32;
            while let Ok(out) = adapter.EnumOutputs(idx) {
                idx += 1;
                if let Ok(desc) = out.GetDesc() {
                    let o1: IDXGIOutput1 = match out.cast() {
                        Ok(o) => o,
                        Err(_) => continue,
                    };
                    if first.is_none() {
                        first = Some(o1.clone());
                    }
                    let rc = desc.DesktopCoordinates;
                    if rc.left == mon_rect.0
                        && rc.top == mon_rect.1
                        && rc.right == mon_rect.2
                        && rc.bottom == mon_rect.3
                    {
                        chosen = Some(o1);
                        break;
                    }
                }
            }
            let out1 = chosen.or(first)?;
            let dupl = out1.DuplicateOutput(&device).ok()?;
            let dupl_desc = dupl.GetDesc();
            let mon_w = dupl_desc.ModeDesc.Width.max(2);
            let mon_h = dupl_desc.ModeDesc.Height.max(2);
            let tdesc = D3D11_TEXTURE2D_DESC {
                Width: mon_w,
                Height: mon_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging = None;
            device.CreateTexture2D(&tdesc, None, Some(&mut staging)).ok()?;
            Some(Self {
                device,
                ctx,
                dupl,
                staging: staging?,
                mon_w,
                mon_h,
            })
        }
    }

    /// Try to acquire a fresh frame into `full_bgra` (top-down `mon_w × mon_h × 4`).
    /// Returns `Ok(true)` if updated, `Ok(false)` on wait timeout (caller reuses last frame),
    /// or `Err(())` if DXGI duplication was lost (caller falls back to GDI).
    fn grab_into(&mut self, full_bgra: &mut Vec<u8>, timeout_ms: u32) -> std::result::Result<bool, ()> {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res = None;
            match self.dupl.AcquireNextFrame(timeout_ms, &mut info, &mut res) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                Err(_) => return Err(()),
            }
            let copy_ok = (|| -> Option<()> {
                let tex: ID3D11Texture2D = res?.cast().ok()?;
                self.ctx.CopyResource(&self.staging, &tex);
                let mut mapped = Default::default();
                self.ctx
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .ok()?;
                let row_bytes = (self.mon_w as usize) * 4;
                let total = row_bytes * (self.mon_h as usize);
                if full_bgra.len() != total {
                    full_bgra.resize(total, 0);
                }
                let src = mapped.pData as *const u8;
                let pitch = mapped.RowPitch as usize;
                for y in 0..self.mon_h as usize {
                    std::ptr::copy_nonoverlapping(
                        src.add(y * pitch),
                        full_bgra.as_mut_ptr().add(y * row_bytes),
                        row_bytes,
                    );
                }
                self.ctx.Unmap(&self.staging, 0);
                Some(())
            })()
            .is_some();
            let _ = self.dupl.ReleaseFrame();
            let _ = &self.device;
            if copy_ok { Ok(true) } else { Err(()) }
        }
    }
}

struct GdiCapture {
    origin_x: i32,
    origin_y: i32,
    w: u32,
    h: u32,
    screen_dc: windows::Win32::Graphics::Gdi::HDC,
    mem_dc: windows::Win32::Graphics::Gdi::HDC,
    bmp: windows::Win32::Graphics::Gdi::HBITMAP,
    old: windows::Win32::Graphics::Gdi::HGDIOBJ,
}

impl GdiCapture {
    fn new(origin_x: i32, origin_y: i32, w: u32, h: u32) -> std::result::Result<Self, String> {
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err("GetDC failed".into());
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                ReleaseDC(None, screen_dc);
                return Err("CreateCompatibleDC failed".into());
            }
            let bmp = CreateCompatibleBitmap(screen_dc, w as i32, h as i32);
            if bmp.is_invalid() {
                let _ = DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);
                return Err("CreateCompatibleBitmap failed".into());
            }
            let old = SelectObject(mem_dc, bmp.into());
            Ok(Self { origin_x, origin_y, w, h, screen_dc, mem_dc, bmp, old })
        }
    }

    fn grab_into(&mut self, dst: &mut Vec<u8>, include_cursor: bool) -> bool {
        let total = (self.w as usize) * (self.h as usize) * 4;
        if dst.len() != total {
            dst.resize(total, 0);
        }
        unsafe {
            if BitBlt(
                self.mem_dc,
                0,
                0,
                self.w as i32,
                self.h as i32,
                Some(self.screen_dc),
                self.origin_x,
                self.origin_y,
                SRCCOPY | CAPTUREBLT,
            )
            .is_err()
            {
                return false;
            }
            if include_cursor {
                crate::capture::draw_cursor_onto_dc(self.mem_dc, self.origin_x, self.origin_y);
            }
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.w as i32,
                    biHeight: -(self.h as i32), // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            GetDIBits(
                self.mem_dc,
                self.bmp,
                0,
                self.h,
                Some(dst.as_mut_ptr() as _),
                &mut bi,
                DIB_RGB_COLORS,
            ) != 0
        }
    }
}

impl Drop for GdiCapture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem_dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem_dc);
            ReleaseDC(None, self.screen_dc);
        }
    }
}

// ---------------------------------------------------------------------------
// WASAPI Audio Capture (Loopback System Audio + Optional Mic -> 48kHz Stereo PCM16)
// ---------------------------------------------------------------------------

struct WasapiCapture {
    client: IAudioClient,
    cap: IAudioCaptureClient,
}

impl WasapiCapture {
    fn try_open(loopback: bool) -> Option<Self> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let flow = if loopback { eRender } else { eCapture };
            let dev = enumerator.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: AUDIO_CH,
                nSamplesPerSec: AUDIO_SR,
                nAvgBytesPerSec: AUDIO_SR * (AUDIO_CH as u32) * (AUDIO_BITS as u32 / 8),
                nBlockAlign: AUDIO_CH * (AUDIO_BITS / 8),
                wBitsPerSample: AUDIO_BITS,
                cbSize: 0,
            };
            let mut flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            if loopback {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
            }
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &fmt, None)
                .ok()?;
            let cap: IAudioCaptureClient = client.GetService().ok()?;
            client.Start().ok()?;
            Some(Self { client, cap })
        }
    }

    fn drain_pcm16(&self, out: &mut Vec<i16>) {
        unsafe {
            while let Ok(pkt) = self.cap.GetNextPacketSize() {
                if pkt == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                if self
                    .cap
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                    .is_err()
                {
                    break;
                }
                let samples = (frames as usize) * (AUDIO_CH as usize);
                if (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                    out.resize(out.len() + samples, 0);
                } else {
                    let slice = std::slice::from_raw_parts(data as *const i16, samples);
                    out.extend_from_slice(slice);
                }
                let _ = self.cap.ReleaseBuffer(frames);
            }
        }
    }
}

impl Drop for WasapiCapture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

// ---------------------------------------------------------------------------
// Media Foundation IMFSinkWriter Setup + Software H.264 Fallback
// ---------------------------------------------------------------------------

fn create_sink_writer(
    out_path: &Path,
    enc_w: u32,
    enc_h: u32,
    fps: u32,
    bitrate: u32,
    hw_encode: bool,
    with_audio: bool,
) -> std::result::Result<(IMFSinkWriter, u32, Option<u32>), String> {
    let try_build = |use_hw: bool, audio: bool| -> windows::core::Result<(IMFSinkWriter, u32, Option<u32>)> {
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.ok_or(windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, if use_hw { 1 } else { 0 })?;
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;

            let url = HSTRING::from(out_path.as_os_str());
            let writer = MFCreateSinkWriterFromURL(&url, None, &attrs)?;

            // Output video stream: H.264
            let out_v = MFCreateMediaType()?;
            out_v.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out_v.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            out_v.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            out_v.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            out_v.SetUINT64(&MF_MT_FRAME_SIZE, pack_mf_ratio(enc_w, enc_h))?;
            out_v.SetUINT64(&MF_MT_FRAME_RATE, pack_mf_ratio(fps, 1))?;
            out_v.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_mf_ratio(1, 1))?;
            let v_idx = writer.AddStream(&out_v)?;

            // Input video format: RGB32 (bottom-up BGRA matches MFVideoFormat_RGB32 natively!)
            let in_v = MFCreateMediaType()?;
            in_v.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            in_v.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            in_v.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            in_v.SetUINT64(&MF_MT_FRAME_SIZE, pack_mf_ratio(enc_w, enc_h))?;
            in_v.SetUINT64(&MF_MT_FRAME_RATE, pack_mf_ratio(fps, 1))?;
            in_v.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_mf_ratio(1, 1))?;
            writer.SetInputMediaType(v_idx, &in_v, None)?;

            let mut a_idx = None;
            if audio {
                let out_a = MFCreateMediaType()?;
                out_a.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                out_a.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
                out_a.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, AUDIO_BITS as u32)?;
                out_a.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SR)?;
                out_a.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CH as u32)?;
                out_a.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?; // 192 kbps AAC

                let in_a = MFCreateMediaType()?;
                in_a.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                in_a.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                in_a.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, AUDIO_BITS as u32)?;
                in_a.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, AUDIO_SR)?;
                in_a.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, AUDIO_CH as u32)?;
                in_a.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, (AUDIO_CH * (AUDIO_BITS / 8)) as u32)?;
                in_a.SetUINT32(
                    &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                    AUDIO_SR * (AUDIO_CH as u32) * (AUDIO_BITS as u32 / 8),
                )?;

                if let Ok(idx) = writer.AddStream(&out_a) {
                    if writer.SetInputMediaType(idx, &in_a, None).is_ok() {
                        a_idx = Some(idx);
                    }
                }
            }

            writer.BeginWriting()?;
            Ok((writer, v_idx, a_idx))
        }
    };

    // Try hardware MFT first when requested; cleanly fall back to software H.264 and/or video-only.
    let attempts: &[(bool, bool)] = match (hw_encode, with_audio) {
        (true, true) => &[(true, true), (false, true), (true, false), (false, false)],
        (true, false) => &[(true, false), (false, false)],
        (false, true) => &[(false, true), (false, false)],
        (false, false) => &[(false, false)],
    };
    let mut last_err = String::new();
    for &(hw, aud) in attempts {
        match try_build(hw, aud) {
            Ok(ok) => return Ok(ok),
            Err(e) => {
                let _ = std::fs::remove_file(out_path);
                last_err = format!("{e}");
            }
        }
    }
    Err(format!("Media Foundation encoder init failed: {last_err}"))
}

/// Crop + bilinear downscale top-down `src` (`src_w × src_h`) from `(crop_x, crop_y, crop_w, crop_h)`
/// into bottom-up RGB32 (`enc_w × enc_h`) required by `MFVideoFormat_RGB32`.
fn scale_and_flip_to_rgb32(
    src: &[u8],
    src_w: u32,
    crop: (u32, u32, u32, u32),
    dst: &mut [u8],
    enc_w: u32,
    enc_h: u32,
) {
    let (cx, cy, cw, ch) = crop;
    let src_stride = (src_w as usize) * 4;
    let dst_stride = (enc_w as usize) * 4;
    if cw == enc_w && ch == enc_h {
        for y in 0..ch as usize {
            let s_off = (cy as usize + y) * src_stride + (cx as usize) * 4;
            let d_row = (ch as usize - 1) - y;
            let d_off = d_row * dst_stride;
            dst[d_off..d_off + dst_stride].copy_from_slice(&src[s_off..s_off + dst_stride]);
        }
        return;
    }
    // Crisp bilinear downscale for 1080p / 720p targets.
    let sx_scale = (cw as f32) / (enc_w as f32);
    let sy_scale = (ch as f32) / (enc_h as f32);
    let max_x = cx + cw - 1;
    let max_y = cy + ch - 1;
    for dy in 0..enc_h {
        let fy = cy as f32 + (dy as f32 + 0.5) * sy_scale - 0.5;
        let y0 = (fy.floor() as i32).clamp(cy as i32, max_y as i32) as usize;
        let y1 = (y0 + 1).min(max_y as usize);
        let wy = (fy - y0 as f32).clamp(0.0, 1.0);
        let iwy = 1.0 - wy;
        let d_row = (enc_h - 1 - dy) as usize;
        let d_base = d_row * dst_stride;
        for dx in 0..enc_w {
            let fx = cx as f32 + (dx as f32 + 0.5) * sx_scale - 0.5;
            let x0 = (fx.floor() as i32).clamp(cx as i32, max_x as i32) as usize;
            let x1 = (x0 + 1).min(max_x as usize);
            let wx = (fx - x0 as f32).clamp(0.0, 1.0);
            let iwx = 1.0 - wx;
            let i00 = y0 * src_stride + x0 * 4;
            let i10 = y0 * src_stride + x1 * 4;
            let i01 = y1 * src_stride + x0 * 4;
            let i11 = y1 * src_stride + x1 * 4;
            let di = d_base + (dx as usize) * 4;
            for c in 0..3 {
                let top = src[i00 + c] as f32 * iwx + src[i10 + c] as f32 * wx;
                let bot = src[i01 + c] as f32 * iwx + src[i11 + c] as f32 * wx;
                dst[di + c] = (top * iwy + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
            dst[di + 3] = 255;
        }
    }
}

fn write_mf_buffer_sample(
    writer: &IMFSinkWriter,
    stream_idx: u32,
    bytes: &[u8],
    ts_hns: i64,
    dur_hns: i64,
) -> windows::core::Result<()> {
    unsafe {
        let buf: IMFMediaBuffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
        let mut ptr = std::ptr::null_mut();
        buf.Lock(&mut ptr, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        buf.Unlock()?;
        buf.SetCurrentLength(bytes.len() as u32)?;
        let sample: IMFSample = MFCreateSample()?;
        sample.AddBuffer(&buf)?;
        sample.SetSampleTime(ts_hns)?;
        sample.SetSampleDuration(dur_hns)?;
        writer.WriteSample(stream_idx, &sample)
    }
}

fn qpc_now() -> i64 {
    let mut t = 0i64;
    unsafe {
        QueryPerformanceCounter(&mut t);
    }
    t
}

fn qpc_freq() -> i64 {
    let mut f = 1i64;
    unsafe {
        QueryPerformanceFrequency(&mut f);
    }
    f.max(1)
}

fn record_worker(
    mon_rect: (i32, i32, i32, i32),
    region: Option<(i32, i32, i32, i32)>,
    cfg: CaptureConfig,
    out_path: PathBuf,
    shared: &SharedState,
) -> std::result::Result<PathBuf, String> {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _ = unsafe { timeBeginPeriod(1) };
    let mut mmcss_idx = 0u32;
    let mmcss = unsafe { AvSetMmThreadCharacteristicsW(w!("Capture"), &mut mmcss_idx).ok() };

    let res = (|| -> std::result::Result<PathBuf, String> {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)
                .map_err(|e| format!("MFStartup failed: {e}"))?;
        }
        let mf_res = run_recording_loop(mon_rect, region, &cfg, &out_path, shared);
        unsafe {
            let _ = MFShutdown();
        }
        mf_res
    })();

    if let Some(h) = mmcss {
        unsafe {
            let _ = AvRevertMmThreadCharacteristics(h);
        }
    }
    let _ = unsafe { timeEndPeriod(1) };
    unsafe {
        CoUninitialize();
    }
    if res.is_err() {
        let _ = std::fs::remove_file(&out_path);
    }
    res
}

fn run_recording_loop(
    mon_rect: (i32, i32, i32, i32),
    region: Option<(i32, i32, i32, i32)>,
    cfg: &CaptureConfig,
    out_path: &Path,
    shared: &SharedState,
) -> std::result::Result<PathBuf, String> {
    let (crop, (enc_w, enc_h)) = compute_recording_geometry(mon_rect, region, cfg);
    let fps = cfg.rec_fps.fps();
    let bitrate = cfg.rec_quality.bitrate_bps(enc_w, enc_h, fps);
    let frame_dur_hns = HNS_PER_SEC / (fps as i64);

    let want_audio = cfg.rec_audio_system || cfg.rec_audio_mic;
    let sys_cap = if cfg.rec_audio_system { WasapiCapture::try_open(true) } else { None };
    let mic_cap = if cfg.rec_audio_mic { WasapiCapture::try_open(false) } else { None };
    let has_audio_src = sys_cap.is_some() || mic_cap.is_some();

    let (writer, v_stream, a_stream) = create_sink_writer(
        out_path,
        enc_w,
        enc_h,
        fps,
        bitrate,
        cfg.rec_hardware_encode,
        want_audio && has_audio_src,
    )?;

    // Prefer DXGI Desktop Duplication when cursor is not needed on GDI (or fallback instantly to GDI).
    // When cursor is requested we use GDI or DXGI+cursor; GDI BitBlt draws the hardware cursor cleanly.
    let mut dxgi = if !cfg.rec_include_cursor {
        DxgiCapture::try_new(mon_rect)
    } else {
        None
    };
    let mut gdi = GdiCapture::new(
        mon_rect.0 + crop.0 as i32,
        mon_rect.1 + crop.1 as i32,
        crop.2,
        crop.3,
    )?;

    let mut dxgi_full_buf: Vec<u8> = Vec::new();
    let mut gdi_crop_buf: Vec<u8> = vec![0u8; (crop.2 as usize) * (crop.3 as usize) * 4];
    let mut enc_buf: Vec<u8> = vec![0u8; (enc_w as usize) * (enc_h as usize) * 4];
    let mut sys_pcm: Vec<i16> = Vec::with_capacity(8192);
    let mut mic_pcm: Vec<i16> = Vec::with_capacity(8192);
    let mut mix_pcm: Vec<i16> = Vec::with_capacity(8192);

    let freq = qpc_freq();
    let start_qpc = qpc_now();
    let mut paused_ticks = 0i64;
    let mut pause_started: Option<i64> = None;
    let mut last_video_ts = -1i64;
    let mut audio_samples_written = 0u64;
    let mut has_first_frame = false;
    let mut fps_window_start = Instant::now();
    let mut fps_window_frames = 0u32;

    let frame_period_ticks = (freq as f64 / fps as f64).round().max(1.0) as i64;
    let mut next_tick = start_qpc;

    while !shared.stop.load(Ordering::Relaxed) {
        let now_qpc = qpc_now();
        if shared.paused.load(Ordering::Relaxed) {
            if pause_started.is_none() {
                pause_started = Some(now_qpc);
            }
            // Drain audio buffers silently while paused so stale audio never bursts on resume.
            if let Some(ref sc) = sys_cap {
                sys_pcm.clear();
                sc.drain_pcm16(&mut sys_pcm);
            }
            if let Some(ref mc) = mic_cap {
                mic_pcm.clear();
                mc.drain_pcm16(&mut mic_pcm);
            }
            std::thread::sleep(Duration::from_millis(12));
            continue;
        } else if let Some(ps) = pause_started.take() {
            paused_ticks += now_qpc.saturating_sub(ps);
            next_tick = now_qpc;
        }

        let active_ticks = now_qpc.saturating_sub(start_qpc).saturating_sub(paused_ticks);
        let ts_hns = qpc_delta_to_hns(active_ticks, freq).max(last_video_ts + 1);
        shared.elapsed_ms.store((ts_hns / 10_000).max(0) as u64, Ordering::Relaxed);

        let mut got_frame = false;
        if let Some(ref mut d) = dxgi {
            match d.grab_into(&mut dxgi_full_buf, 4) {
                Ok(true) => {
                    scale_and_flip_to_rgb32(
                        &dxgi_full_buf,
                        d.mon_w,
                        crop,
                        &mut enc_buf,
                        enc_w,
                        enc_h,
                    );
                    got_frame = true;
                    has_first_frame = true;
                }
                Ok(false) => {
                    // No desktop change since previous frame; reuse `enc_buf` for smooth CFR pacing.
                    got_frame = has_first_frame;
                }
                Err(()) => {
                    // Desktop switch / UAC / mode change -> instant GDI fallback.
                    dxgi = None;
                }
            }
        }
        if !got_frame && gdi.grab_into(&mut gdi_crop_buf, cfg.rec_include_cursor) {
            scale_and_flip_to_rgb32(
                &gdi_crop_buf,
                crop.2,
                (0, 0, crop.2, crop.3),
                &mut enc_buf,
                enc_w,
                enc_h,
            );
            got_frame = true;
            has_first_frame = true;
        }

        if got_frame {
            let _ = write_mf_buffer_sample(&writer, v_stream, &enc_buf, ts_hns, frame_dur_hns);
            last_video_ts = ts_hns;
            fps_window_frames += 1;
            let dt = fps_window_start.elapsed().as_secs_f32();
            if dt >= 0.5 {
                let measured = (fps_window_frames as f32 / dt * 10.0).round() as u32;
                shared.fps_x10.store(measured, Ordering::Relaxed);
                fps_window_start = Instant::now();
                fps_window_frames = 0;
            }
        }

        // Mix and write WASAPI audio packets if audio stream is enabled.
        if let Some(a_idx) = a_stream {
            sys_pcm.clear();
            mic_pcm.clear();
            if let Some(ref sc) = sys_cap {
                sc.drain_pcm16(&mut sys_pcm);
            }
            if let Some(ref mc) = mic_cap {
                mc.drain_pcm16(&mut mic_pcm);
            }
            let n = sys_pcm.len().max(mic_pcm.len());
            if n >= AUDIO_CH as usize {
                mix_pcm.clear();
                mix_pcm.reserve(n);
                for i in 0..n {
                    let s = sys_pcm.get(i).copied().unwrap_or(0) as i32;
                    let m = mic_pcm.get(i).copied().unwrap_or(0) as i32;
                    mix_pcm.push((s + m).clamp(i16::MIN as i32, i16::MAX as i32) as i16);
                }
                let frames = (mix_pcm.len() / AUDIO_CH as usize) as u64;
                let a_ts = (audio_samples_written * HNS_PER_SEC as u64 / AUDIO_SR as u64) as i64;
                let a_dur = (frames * HNS_PER_SEC as u64 / AUDIO_SR as u64) as i64;
                let raw_bytes = unsafe {
                    std::slice::from_raw_parts(
                        mix_pcm.as_ptr() as *const u8,
                        mix_pcm.len() * size_of::<i16>(),
                    )
                };
                if write_mf_buffer_sample(&writer, a_idx, raw_bytes, a_ts, a_dur).is_ok() {
                    audio_samples_written += frames;
                }
            }
        }

        // High-precision frame pacing.
        next_tick += frame_period_ticks;
        let rem = next_tick - qpc_now();
        if rem > 0 {
            let rem_ms = (rem as f64 * 1000.0 / freq as f64) as u64;
            if rem_ms > 1 {
                std::thread::sleep(Duration::from_millis(rem_ms - 1));
            }
            while qpc_now() < next_tick && !shared.stop.load(Ordering::Relaxed) {
                std::hint::spin_loop();
            }
        } else if rem < -(frame_period_ticks * 4) {
            next_tick = qpc_now();
        }
    }

    // Ensure at least one valid frame exists before finalizing MP4 container.
    if !has_first_frame && gdi.grab_into(&mut gdi_crop_buf, cfg.rec_include_cursor) {
        scale_and_flip_to_rgb32(
            &gdi_crop_buf,
            crop.2,
            (0, 0, crop.2, crop.3),
            &mut enc_buf,
            enc_w,
            enc_h,
        );
        let _ = write_mf_buffer_sample(&writer, v_stream, &enc_buf, 0, frame_dur_hns);
    }

    unsafe {
        writer
            .Finalize()
            .map_err(|e| format!("Failed to finalize MP4: {e}"))?;
    }
    let _ = GUID::zeroed(); // keeps GUID import lint-clean if unused
    Ok(out_path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumo_core::config::{RecFps, RecQuality, RecResolution};

    #[test]
    fn qpc_timestamp_math_and_mf_ratio_packing() {
        assert_eq!(qpc_delta_to_hns(0, 10_000_000), 0);
        assert_eq!(qpc_delta_to_hns(-5, 10_000_000), 0);
        assert_eq!(qpc_delta_to_hns(10_000_000, 10_000_000), 10_000_000); // 1.0s
        assert_eq!(qpc_delta_to_hns(5_000_000, 10_000_000), 5_000_000); // 0.5s
        // High-frequency QPC counter over multi-hour session never overflows i64/u128!
        let freq = 10_000_000i64;
        let two_hours = freq * 7200;
        assert_eq!(qpc_delta_to_hns(two_hours, freq), 7200 * HNS_PER_SEC);
        assert_eq!(pack_mf_ratio(1920, 1080), (1920u64 << 32) | 1080u64);
    }

    #[test]
    fn recording_geometry_enforces_even_dimensions_and_clamps_resolution() {
        let mut cfg = CaptureConfig {
            rec_resolution: RecResolution::P1080,
            rec_fps: RecFps::Fps60,
            rec_quality: RecQuality::High,
            ..Default::default()
        };

        // Full 1440p monitor downscales cleanly to even 1920×1080.
        let (crop, (ew, eh)) = compute_recording_geometry((0, 0, 2560, 1440), None, &cfg);
        assert_eq!(crop, (0, 0, 2560, 1440));
        assert_eq!((ew, eh), (1920, 1080));
        assert_eq!(ew % 2, 0);
        assert_eq!(eh % 2, 0);

        // Odd sub-region is clamped to even crop & even output dimensions.
        cfg.rec_resolution = RecResolution::Native;
        let (crop2, (ew2, eh2)) =
            compute_recording_geometry((100, 50, 2020, 1130), Some((151, 91, 954, 694)), &cfg);
        assert_eq!(crop2, (51, 41, 802, 602));
        assert_eq!((ew2, eh2), (802, 602));
        assert_eq!(ew2 % 2, 0);
        assert_eq!(eh2 % 2, 0);

        // Bitrate scaling stays bounded and monotonic.
        let bps30 = RecQuality::Balanced.bitrate_bps(1920, 1080, 30);
        let bps60 = RecQuality::Balanced.bitrate_bps(1920, 1080, 60);
        let bps120 = RecQuality::Ultra.bitrate_bps(1920, 1080, 120);
        assert!(bps30 < bps60 && bps60 < bps120);
    }

    #[test]
    fn scale_and_flip_handles_identity_and_downscale() {
        // 4x2 source with top row blue, bottom row red -> flipped RGB32 has red on row 0, blue on row 1.
        let mut src = vec![0u8; 4 * 2 * 4];
        for x in 0..4 {
            let i0 = x * 4;
            src[i0..i0 + 4].copy_from_slice(&[255, 0, 0, 255]); // blue
            let i1 = (4 + x) * 4;
            src[i1..i1 + 4].copy_from_slice(&[0, 0, 255, 255]); // red
        }
        let mut dst = vec![0u8; 4 * 2 * 4];
        scale_and_flip_to_rgb32(&src, 4, (0, 0, 4, 2), &mut dst, 4, 2);
        assert_eq!(&dst[0..4], &[0, 0, 255, 255]); // bottom row now at index 0
        assert_eq!(&dst[16..20], &[255, 0, 0, 255]); // top row now at index 1

        // 4x2 -> 2x2 downscale preserves top/bottom colors cleanly.
        let mut dst2 = vec![0u8; 2 * 2 * 4];
        scale_and_flip_to_rgb32(&src, 4, (0, 0, 4, 2), &mut dst2, 2, 2);
        assert_eq!(&dst2[0..4], &[0, 0, 255, 255]);
        assert_eq!(&dst2[8..12], &[255, 0, 0, 255]);
    }
}
