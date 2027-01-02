//! Native Windows hardware-accelerated screen recorder (`DXGI Desktop Duplication` + automatic
//! GDI `BitBlt` fallback -> `Media Foundation IMFSinkWriter` H.264/MP4 + optional WASAPI
//! loopback system audio & microphone AAC mixing + smoothly glowing red click-through border
//! excluded from capture via `WDA_EXCLUDEFROMCAPTURE`).
use lumo_core::config::CaptureConfig;
use std::collections::VecDeque;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{w, Interface, GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dwm::{DwmFlush, DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    GetDC, GetDIBits, ReleaseDC, SelectObject, SetDIBits, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVE_FORMAT_PCM,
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
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, DrawIconEx, GetCursorInfo,
    GetIconInfo, GetWindowRect, IsIconic, IsWindow, IsWindowVisible, PeekMessageW, RegisterClassW,
    SetWindowDisplayAffinity, ShowWindow, TranslateMessage, UpdateLayeredWindow, CURSORINFO,
    CURSOR_SHOWING, DI_NORMAL, HICON, ICONINFO, MSG, PM_REMOVE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WDA_EXCLUDEFROMCAPTURE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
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
    /// Live crop origin `(x, y)` relative to `mon_rect` when tracking a moving window.
    crop_x: AtomicI32,
    crop_y: AtomicI32,
}

/// Active native hardware-accelerated screen recording session.
pub struct NativeRecorder {
    shared: Arc<SharedState>,
    handle: Option<JoinHandle<()>>,
}

impl NativeRecorder {
    /// Start recording `mon_rect` (or sub-`region`, optionally tracking `target_hwnd`) to
    /// `%USERPROFILE%\Videos\Captures\Lumo YYYY-MM-DD HHMMSS.mp4`, with a smoothly glowing red
    /// click-through border around the recorded bounds (excluded from capture).
    pub fn start(
        mon_rect: (i32, i32, i32, i32),
        region: Option<(i32, i32, i32, i32)>,
        target_hwnd: Option<isize>,
        cfg: CaptureConfig,
        on_finished: impl FnOnce(std::result::Result<PathBuf, String>) + Send + 'static,
    ) -> std::result::Result<NativeRecorder, String> {
        let out_dir = default_captures_dir();
        std::fs::create_dir_all(&out_dir)
            .map_err(|e| format!("Could not create Captures folder: {e}"))?;
        let out_path = unique_capture_path(&out_dir);

        let (initial_crop, _) = compute_recording_geometry(mon_rect, region, &cfg);
        let shared = Arc::new(SharedState {
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            active: AtomicBool::new(true),
            elapsed_ms: AtomicU64::new(0),
            fps_x10: AtomicU32::new(0),
            crop_x: AtomicI32::new(initial_crop.0 as i32),
            crop_y: AtomicI32::new(initial_crop.1 as i32),
        });

        // Spawn smoothly glowing red border overlay (excluded from capture via WDA_EXCLUDEFROMCAPTURE).
        let border_shared = Arc::clone(&shared);
        let is_fullscreen = region.is_none() && target_hwnd.is_none();
        let _ = std::thread::Builder::new()
            .name("lumo-rec-border".into())
            .spawn(move || {
                run_recording_border(mon_rect, initial_crop, is_fullscreen, target_hwnd, border_shared);
            });

        let s_thread = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("lumo-recorder".into())
            .spawn(move || {
                let res = record_worker(mon_rect, region, target_hwnd, cfg, out_path, &s_thread);
                s_thread.active.store(false, Ordering::SeqCst);
                s_thread.stop.store(true, Ordering::SeqCst);
                on_finished(res);
            })
            .map_err(|e| {
                shared.stop.store(true, Ordering::SeqCst);
                format!("Could not spawn recorder thread: {e}")
            })?;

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
// Fast 64×64 Cursor Overlay Compositor for DXGI Desktop Duplication
// ---------------------------------------------------------------------------

struct CursorOverlay {
    screen_dc: windows::Win32::Graphics::Gdi::HDC,
    mem_dc: windows::Win32::Graphics::Gdi::HDC,
    bmp: windows::Win32::Graphics::Gdi::HBITMAP,
    old: windows::Win32::Graphics::Gdi::HGDIOBJ,
    patch: Vec<u8>,
    saved: Vec<u8>,
}

struct CursorRestore {
    px0: usize,
    py0: usize,
    copy_w: usize,
    copy_h: usize,
}

impl CursorOverlay {
    const PATCH: usize = 96;

    fn try_new() -> Option<Self> {
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return None;
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                ReleaseDC(None, screen_dc);
                return None;
            }
            let bmp = CreateCompatibleBitmap(screen_dc, Self::PATCH as i32, Self::PATCH as i32);
            if bmp.is_invalid() {
                let _ = DeleteDC(mem_dc);
                ReleaseDC(None, screen_dc);
                return None;
            }
            let old = SelectObject(mem_dc, bmp.into());
            Some(Self {
                screen_dc,
                mem_dc,
                bmp,
                old,
                patch: vec![0u8; Self::PATCH * Self::PATCH * 4],
                saved: vec![0u8; Self::PATCH * Self::PATCH * 4],
            })
        }
    }

    /// Composite the live Windows mouse cursor directly onto a top-down BGRA buffer (`buf_w × buf_h`)
    /// whose top-left pixel sits at desktop `(origin_x, origin_y)`. Saves only the touched ≤96×96
    /// patch so `restore()` undoes the stamp cleanly with zero full-screen copy!
    fn composite(
        &mut self,
        buf: &mut [u8],
        buf_w: u32,
        buf_h: u32,
        origin_x: i32,
        origin_y: i32,
    ) -> Option<CursorRestore> {
        unsafe {
            let mut ci = CURSORINFO {
                cbSize: size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if GetCursorInfo(&mut ci).is_err()
                || (ci.flags.0 & CURSOR_SHOWING.0) == 0
                || ci.hCursor.is_invalid()
            {
                return None;
            }
            let mut ii = ICONINFO::default();
            let (mut hx, mut hy) = (0i32, 0i32);
            if GetIconInfo(HICON(ci.hCursor.0), &mut ii).is_ok() {
                hx = ii.xHotspot as i32;
                hy = ii.yHotspot as i32;
                if !ii.hbmColor.is_invalid() {
                    let _ = DeleteObject(ii.hbmColor.into());
                }
                if !ii.hbmMask.is_invalid() {
                    let _ = DeleteObject(ii.hbmMask.into());
                }
            }
            let cx = ci.ptScreenPos.x - origin_x - hx;
            let cy = ci.ptScreenPos.y - origin_y - hy;
            let bw = buf_w as i32;
            let bh = buf_h as i32;
            let p = Self::PATCH as i32;
            if cx >= bw || cy >= bh || cx + p <= 0 || cy + p <= 0 {
                return None;
            }
            let px0 = cx.clamp(0, (bw - 1).max(0));
            let py0 = cy.clamp(0, (bh - 1).max(0));
            let copy_w = (bw - px0).min(p).max(0) as usize;
            let copy_h = (bh - py0).min(p).max(0) as usize;
            if copy_w == 0 || copy_h == 0 {
                return None;
            }
            self.patch.fill(0);
            let stride = (buf_w as usize) * 4;
            let p_stride = Self::PATCH * 4;
            for row in 0..copy_h {
                let s_off = (py0 as usize + row) * stride + (px0 as usize) * 4;
                let d_off = row * p_stride;
                let len = copy_w * 4;
                if s_off + len <= buf.len() {
                    let slice = &buf[s_off..s_off + len];
                    self.patch[d_off..d_off + len].copy_from_slice(slice);
                    self.saved[d_off..d_off + len].copy_from_slice(slice);
                }
            }
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: Self::PATCH as i32,
                    biHeight: -(Self::PATCH as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            SetDIBits(
                Some(self.mem_dc),
                self.bmp,
                0,
                Self::PATCH as u32,
                self.patch.as_ptr() as _,
                &bi,
                DIB_RGB_COLORS,
            );
            let _ = DrawIconEx(
                self.mem_dc,
                cx - px0,
                cy - py0,
                HICON(ci.hCursor.0),
                0,
                0,
                0,
                None,
                DI_NORMAL,
            );
            if GetDIBits(
                self.mem_dc,
                self.bmp,
                0,
                Self::PATCH as u32,
                Some(self.patch.as_mut_ptr() as _),
                &mut bi,
                DIB_RGB_COLORS,
            ) != 0
            {
                for row in 0..copy_h {
                    let s_off = row * p_stride;
                    let d_off = (py0 as usize + row) * stride + (px0 as usize) * 4;
                    let len = copy_w * 4;
                    if d_off + len <= buf.len() {
                        buf[d_off..d_off + len].copy_from_slice(&self.patch[s_off..s_off + len]);
                    }
                }
                return Some(CursorRestore { px0: px0 as usize, py0: py0 as usize, copy_w, copy_h });
            }
            None
        }
    }

    fn restore(&self, buf: &mut [u8], buf_w: u32, r: CursorRestore) {
        let stride = (buf_w as usize) * 4;
        let p_stride = Self::PATCH * 4;
        let len = r.copy_w * 4;
        for row in 0..r.copy_h {
            let s_off = row * p_stride;
            let d_off = (r.py0 + row) * stride + r.px0 * 4;
            if d_off + len <= buf.len() {
                buf[d_off..d_off + len].copy_from_slice(&self.saved[s_off..s_off + len]);
            }
        }
    }
}

impl Drop for CursorOverlay {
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

const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT_GUID: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

#[derive(Clone, Copy)]
struct AudioFormatInfo {
    sample_rate: u32,
    channels: u16,
    bits: u16,
    is_float: bool,
}

fn convert_audio_to_48k_stereo_i16(
    raw: &[u8],
    frames: usize,
    fmt: AudioFormatInfo,
    out: &mut Vec<i16>,
) {
    if frames == 0 || fmt.channels == 0 || fmt.sample_rate == 0 {
        return;
    }
    let ch = fmt.channels as usize;
    let bps = (fmt.bits as usize) / 8;
    if bps == 0 {
        return;
    }
    let frame_bytes = ch * bps;
    let avail_frames = frames.min(raw.len() / frame_bytes);
    if avail_frames == 0 {
        return;
    }

    let sample_at = |f: usize, c: usize| -> i16 {
        let off = f * frame_bytes + c.min(ch - 1) * bps;
        if fmt.is_float && bps == 4 {
            let v = f32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);
            (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
        } else if bps == 2 {
            i16::from_le_bytes([raw[off], raw[off + 1]])
        } else if bps == 3 {
            i16::from_le_bytes([raw[off + 1], raw[off + 2]])
        } else if bps == 4 {
            let v = i32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);
            (v >> 16) as i16
        } else {
            0
        }
    };

    if fmt.sample_rate == AUDIO_SR {
        out.reserve(avail_frames * 2);
        for f in 0..avail_frames {
            let l = sample_at(f, 0);
            let r = if ch >= 2 { sample_at(f, 1) } else { l };
            out.push(l);
            out.push(r);
        }
        return;
    }

    // Linear resampling to 48 kHz stereo i16.
    let out_frames = ((avail_frames as u64 * AUDIO_SR as u64) / fmt.sample_rate as u64).max(1) as usize;
    let ratio = (avail_frames as f64) / (out_frames as f64);
    out.reserve(out_frames * 2);
    for of in 0..out_frames {
        let pos = of as f64 * ratio;
        let i0 = (pos.floor() as usize).min(avail_frames - 1);
        let i1 = (i0 + 1).min(avail_frames - 1);
        let frac = (pos - i0 as f64) as f32;
        let l0 = sample_at(i0, 0) as f32;
        let l1 = sample_at(i1, 0) as f32;
        let r0 = sample_at(i0, if ch >= 2 { 1 } else { 0 }) as f32;
        let r1 = sample_at(i1, if ch >= 2 { 1 } else { 0 }) as f32;
        out.push((l0 + (l1 - l0) * frac).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16);
        out.push((r0 + (r1 - r0) * frac).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16);
    }
}

struct WasapiCapture {
    client: IAudioClient,
    cap: IAudioCaptureClient,
    fmt: AudioFormatInfo,
    native_pcm48: bool,
}

impl WasapiCapture {
    fn try_open(loopback: bool) -> Option<Self> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let flow = if loopback { eRender } else { eCapture };
            let dev = enumerator.GetDefaultAudioEndpoint(flow, eConsole).ok()?;

            // Fast path: ask WASAPI to auto-convert directly into 48kHz stereo PCM16.
            let target_fmt = WAVEFORMATEX {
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
            if let Ok(client) = dev.Activate::<IAudioClient>(CLSCTX_ALL, None) {
                if client
                    .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &target_fmt, None)
                    .is_ok()
                {
                    if let Ok(cap) = client.GetService::<IAudioCaptureClient>() {
                        if client.Start().is_ok() {
                            return Some(Self {
                                client,
                                cap,
                                fmt: AudioFormatInfo {
                                    sample_rate: AUDIO_SR,
                                    channels: AUDIO_CH,
                                    bits: AUDIO_BITS,
                                    is_float: false,
                                },
                                native_pcm48: true,
                            });
                        }
                    }
                }
            }

            // Universal fallback: open in the endpoint's native MixFormat (works on every Windows driver!)
            // and convert/resample to 48kHz stereo PCM16 in Rust.
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None).ok()?;
            let mix_ptr = client.GetMixFormat().ok()?;
            let mix = *mix_ptr;
            let is_float = if mix.wFormatTag == WAVE_FORMAT_IEEE_FLOAT_TAG {
                true
            } else if mix.wFormatTag == WAVE_FORMAT_EXTENSIBLE_TAG {
                let ext = &*(mix_ptr as *const WAVEFORMATEXTENSIBLE);
                let sub = ext.SubFormat;
                sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT_GUID
            } else {
                false
            };
            let fmt_info = AudioFormatInfo {
                sample_rate: mix.nSamplesPerSec,
                channels: mix.nChannels,
                bits: mix.wBitsPerSample,
                is_float,
            };
            let fb_flags = if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
            let init_ok = client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, fb_flags, 1_000_000, 0, mix_ptr, None)
                .is_ok();
            CoTaskMemFree(Some(mix_ptr as *const _));
            if !init_ok {
                return None;
            }
            let cap: IAudioCaptureClient = client.GetService().ok()?;
            client.Start().ok()?;
            Some(Self {
                client,
                cap,
                fmt: fmt_info,
                native_pcm48: false,
            })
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
                let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null();
                if self.native_pcm48 {
                    let samples = (frames as usize) * (AUDIO_CH as usize);
                    if silent {
                        out.resize(out.len() + samples, 0);
                    } else {
                        let slice = std::slice::from_raw_parts(data as *const i16, samples);
                        out.extend_from_slice(slice);
                    }
                } else if silent {
                    let out_frames = ((frames as u64 * AUDIO_SR as u64) / self.fmt.sample_rate.max(1) as u64) as usize;
                    out.resize(out.len() + out_frames * (AUDIO_CH as usize), 0);
                } else {
                    let frame_bytes = (self.fmt.channels as usize) * ((self.fmt.bits as usize) / 8);
                    let byte_len = (frames as usize) * frame_bytes;
                    let raw = std::slice::from_raw_parts(data as *const u8, byte_len);
                    convert_audio_to_48k_stereo_i16(raw, frames as usize, self.fmt, out);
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
// Smoothly Glowing Red Recording Border + Click-Through REC Badge Overlay
// (Excluded from capture via WDA_EXCLUDEFROMCAPTURE so it NEVER appears in MP4)
// ---------------------------------------------------------------------------

const BORDER_GLOW_PAD: i32 = 14;

/// Desktop `(left, top, right, bottom)` rectangle.
pub type IntRect = (i32, i32, i32, i32);

/// Compute the desktop rectangle for the recording border layered window, the inner recorded
/// rectangle in window-local coordinates, and the monitor clip rectangle in window-local coords.
/// For region/window modes, window dimensions stay strictly constant `(crop.2 + 2*pad, crop.3 + 2*pad)`
/// so dragging a tracked window to or from any monitor edge NEVER stalls border movement!
pub fn compute_border_window_rect(
    mon_rect: IntRect,
    crop: (u32, u32, u32, u32),
    is_fullscreen: bool,
    pad: i32,
) -> (IntRect, IntRect, IntRect) {
    if is_fullscreen {
        let w = (mon_rect.2 - mon_rect.0).max(2);
        let h = (mon_rect.3 - mon_rect.1).max(2);
        return (mon_rect, (0, 0, w, h), (0, 0, w, h));
    }
    let pad = pad.max(6);
    let rl = mon_rect.0 + crop.0 as i32;
    let rt = mon_rect.1 + crop.1 as i32;
    let rr = rl + crop.2 as i32;
    let rb = rt + crop.3 as i32;
    let wl = rl - pad;
    let wt = rt - pad;
    let wr = rr + pad;
    let wb = rb + pad;
    let inner = (pad, pad, pad + crop.2 as i32, pad + crop.3 as i32);
    let mon_clip = (mon_rect.0 - wl, mon_rect.1 - wt, mon_rect.2 - wl, mon_rect.3 - wt);
    ((wl, wt, wr, wb), inner, mon_clip)
}

/// Clamp a live tracked window's top-left origin so fixed `(crop_w, crop_h)` stays inside `mon_rect`.
pub fn clamp_tracked_origin(
    mon_rect: IntRect,
    win_lt: (i32, i32),
    crop_wh: (u32, u32),
) -> (u32, u32) {
    let mon_w = (mon_rect.2 - mon_rect.0).max(2);
    let mon_h = (mon_rect.3 - mon_rect.1).max(2);
    let max_x = (mon_w - crop_wh.0 as i32).max(0);
    let max_y = (mon_h - crop_wh.1 as i32).max(0);
    let rx = (win_lt.0 - mon_rect.0).clamp(0, max_x) as u32;
    let ry = (win_lt.1 - mon_rect.1).clamp(0, max_y) as u32;
    (rx, ry)
}

fn query_window_origin(hwnd_raw: isize) -> Option<(i32, i32)> {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rc as *mut _ as _,
            size_of::<RECT>() as u32,
        )
        .is_err()
            && GetWindowRect(hwnd, &mut rc).is_err()
        {
            return None;
        }
        Some((rc.left, rc.top))
    }
}

unsafe extern "system" fn border_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Premultiply & write one BGRA pixel into top-down DIB buffer.
#[inline]
#[allow(clippy::too_many_arguments)]
fn put_premul_bgra(buf: &mut [u8], w: usize, x: i32, y: i32, r: f32, g: f32, b: f32, a: f32) {
    if x < 0 || y < 0 || x >= w as i32 {
        return;
    }
    let a = a.clamp(0.0, 1.0);
    let off = (y as usize * w + x as usize) * 4;
    if off + 3 >= buf.len() {
        return;
    }
    buf[off] = (b * a * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[off + 1] = (g * a * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[off + 2] = (r * a * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[off + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// Alpha-blend a premultiplied source color `(r, g, b, a)` over an existing premultiplied pixel.
#[inline]
#[allow(clippy::too_many_arguments)]
fn blend_premul_bgra(buf: &mut [u8], w: usize, x: i32, y: i32, r: f32, g: f32, b: f32, a: f32) {
    if x < 0 || y < 0 || x >= w as i32 || a <= 0.001 {
        return;
    }
    let off = (y as usize * w + x as usize) * 4;
    if off + 3 >= buf.len() {
        return;
    }
    let a = a.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let db = buf[off] as f32 / 255.0;
    let dg = buf[off + 1] as f32 / 255.0;
    let dr = buf[off + 2] as f32 / 255.0;
    let da = buf[off + 3] as f32 / 255.0;
    let ob = b * a + db * inv;
    let og = g * a + dg * inv;
    let or = r * a + dr * inv;
    let oa = a + da * inv;
    buf[off] = (ob * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[off + 1] = (og * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[off + 2] = (or * 255.0).round().clamp(0.0, 255.0) as u8;
    buf[off + 3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// Anti-aliased rounded vector stroke segment for DPI-scaled crisp pill typography.
#[allow(clippy::too_many_arguments)]
fn draw_aa_glyph_seg(
    buf: &mut [u8],
    w: usize,
    h: usize,
    p0: (f32, f32),
    p1: (f32, f32),
    rad: f32,
    alpha: f32,
) {
    let min_x = ((p0.0.min(p1.0) - rad - 1.0).floor() as i32).max(0);
    let max_x = ((p0.0.max(p1.0) + rad + 1.0).ceil() as i32).min(w as i32 - 1);
    let min_y = ((p0.1.min(p1.1) - rad - 1.0).floor() as i32).max(0);
    let max_y = ((p0.1.max(p1.1) + rad + 1.0).ceil() as i32).min(h as i32 - 1);
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let len_sq = dx * dx + dy * dy;
    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let t = if len_sq > 1e-5 {
                (((fx - p0.0) * dx + (fy - p0.1) * dy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = ((fx - (p0.0 + t * dx)).powi(2) + (fy - (p0.1 + t * dy)).powi(2)).sqrt();
            if d < rad + 0.85 {
                let cov = ((rad + 0.5 - d) / 1.0).clamp(0.0, 1.0);
                blend_premul_bgra(buf, w, px, py, 0.96, 0.96, 0.98, alpha * cov);
            }
        }
    }
}

type GlyphSeg = ((f32, f32), (f32, f32));

/// Crisp DPI-scaled vector strokes for `R E C P A U 0-9 :` inside the click-through `● REC MM:SS` pill.
fn border_vector_glyph(ch: char) -> &'static [GlyphSeg] {
    match ch {
        'R' => &[((0.0, 1.0), (0.0, 0.0)), ((0.0, 0.0), (0.75, 0.0)), ((0.75, 0.0), (0.95, 0.15)), ((0.95, 0.15), (0.95, 0.38)), ((0.95, 0.38), (0.75, 0.52)), ((0.75, 0.52), (0.0, 0.52)), ((0.55, 0.52), (0.98, 1.0))],
        'E' => &[((0.92, 0.0), (0.05, 0.0)), ((0.05, 0.0), (0.05, 1.0)), ((0.05, 1.0), (0.94, 1.0)), ((0.05, 0.5), (0.80, 0.5))],
        'C' => &[((0.94, 0.16), (0.72, 0.0)), ((0.72, 0.0), (0.28, 0.0)), ((0.28, 0.0), (0.04, 0.22)), ((0.04, 0.22), (0.04, 0.78)), ((0.04, 0.78), (0.28, 1.0)), ((0.28, 1.0), (0.72, 1.0)), ((0.72, 1.0), (0.94, 0.84))],
        'P' => &[((0.05, 1.0), (0.05, 0.0)), ((0.05, 0.0), (0.74, 0.0)), ((0.74, 0.0), (0.95, 0.16)), ((0.95, 0.16), (0.95, 0.40)), ((0.95, 0.40), (0.74, 0.55)), ((0.74, 0.55), (0.05, 0.55))],
        'A' => &[((0.0, 1.0), (0.48, 0.0)), ((0.48, 0.0), (0.96, 1.0)), ((0.18, 0.68), (0.78, 0.68))],
        'U' => &[((0.05, 0.0), (0.05, 0.76)), ((0.05, 0.76), (0.28, 1.0)), ((0.28, 1.0), (0.72, 1.0)), ((0.72, 1.0), (0.95, 0.76)), ((0.95, 0.76), (0.95, 0.0))],
        '0' => &[((0.26, 0.0), (0.74, 0.0)), ((0.74, 0.0), (0.95, 0.22)), ((0.95, 0.22), (0.95, 0.78)), ((0.95, 0.78), (0.74, 1.0)), ((0.74, 1.0), (0.26, 1.0)), ((0.26, 1.0), (0.05, 0.78)), ((0.05, 0.78), (0.05, 0.22)), ((0.05, 0.22), (0.26, 0.0))],
        '1' => &[((0.22, 0.20), (0.55, 0.0)), ((0.55, 0.0), (0.55, 1.0)), ((0.18, 1.0), (0.88, 1.0))],
        '2' => &[((0.08, 0.22), (0.28, 0.0)), ((0.28, 0.0), (0.74, 0.0)), ((0.74, 0.0), (0.94, 0.18)), ((0.94, 0.18), (0.94, 0.36)), ((0.94, 0.36), (0.05, 1.0)), ((0.05, 1.0), (0.96, 1.0))],
        '3' => &[((0.10, 0.14), (0.30, 0.0)), ((0.30, 0.0), (0.74, 0.0)), ((0.74, 0.0), (0.94, 0.16)), ((0.94, 0.16), (0.94, 0.34)), ((0.94, 0.34), (0.70, 0.48)), ((0.40, 0.48), (0.70, 0.48)), ((0.70, 0.48), (0.96, 0.64)), ((0.96, 0.64), (0.96, 0.84)), ((0.96, 0.84), (0.74, 1.0)), ((0.74, 1.0), (0.28, 1.0)), ((0.28, 1.0), (0.08, 0.86))],
        '4' => &[((0.72, 1.0), (0.72, 0.0)), ((0.72, 0.0), (0.04, 0.68)), ((0.04, 0.68), (0.96, 0.68))],
        '5' => &[((0.90, 0.0), (0.12, 0.0)), ((0.12, 0.0), (0.08, 0.44)), ((0.08, 0.44), (0.72, 0.44)), ((0.72, 0.44), (0.94, 0.60)), ((0.94, 0.60), (0.94, 0.82)), ((0.94, 0.82), (0.72, 1.0)), ((0.72, 1.0), (0.24, 1.0)), ((0.24, 1.0), (0.06, 0.86))],
        '6' => &[((0.86, 0.12), (0.64, 0.0)), ((0.64, 0.0), (0.28, 0.0)), ((0.28, 0.0), (0.06, 0.24)), ((0.06, 0.24), (0.06, 0.78)), ((0.06, 0.78), (0.28, 1.0)), ((0.28, 1.0), (0.74, 1.0)), ((0.74, 1.0), (0.94, 0.80)), ((0.94, 0.80), (0.94, 0.60)), ((0.94, 0.60), (0.72, 0.44)), ((0.72, 0.44), (0.06, 0.44))],
        '7' => &[((0.06, 0.0), (0.96, 0.0)), ((0.96, 0.0), (0.36, 1.0))],
        '8' => &[((0.28, 0.0), (0.72, 0.0)), ((0.72, 0.0), (0.92, 0.16)), ((0.92, 0.16), (0.92, 0.34)), ((0.92, 0.34), (0.72, 0.48)), ((0.72, 0.48), (0.28, 0.48)), ((0.28, 0.48), (0.08, 0.34)), ((0.08, 0.34), (0.08, 0.16)), ((0.08, 0.16), (0.28, 0.0)), ((0.28, 0.48), (0.06, 0.64)), ((0.06, 0.64), (0.06, 0.84)), ((0.06, 0.84), (0.28, 1.0)), ((0.28, 1.0), (0.72, 1.0)), ((0.72, 1.0), (0.94, 0.84)), ((0.94, 0.84), (0.94, 0.64)), ((0.94, 0.64), (0.72, 0.48))],
        '9' => &[((0.12, 0.88), (0.34, 1.0)), ((0.34, 1.0), (0.72, 1.0)), ((0.72, 1.0), (0.94, 0.76)), ((0.94, 0.76), (0.94, 0.22)), ((0.94, 0.22), (0.72, 0.0)), ((0.72, 0.0), (0.28, 0.0)), ((0.28, 0.0), (0.06, 0.20)), ((0.06, 0.20), (0.06, 0.40)), ((0.06, 0.40), (0.28, 0.56)), ((0.28, 0.56), (0.94, 0.56))],
        ':' => &[((0.5, 0.26), (0.5, 0.30)), ((0.5, 0.72), (0.5, 0.76))],
        _ => &[],
    }
}

/// Paint ONLY the 4 glowing border strips (leaving the center 100% transparent zeros) + a sleek
/// DPI-scaled `● REC  MM:SS` indicator pill so CPU usage stays tiny while looking razor-sharp.
#[allow(clippy::too_many_arguments)]
fn paint_glowing_border(
    buf: &mut [u8],
    w: usize,
    h: usize,
    inner: (i32, i32, i32, i32),
    mon_clip: (i32, i32, i32, i32),
    is_fullscreen: bool,
    k: f32,
    pad: i32,
    pulse: f32,
    fade: f32,
    pause_blend: f32,
    elapsed_secs: u64,
    paused: bool,
) {
    let glow_r = pad.max(6) as f32;
    let (il, it, ir, ib) = inner;
    let (cl, ct, cr, cb) = mon_clip;
    // Smooth crimson (#EF4444 -> #FF453A) transitioning cleanly to warm amber (#F59E0B) when paused.
    let red_r = 0.96 + 0.04 * pulse;
    let red_g = 0.22 + 0.08 * pulse;
    let red_b = 0.24 + 0.05 * pulse;
    let col_r = red_r + (0.96 - red_r) * pause_blend;
    let col_g = red_g + (0.62 - red_g) * pause_blend;
    let col_b = red_b + (0.04 - red_b) * pause_blend;

    let core_alpha = (0.76 + 0.22 * pulse) * fade;
    let bloom_alpha = (0.38 + 0.26 * pulse) * fade;
    let core_w = (2.2 * k).max(2.0);
    let corner_r = 10.0 * k;
    let inward_rim = (6.5 * k).ceil();

    let touch_l = il <= cl;
    let touch_t = it <= ct;
    let touch_r = ir >= cr;
    let touch_b = ib >= cb;

    let eval_pixel = |px: i32, py: i32| -> f32 {
        if px < cl || px >= cr || py < ct || py >= cb {
            return 0.0;
        }
        let d = if is_fullscreen {
            let dl = (px - cl) as f32;
            let dr = (cr - 1 - px) as f32;
            let dt = (py - ct) as f32;
            let db = (cb - 1 - py) as f32;
            let d_edge = dl.min(dr).min(dt).min(db);
            let corner_x = dl.min(dr);
            let corner_y = dt.min(db);
            if corner_x < corner_r && corner_y < corner_r {
                let cx = corner_r - corner_x;
                let cy = corner_r - corner_y;
                (corner_r - (cx * cx + cy * cy).sqrt()).max(0.0).min(d_edge)
            } else {
                d_edge
            }
        } else {
            let dx = if px < il {
                (il - px) as f32
            } else if px >= ir {
                (px - ir + 1) as f32
            } else {
                0.0
            };
            let dy = if py < it {
                (it - py) as f32
            } else if py >= ib {
                (py - ib + 1) as f32
            } else {
                0.0
            };
            if dx == 0.0 && dy == 0.0 {
                // For any edge touching the monitor boundary, paint a crisp inward glowing rim!
                let mut edge_in = 999.0f32;
                if touch_l { edge_in = edge_in.min((px - il) as f32); }
                if touch_t { edge_in = edge_in.min((py - it) as f32); }
                if touch_r { edge_in = edge_in.min((ir - 1 - px) as f32); }
                if touch_b { edge_in = edge_in.min((ib - 1 - py) as f32); }
                if edge_in < inward_rim {
                    edge_in
                } else {
                    return 0.0;
                }
            } else {
                (dx * dx + dy * dy).sqrt()
            }
        };
        if d > glow_r {
            return 0.0;
        }
        let core = if d <= core_w {
            1.0
        } else if d < core_w + 1.3 {
            1.0 - (d - core_w) / 1.3
        } else {
            0.0
        };
        let t = (d / glow_r).clamp(0.0, 1.0);
        let bloom = (1.0 - t).powf(2.35);
        (core * core_alpha + bloom * bloom_alpha).clamp(0.0, 1.0)
    };

    let rim_i = inward_rim as i32 + 2;
    let top_band = (it + rim_i).max(pad + 4).min(h as i32) as usize;
    let bot_start = ((ib - rim_i).min(h as i32 - (pad + 4)).max(top_band as i32)).clamp(0, h as i32) as usize;
    let left_band = (il + rim_i).max(pad + 4).min(w as i32) as usize;
    let right_start = ((ir - rim_i).min(w as i32 - (pad + 4)).max(left_band as i32)).clamp(0, w as i32) as usize;

    for y in 0..top_band {
        for x in 0..w {
            let a = eval_pixel(x as i32, y as i32);
            put_premul_bgra(buf, w, x as i32, y as i32, col_r, col_g, col_b, a);
        }
    }
    for y in bot_start..h {
        for x in 0..w {
            let a = eval_pixel(x as i32, y as i32);
            put_premul_bgra(buf, w, x as i32, y as i32, col_r, col_g, col_b, a);
        }
    }
    for y in top_band..bot_start {
        for x in 0..left_band {
            let a = eval_pixel(x as i32, y as i32);
            put_premul_bgra(buf, w, x as i32, y as i32, col_r, col_g, col_b, a);
        }
        for x in right_start..w {
            let a = eval_pixel(x as i32, y as i32);
            put_premul_bgra(buf, w, x as i32, y as i32, col_r, col_g, col_b, a);
        }
    }

    // Sleek DPI-scaled click-through `● REC  00:12` indicator pill (excluded from capture via WDA_EXCLUDEFROMCAPTURE).
    let pill_w = (112.0 * k).round() as i32;
    let pill_h = (28.0 * k).round() as i32;
    let inner_w = ir - il;
    let inner_h = ib - it;
    if inner_w >= pill_w + (24.0 * k) as i32 && inner_h >= pill_h + (20.0 * k) as i32 {
        let (px, py) = if is_fullscreen {
            (cr - pill_w - (18.0 * k) as i32, ct + (16.0 * k) as i32)
        } else {
            (
                ((il + ir) / 2 - pill_w / 2).clamp(cl + 8, (cr - pill_w - 8).max(cl + 8)),
                (it + (10.0 * k) as i32).clamp(ct + 8, (cb - pill_h - 8).max(ct + 8)),
            )
        };
        let rad = (pill_h as f32) * 0.5;
        let bg_a = 0.90 * fade;
        let rim_t = (1.3 * k).max(1.1);
        for yy in py.max(0)..(py + pill_h).min(h as i32) {
            for xx in px.max(0)..(px + pill_w).min(w as i32) {
                let base_a = eval_pixel(xx, yy);
                put_premul_bgra(buf, w, xx, yy, col_r, col_g, col_b, base_a);
                let lx = (xx - px) as f32 + 0.5;
                let ly = (yy - py) as f32 + 0.5;
                let cx = lx.clamp(rad, pill_w as f32 - rad);
                let cy = ly.clamp(rad, pill_h as f32 - rad);
                let dist = ((lx - cx).powi(2) + (ly - cy).powi(2)).sqrt();
                if dist <= rad + 0.5 {
                    let cov = (rad + 0.5 - dist).clamp(0.0, 1.0);
                    blend_premul_bgra(buf, w, xx, yy, 0.067, 0.067, 0.082, bg_a * cov);
                    if dist >= rad - rim_t {
                        let rim = ((dist - (rad - rim_t)) / rim_t).clamp(0.0, 1.0) * cov;
                        blend_premul_bgra(buf, w, xx, yy, col_r, col_g, col_b, (0.50 + 0.25 * pulse) * fade * rim);
                    }
                }
            }
        }
        // Pulsing crimson / amber recording dot with soft luminous halo
        let dot_cx = px as f32 + 15.0 * k;
        let dot_cy = py as f32 + pill_h as f32 * 0.5;
        let dot_r = 4.2 * k;
        let halo_r = 3.5 * k;
        let d_pad = (dot_r + halo_r + 1.5).ceil() as i32;
        for yy in (dot_cy as i32 - d_pad).max(0)..=(dot_cy as i32 + d_pad).min(h as i32 - 1) {
            for xx in (dot_cx as i32 - d_pad).max(0)..=(dot_cx as i32 + d_pad).min(w as i32 - 1) {
                let d = ((xx as f32 + 0.5 - dot_cx).powi(2) + (yy as f32 + 0.5 - dot_cy).powi(2)).sqrt();
                if d <= dot_r + halo_r {
                    if d <= dot_r + 0.5 {
                        let cov = (dot_r + 0.5 - d).clamp(0.0, 1.0);
                        blend_premul_bgra(buf, w, xx, yy, col_r, col_g, col_b, (0.82 + 0.18 * pulse) * fade * cov);
                    } else {
                        let halo = (1.0 - (d - dot_r) / halo_r).powi(2) * (0.48 * pulse) * fade;
                        blend_premul_bgra(buf, w, xx, yy, col_r, col_g, col_b, halo);
                    }
                }
            }
        }
        // Crisp DPI-scaled anti-aliased tabular label: `REC 00:12` or `PAU 00:12`
        let mins = (elapsed_secs / 60).min(99);
        let secs = elapsed_secs % 60;
        let label = if paused {
            format!("PAU {:02}:{:02}", mins, secs)
        } else {
            format!("REC {:02}:{:02}", mins, secs)
        };
        let gh = 9.0 * k;
        let gw = 5.4 * k;
        let stroke_r = (0.78 * k).max(0.65);
        let mut tx = px as f32 + 27.5 * k;
        let ty = py as f32 + (pill_h as f32 - gh) * 0.5;
        for ch in label.chars() {
            for &(a, b) in border_vector_glyph(ch) {
                draw_aa_glyph_seg(
                    buf,
                    w,
                    h,
                    (tx + a.0 * gw, ty + a.1 * gh),
                    (tx + b.0 * gw, ty + b.1 * gh),
                    stroke_r,
                    0.95 * fade,
                );
            }
            tx += match ch {
                ' ' => 4.8 * k,
                ':' => 5.0 * k,
                _ => 7.8 * k,
            };
        }
    }
}

fn run_recording_border(
    mon_rect: (i32, i32, i32, i32),
    initial_crop: (u32, u32, u32, u32),
    is_fullscreen: bool,
    target_hwnd: Option<isize>,
    shared: Arc<SharedState>,
) {
    let k = crate::capture::query_monitor_scale(mon_rect);
    let pad = (BORDER_GLOW_PAD as f32 * k).round() as i32;
    let ((mut wl, mut wt, wr, wb), inner, mut mon_clip) =
        compute_border_window_rect(mon_rect, initial_crop, is_fullscreen, pad);
    let w = (wr - wl).max(2) as usize;
    let h = (wb - wt).max(2) as usize;

    let class_name: PCWSTR = w!("LumoRecordingBorder");
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(border_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            class_name,
            w!("Lumo Recording Border"),
            WS_POPUP,
            wl,
            wt,
            w as i32,
            h as i32,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            return;
        };

        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(mem_dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            let _ = DestroyWindow(hwnd);
            return;
        };
        let old = SelectObject(mem_dc, dib.into());
        let buf = std::slice::from_raw_parts_mut(bits as *mut u8, w * h * 4);
        buf.fill(0);

        let started = Instant::now();
        let mut stop_at: Option<Instant> = None;
        let mut pause_blend = 0.0f32;
        let mut last = started;
        let mut last_present = started - Duration::from_millis(32);
        let mut msg = MSG::default();

        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let now = Instant::now();
            let dt = now.duration_since(last).as_secs_f32().clamp(0.001, 0.05);
            last = now;

            if shared.stop.load(Ordering::Relaxed) && stop_at.is_none() {
                stop_at = Some(now);
            }

            let age = now.duration_since(started).as_secs_f32();
            let fade_in = 1.0 - (1.0 - (age / 0.22).clamp(0.0, 1.0)).powi(3);
            let fade_out = if let Some(sa) = stop_at {
                let t = (now.duration_since(sa).as_secs_f32() / 0.18).clamp(0.0, 1.0);
                if t >= 1.0 {
                    break;
                }
                1.0 - t * t
            } else {
                1.0
            };
            let fade = (fade_in * fade_out).clamp(0.0, 1.0);

            let paused = shared.paused.load(Ordering::Relaxed);
            let pause_target = if paused { 1.0 } else { 0.0 };
            pause_blend += (pause_target - pause_blend) * (dt * 9.0).min(1.0);

            // Smooth breathing crimson glow (~2.4s calm wave).
            let pulse = 0.5 + 0.5 * (age * 2.6).sin();

            // Track live window movement seamlessly across the ENTIRE monitor (including all 4 edges!).
            let mut moved = false;
            if let Some(th) = target_hwnd {
                if let Some(lt) = query_window_origin(th) {
                    let (nx, ny) = clamp_tracked_origin(mon_rect, lt, (initial_crop.2, initial_crop.3));
                    shared.crop_x.store(nx as i32, Ordering::Relaxed);
                    shared.crop_y.store(ny as i32, Ordering::Relaxed);
                    let ((nwl, nwt, _, _), _, nclip) = compute_border_window_rect(
                        mon_rect,
                        (nx, ny, initial_crop.2, initial_crop.3),
                        false,
                        pad,
                    );
                    if nwl != wl || nwt != wt || nclip != mon_clip {
                        wl = nwl;
                        wt = nwt;
                        mon_clip = nclip;
                        moved = true;
                    }
                }
            }

            // Cap layered DIB presents to ~60Hz (unless window moved or fading out) so 144Hz/240Hz
            // monitors stay silky smooth without unnecessary fullscreen DIB copies.
            if moved || stop_at.is_some() || now.duration_since(last_present) >= Duration::from_millis(15) {
                last_present = now;
                let elapsed_secs = shared.elapsed_ms.load(Ordering::Relaxed) / 1000;
                paint_glowing_border(
                    buf,
                    w,
                    h,
                    inner,
                    mon_clip,
                    is_fullscreen,
                    k,
                    pad,
                    pulse,
                    fade,
                    pause_blend,
                    elapsed_secs,
                    paused,
                );

                let pt_dst = POINT { x: wl, y: wt };
                let sz = SIZE { cx: w as i32, cy: h as i32 };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    Some(screen_dc),
                    Some(&pt_dst),
                    Some(&sz),
                    Some(mem_dc),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
            }

            if DwmFlush().is_err() {
                std::thread::sleep(Duration::from_millis(16));
            }
        }

        SelectObject(mem_dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);
        let _ = DestroyWindow(hwnd);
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
) -> std::result::Result<(IMFSinkWriter, u32, Option<u32>, u32), String> {
    let try_build = |use_hw: bool, audio: bool, try_fps: u32| -> windows::core::Result<(IMFSinkWriter, u32, Option<u32>)> {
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
            out_v.SetUINT64(&MF_MT_FRAME_RATE, pack_mf_ratio(try_fps, 1))?;
            out_v.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_mf_ratio(1, 1))?;
            let v_idx = writer.AddStream(&out_v)?;

            // Input video format: RGB32 (bottom-up BGRA matches MFVideoFormat_RGB32 natively!)
            let in_v = MFCreateMediaType()?;
            in_v.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            in_v.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            in_v.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            in_v.SetUINT64(&MF_MT_FRAME_SIZE, pack_mf_ratio(enc_w, enc_h))?;
            in_v.SetUINT64(&MF_MT_FRAME_RATE, pack_mf_ratio(try_fps, 1))?;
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

    // Try hardware MFT first when requested; cleanly fall back to software H.264, 60fps if 120fps
    // exceeds H.264 MFT level limits, and video-only if AAC setup fails.
    let fps_candidates: &[u32] = if fps > 60 { &[fps, 60] } else { &[fps] };
    let attempts: &[(bool, bool)] = match (hw_encode, with_audio) {
        (true, true) => &[(true, true), (false, true), (true, false), (false, false)],
        (true, false) => &[(true, false), (false, false)],
        (false, true) => &[(false, true), (false, false)],
        (false, false) => &[(false, false)],
    };
    let mut last_err = String::new();
    for &try_fps in fps_candidates {
        for &(hw, aud) in attempts {
            match try_build(hw, aud, try_fps) {
                Ok((w, v, a)) => return Ok((w, v, a, try_fps)),
                Err(e) => {
                    let _ = std::fs::remove_file(out_path);
                    last_err = format!("{e}");
                }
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
    target_hwnd: Option<isize>,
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
        let mf_res = run_recording_loop(mon_rect, region, target_hwnd, &cfg, &out_path, shared);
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
    target_hwnd: Option<isize>,
    cfg: &CaptureConfig,
    out_path: &Path,
    shared: &SharedState,
) -> std::result::Result<PathBuf, String> {
    let (mut crop, (enc_w, enc_h)) = compute_recording_geometry(mon_rect, region, cfg);
    let requested_fps = cfg.rec_fps.fps();
    let bitrate = cfg.rec_quality.bitrate_bps(enc_w, enc_h, requested_fps);

    let want_audio = cfg.rec_audio_system || cfg.rec_audio_mic;
    let sys_cap = if cfg.rec_audio_system { WasapiCapture::try_open(true) } else { None };
    let mic_cap = if cfg.rec_audio_mic { WasapiCapture::try_open(false) } else { None };
    let has_audio_src = sys_cap.is_some() || mic_cap.is_some();

    let (writer, v_stream, a_stream, fps) = create_sink_writer(
        out_path,
        enc_w,
        enc_h,
        requested_fps,
        bitrate,
        cfg.rec_hardware_encode,
        want_audio && has_audio_src,
    )?;
    let frame_dur_hns = HNS_PER_SEC / (fps as i64);

    // Always prefer GPU-accelerated DXGI Desktop Duplication (even when `rec_include_cursor` is
    // enabled!) using our zero-copy 96×96 cursor patch compositor, with instant GDI BitBlt fallback.
    let mut dxgi = DxgiCapture::try_new(mon_rect);
    let mut cursor_overlay = if cfg.rec_include_cursor {
        CursorOverlay::try_new()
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
    let mut sys_q: VecDeque<i16> = VecDeque::with_capacity(16384);
    let mut mic_q: VecDeque<i16> = VecDeque::with_capacity(16384);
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
    let dxgi_timeout_ms = if fps >= 120 { 2 } else { 4 };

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
            sys_q.clear();
            mic_q.clear();
            std::thread::sleep(Duration::from_millis(12));
            continue;
        } else if let Some(ps) = pause_started.take() {
            paused_ticks += now_qpc.saturating_sub(ps);
            next_tick = now_qpc;
        }

        // Track live window movement cleanly while preserving exact fixed `(crop.2, crop.3)` for H.264.
        if target_hwnd.is_some() {
            let nx = shared.crop_x.load(Ordering::Relaxed).max(0) as u32;
            let ny = shared.crop_y.load(Ordering::Relaxed).max(0) as u32;
            if nx != crop.0 || ny != crop.1 {
                crop.0 = nx;
                crop.1 = ny;
                gdi.origin_x = mon_rect.0 + crop.0 as i32;
                gdi.origin_y = mon_rect.1 + crop.1 as i32;
            }
        }

        let active_ticks = now_qpc.saturating_sub(start_qpc).saturating_sub(paused_ticks);
        let ts_hns = qpc_delta_to_hns(active_ticks, freq).max(last_video_ts + 1);
        shared.elapsed_ms.store((ts_hns / 10_000).max(0) as u64, Ordering::Relaxed);

        let mut got_frame = false;
        if let Some(ref mut d) = dxgi {
            match d.grab_into(&mut dxgi_full_buf, dxgi_timeout_ms) {
                Ok(updated) => {
                    if (updated || has_first_frame) && !dxgi_full_buf.is_empty() {
                        let restore = if cfg.rec_include_cursor {
                            cursor_overlay.as_mut().and_then(|co| {
                                co.composite(&mut dxgi_full_buf, d.mon_w, d.mon_h, mon_rect.0, mon_rect.1)
                            })
                        } else {
                            None
                        };
                        scale_and_flip_to_rgb32(
                            &dxgi_full_buf,
                            d.mon_w,
                            crop,
                            &mut enc_buf,
                            enc_w,
                            enc_h,
                        );
                        if let (Some(co), Some(r)) = (cursor_overlay.as_ref(), restore) {
                            co.restore(&mut dxgi_full_buf, d.mon_w, r);
                        }
                        got_frame = true;
                        has_first_frame = true;
                    }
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

        // Mix and write WASAPI audio packets via persistent per-stream FIFOs with silence-padded
        // A/V sync so simultaneous system+mic audio never crackles and quiet loopback never stalls!
        if let Some(a_idx) = a_stream {
            if let Some(ref sc) = sys_cap {
                sys_pcm.clear();
                sc.drain_pcm16(&mut sys_pcm);
                sys_q.extend(sys_pcm.iter().copied());
            }
            if let Some(ref mc) = mic_cap {
                mic_pcm.clear();
                mc.drain_pcm16(&mut mic_pcm);
                mic_q.extend(mic_pcm.iter().copied());
            }
            mix_pcm.clear();
            mix_audio_queues(&mut sys_q, &mut mic_q, sys_cap.is_some(), mic_cap.is_some(), &mut mix_pcm);
            let target_samples = ((ts_hns.max(0) as u128 * AUDIO_SR as u128) / HNS_PER_SEC as u128) as u64;
            if mix_pcm.len() >= AUDIO_CH as usize {
                let got_frames = (mix_pcm.len() / AUDIO_CH as usize) as u64;
                if target_samples > audio_samples_written + got_frames + (AUDIO_SR as u64 / 20) {
                    let pad_frames = (target_samples - audio_samples_written - got_frames)
                        .min(AUDIO_SR as u64 / 2);
                    if pad_frames > 0 {
                        let pad_buf = vec![0i16; (pad_frames as usize) * (AUDIO_CH as usize)];
                        let a_ts = (audio_samples_written as u128 * HNS_PER_SEC as u128 / AUDIO_SR as u128) as i64;
                        let a_dur = (pad_frames as u128 * HNS_PER_SEC as u128 / AUDIO_SR as u128) as i64;
                        let raw_bytes = unsafe {
                            std::slice::from_raw_parts(
                                pad_buf.as_ptr() as *const u8,
                                pad_buf.len() * size_of::<i16>(),
                            )
                        };
                        if write_mf_buffer_sample(&writer, a_idx, raw_bytes, a_ts, a_dur).is_ok() {
                            audio_samples_written += pad_frames;
                        }
                    }
                }
                let a_ts = (audio_samples_written as u128 * HNS_PER_SEC as u128 / AUDIO_SR as u128) as i64;
                let a_dur = (got_frames as u128 * HNS_PER_SEC as u128 / AUDIO_SR as u128) as i64;
                let raw_bytes = unsafe {
                    std::slice::from_raw_parts(
                        mix_pcm.as_ptr() as *const u8,
                        mix_pcm.len() * size_of::<i16>(),
                    )
                };
                if write_mf_buffer_sample(&writer, a_idx, raw_bytes, a_ts, a_dur).is_ok() {
                    audio_samples_written += got_frames;
                }
            } else if target_samples > audio_samples_written + (AUDIO_SR as u64 / 25) {
                let pad_frames = (target_samples - audio_samples_written).min(AUDIO_SR as u64 / 10);
                if pad_frames > 0 {
                    mix_pcm.clear();
                    mix_pcm.resize((pad_frames as usize) * (AUDIO_CH as usize), 0);
                    let a_ts = (audio_samples_written as u128 * HNS_PER_SEC as u128 / AUDIO_SR as u128) as i64;
                    let a_dur = (pad_frames as u128 * HNS_PER_SEC as u128 / AUDIO_SR as u128) as i64;
                    let raw_bytes = unsafe {
                        std::slice::from_raw_parts(
                            mix_pcm.as_ptr() as *const u8,
                            mix_pcm.len() * size_of::<i16>(),
                        )
                    };
                    if write_mf_buffer_sample(&writer, a_idx, raw_bytes, a_ts, a_dur).is_ok() {
                        audio_samples_written += pad_frames;
                    }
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

/// Mix persistent system-loopback and microphone PCM16 stereo FIFOs cleanly without dropping
/// samples or injecting per-frame zero holes when packet sizes differ.
fn mix_audio_queues(
    sys_q: &mut VecDeque<i16>,
    mic_q: &mut VecDeque<i16>,
    has_sys: bool,
    has_mic: bool,
    out: &mut Vec<i16>,
) {
    let ch = AUDIO_CH as usize;
    let align = |n: usize| (n / ch) * ch;
    match (has_sys, has_mic) {
        (true, true) => {
            let common = align(sys_q.len().min(mic_q.len()));
            if common >= ch {
                out.reserve(common);
                for _ in 0..common {
                    let s = sys_q.pop_front().unwrap_or(0) as i32;
                    let m = mic_q.pop_front().unwrap_or(0) as i32;
                    out.push((s + m).clamp(i16::MIN as i32, i16::MAX as i32) as i16);
                }
            } else if sys_q.is_empty() && mic_q.len() >= (AUDIO_SR as usize / 100) * ch {
                // Silent loopback (0 packets) while microphone is active -> flush mic cleanly.
                let n = align(mic_q.len());
                out.reserve(n);
                for _ in 0..n {
                    out.push(mic_q.pop_front().unwrap_or(0));
                }
            } else if mic_q.is_empty() && sys_q.len() >= (AUDIO_SR as usize / 100) * ch {
                let n = align(sys_q.len());
                out.reserve(n);
                for _ in 0..n {
                    out.push(sys_q.pop_front().unwrap_or(0));
                }
            }
        }
        (true, false) => {
            let n = align(sys_q.len());
            out.reserve(n);
            for _ in 0..n {
                out.push(sys_q.pop_front().unwrap_or(0));
            }
        }
        (false, true) => {
            let n = align(mic_q.len());
            out.reserve(n);
            for _ in 0..n {
                out.push(mic_q.pop_front().unwrap_or(0));
            }
        }
        (false, false) => {}
    }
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

    #[test]
    fn border_window_rect_stays_constant_size_at_edges_for_smooth_window_tracking() {
        let pad = BORDER_GLOW_PAD;
        // Fullscreen uses exact monitor bounds.
        let (wr, inner, clip) = compute_border_window_rect((0, 0, 1920, 1080), (0, 0, 1920, 1080), true, pad);
        assert_eq!(wr, (0, 0, 1920, 1080));
        assert_eq!(inner, (0, 0, 1920, 1080));
        assert_eq!(clip, (0, 0, 1920, 1080));

        // Centered window vs edge-touching window MUST preserve exact `(w, h)` so tracking never stalls!
        let (wr_mid, inner_mid, _) = compute_border_window_rect((0, 0, 1920, 1080), (200, 100, 800, 600), false, pad);
        let (wr_edge, inner_edge, clip_edge) = compute_border_window_rect((0, 0, 1920, 1080), (0, 0, 800, 600), false, pad);
        assert_eq!(wr_mid.2 - wr_mid.0, wr_edge.2 - wr_edge.0);
        assert_eq!(wr_mid.3 - wr_mid.1, wr_edge.3 - wr_edge.1);
        assert_eq!(inner_mid, inner_edge);
        // Monitor clip prevents glow pixels from bleeding past left/top monitor boundary.
        assert_eq!(clip_edge.0, pad);
        assert_eq!(clip_edge.1, pad);

        // Tracked window origin clamps cleanly inside monitor bounds.
        assert_eq!(clamp_tracked_origin((100, 50, 2020, 1130), (50, 10), (800, 600)), (0, 0));
        assert_eq!(clamp_tracked_origin((100, 50, 2020, 1130), (1900, 1000), (800, 600)), (1120, 480));
    }

    #[test]
    fn glowing_border_paints_red_rim_and_keeps_center_transparent_and_clips_monitor_edge() {
        let pad = 21i32; // 1.5x DPI
        let (w, h) = (320usize, 240usize);
        let mut buf = vec![0u8; w * h * 4];
        let inner = (pad, pad, w as i32 - pad, h as i32 - pad);
        // Simulate window touching left monitor edge (`mon_clip.0 == pad`).
        let mon_clip = (pad, 0, w as i32, h as i32);
        paint_glowing_border(
            &mut buf,
            w,
            h,
            inner,
            mon_clip,
            false,
            1.5,
            pad,
            0.8,
            1.0,
            0.0,
            12,
            false,
        );
        // Pixel outside left monitor boundary (`x < pad`) MUST stay transparent (no multi-mon bleed).
        let outside_off = ((h / 2) * w + 4) * 4;
        assert_eq!(&buf[outside_off..outside_off + 4], &[0, 0, 0, 0]);
        // Inward rim right at left touching edge (`x == pad`) MUST be glowing crimson red!
        let left_rim_off = ((h / 2) * w + pad as usize) * 4;
        assert!(buf[left_rim_off + 2] > 180, "expected inward red rim at left edge, got {:?}", &buf[left_rim_off..left_rim_off + 4]);
        // Outer rim right outside right edge (`x == w - pad`) MUST be glowing crimson red!
        let right_rim_off = ((h / 2) * w + (w - pad as usize)) * 4;
        assert!(buf[right_rim_off + 2] > 180, "expected outer red rim at right edge, got {:?}", &buf[right_rim_off..right_rim_off + 4]);
        // Center of recorded region must remain 100% transparent!
        let mid_off = ((h / 2) * w + (w / 2)) * 4;
        assert_eq!(&buf[mid_off..mid_off + 4], &[0, 0, 0, 0]);
    }

    #[test]
    fn audio_mixformat_converter_handles_float32_24bit_and_fifo_mixing() {
        // 44.1 kHz mono IEEE float32 (+0.5 constant) -> 48 kHz stereo i16 (~16384).
        let src_frames = 441usize;
        let mut raw = Vec::with_capacity(src_frames * 4);
        for _ in 0..src_frames {
            raw.extend_from_slice(&0.5f32.to_le_bytes());
        }
        let mut out = Vec::new();
        convert_audio_to_48k_stereo_i16(
            &raw,
            src_frames,
            AudioFormatInfo { sample_rate: 44_100, channels: 1, bits: 32, is_float: true },
            &mut out,
        );
        assert_eq!(out.len(), 480 * 2);
        assert!((out[0] - 16384).abs() <= 2);
        assert!((out[1] - 16384).abs() <= 2);

        // 48 kHz stereo 24-bit packed PCM (+16384 in high 16 bits -> 0x00, 0x00, 0x40).
        let mut raw24 = Vec::new();
        for _ in 0..4 {
            raw24.extend_from_slice(&[0x00, 0x00, 0x40, 0x00, 0x00, 0x20]);
        }
        out.clear();
        convert_audio_to_48k_stereo_i16(
            &raw24,
            4,
            AudioFormatInfo { sample_rate: 48_000, channels: 2, bits: 24, is_float: false },
            &mut out,
        );
        assert_eq!(out.len(), 8);
        assert_eq!(out[0], 0x4000);
        assert_eq!(out[1], 0x2000);

        // Dual-stream FIFO mixing preserves exact alignment across mismatched packet sizes!
        let mut sys_q: VecDeque<i16> = vec![100, 100, 100, 100].into();
        let mut mic_q: VecDeque<i16> = vec![50, 50, 50, 50, 50, 50, 50, 50].into();
        let mut mixed = Vec::new();
        mix_audio_queues(&mut sys_q, &mut mic_q, true, true, &mut mixed);
        assert_eq!(mixed, vec![150, 150, 150, 150]);
        assert!(sys_q.is_empty());
        assert_eq!(mic_q.len(), 4);
        // Next packet from system arrives -> mixes cleanly with remaining mic samples without zero-holes!
        sys_q.extend([100, 100, 100, 100]);
        mixed.clear();
        mix_audio_queues(&mut sys_q, &mut mic_q, true, true, &mut mixed);
        assert_eq!(mixed, vec![150, 150, 150, 150]);
        assert!(sys_q.is_empty() && mic_q.is_empty());
    }
}
