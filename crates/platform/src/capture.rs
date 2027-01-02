//! Native Windows screenshot capture, Direct2D spring-animated selection overlay,
//! WIC PNG/JPEG saving, and pure-Rust pixel-sharp annotation rasterizer.
use crate::image::{self, Pixels};
use lumo_core::annotate::{Annotation, AnnotationDoc, AnnotationKind};
use lumo_core::config::{CaptureMode, ShotQuality};
use std::cell::RefCell;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    MonitorFromRect, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT,
    DIB_RGB_COLORS, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, DrawIconEx, EnumWindows,
    GetCursorInfo, GetCursorPos, GetIconInfo, GetWindowLongW, GetWindowRect, IsIconic,
    IsWindowVisible, LoadCursorW, PeekMessageW, PostQuitMessage, RegisterClassW, SetCursor,
    SetForegroundWindow, SetWindowDisplayAffinity, ShowWindow, TranslateMessage, CURSORINFO,
    CURSOR_SHOWING, DI_NORMAL, GWL_EXSTYLE, HICON, ICONINFO, IDC_ARROW, IDC_CROSS, IDC_HAND, MSG,
    PM_REMOVE, SW_SHOW, WDA_EXCLUDEFROMCAPTURE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_QUIT, WM_RBUTTONDOWN, WM_SETCURSOR, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

/// Result returned when the native capture overlay completes or cancels.
#[derive(Clone, Debug)]
pub enum CaptureResult {
    Shot {
        pixels: Pixels,
        rect: (i32, i32, i32, i32),
    },
    StartRecord {
        mon_rect: (i32, i32, i32, i32),
        region: Option<(i32, i32, i32, i32)>,
    },
    Canceled,
}

/// Capture an exact monitor rectangle `(left, top, right, bottom)` into premultiplied BGRA `Pixels`
/// via 32-bit top-down GDI `BitBlt(SRCCOPY | CAPTUREBLT)` with alpha normalized to `0xFF`.
pub fn capture_monitor(mon_rect: (i32, i32, i32, i32), include_cursor: bool) -> Result<Pixels> {
    let (left, top, right, bottom) = mon_rect;
    let w = (right - left).max(1);
    let h = (bottom - top).max(1);
    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err(Error::from_thread());
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            ReleaseDC(None, screen_dc);
            return Err(Error::from_thread());
        }
        let bmp = CreateCompatibleBitmap(screen_dc, w, h);
        if bmp.is_invalid() {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            return Err(Error::from_thread());
        }
        let old = SelectObject(mem_dc, bmp.into());
        let blt_ok = BitBlt(mem_dc, 0, 0, w, h, Some(screen_dc), left, top, SRCCOPY | CAPTUREBLT).is_ok();
        if blt_ok && include_cursor {
            draw_cursor_onto_dc(mem_dc, left, top);
        }

        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        let lines = if blt_ok {
            GetDIBits(mem_dc, bmp, 0, h as u32, Some(bgra.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS)
        } else {
            0
        };
        SelectObject(mem_dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);

        if lines == 0 {
            return Err(Error::from(E_FAIL));
        }
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 0xFF;
        }
        Ok(Pixels { w: w as u32, h: h as u32, bgra })
    }
}

pub(crate) fn draw_cursor_onto_dc(
    dc: windows::Win32::Graphics::Gdi::HDC,
    origin_x: i32,
    origin_y: i32,
) {
    unsafe {
        let mut ci = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut ci).is_ok()
            && (ci.flags.0 & CURSOR_SHOWING.0) != 0
            && !ci.hCursor.is_invalid()
        {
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
            let x = ci.ptScreenPos.x - origin_x - hx;
            let y = ci.ptScreenPos.y - origin_y - hy;
            let _ = DrawIconEx(dc, x, y, HICON(ci.hCursor.0), 0, 0, 0, None, DI_NORMAL);
        }
    }
}

/// Crop a sub-rectangle `(x0, y0, x1, y1)` in pixel coordinates from `src`.
pub fn crop_pixels(src: &Pixels, x0: u32, y0: u32, x1: u32, y1: u32) -> Pixels {
    let x0 = x0.min(src.w.saturating_sub(1));
    let y0 = y0.min(src.h.saturating_sub(1));
    let x1 = x1.clamp(x0 + 1, src.w.max(1));
    let y1 = y1.clamp(y0 + 1, src.h.max(1));
    let cw = x1 - x0;
    let ch = y1 - y0;
    let mut out = vec![0u8; (cw as usize) * (ch as usize) * 4];
    let src_stride = (src.w as usize) * 4;
    let dst_stride = (cw as usize) * 4;
    for row in 0..ch as usize {
        let s_off = (y0 as usize + row) * src_stride + (x0 as usize) * 4;
        let d_off = row * dst_stride;
        out[d_off..d_off + dst_stride].copy_from_slice(&src.bgra[s_off..s_off + dst_stride]);
    }
    Pixels { w: cw, h: ch, bgra: out }
}

/// Save a screenshot to `%USERPROFILE%\Pictures\Screenshots\Lumo YYYY-MM-DD HHMMSS.{png|jpg}`
/// (or inside `dir` when provided).
pub fn save_screenshot(
    pixels: &Pixels,
    quality: ShotQuality,
    dir: Option<&Path>,
) -> Result<PathBuf> {
    let target_dir = match dir {
        Some(d) => d.to_path_buf(),
        None => default_screenshots_dir(),
    };
    std::fs::create_dir_all(&target_dir).map_err(|_| Error::from(E_FAIL))?;
    let st = unsafe { GetLocalTime() };
    let stamp = format!(
        "Lumo {:04}-{:02}-{:02} {:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    );
    let ext = quality.ext();
    let mut path = target_dir.join(format!("{stamp}.{ext}"));
    if path.exists() {
        for n in 2..=999 {
            let candidate = target_dir.join(format!("{stamp}-{n}.{ext}"));
            if !candidate.exists() {
                path = candidate;
                break;
            }
        }
    }
    match quality.jpeg_quality() {
        None => image::save_png(&path, pixels)?,
        Some(q) => image::save_jpeg(&path, pixels, q)?,
    }
    Ok(path)
}

fn default_screenshots_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join("Pictures").join("Screenshots")
}

// ---------------------------------------------------------------------------
// Direct2D Flagship Spring-Animated Borderless Capture Overlay
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct ButtonDef {
    label: &'static str,
    kind: BtnKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnKind {
    Mode(CaptureMode),
    StartRec,
    Close,
}

struct SpringVal {
    x: f32,
    v: f32,
}

impl SpringVal {
    fn new(x: f32) -> Self {
        Self { x, v: 0.0 }
    }
    fn step(&mut self, target: f32, dt: f32, stiffness: f32, damping: f32) {
        let dt = dt.clamp(0.001, 0.033);
        let a = (target - self.x) * stiffness - self.v * damping;
        self.v += a * dt;
        self.x += self.v * dt;
        if (target - self.x).abs() < 0.04 && self.v.abs() < 0.15 {
            self.x = target;
            self.v = 0.0;
        }
    }
}

fn query_monitor_scale(mon_rect: (i32, i32, i32, i32)) -> f32 {
    let rc = RECT {
        left: mon_rect.0,
        top: mon_rect.1,
        right: mon_rect.2,
        bottom: mon_rect.3,
    };
    unsafe {
        let hmon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (0u32, 0u32);
        if !hmon.is_invalid() && GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx >= 96 {
            return (dx as f32 / 96.0).clamp(1.0, 2.5);
        }
    }
    let mon_h = (mon_rect.3 - mon_rect.1).max(1) as f32;
    (mon_h / 1080.0).clamp(1.0, 2.25)
}

#[inline]
fn d2d_ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> D2D1_ELLIPSE {
    let mut e = D2D1_ELLIPSE { radiusX: rx, radiusY: ry, ..Default::default() };
    e.point.X = cx;
    e.point.Y = cy;
    e
}

/// Draw a Direct2D line without needing a direct `windows_numerics` crate dependency in `lumo-platform`.
#[inline]
unsafe fn d2d_line(
    rt: &ID2D1HwndRenderTarget,
    p0: (f32, f32),
    p1: (f32, f32),
    brush: &ID2D1SolidColorBrush,
    width: f32,
    ss: Option<&ID2D1StrokeStyle>,
) {
    let e0 = d2d_ellipse(p0.0, p0.1, 0.0, 0.0);
    let e1 = d2d_ellipse(p1.0, p1.1, 0.0, 0.0);
    unsafe {
        rt.DrawLine(e0.point, e1.point, brush, width, ss);
    }
}

struct OverlayState {
    mon_rect: (i32, i32, i32, i32),
    mon_w: f32,
    mon_h: f32,
    /// True monitor DPI scale factor (`1.0..=2.5`) scaling all geometry, radii, strokes, icons & fonts.
    k: f32,
    frozen: Pixels,
    mode: CaptureMode,
    windows: Vec<(f32, f32, f32, f32)>,
    toolbar_y: SpringVal,
    /// Spring-sliding active mode pill horizontal geometry (relative to toolbar bar left edge).
    active_x: SpringVal,
    active_w: SpringVal,
    active_init: bool,
    /// Smooth hover highlight opacity (`0..=1`) and tracked hovered index.
    hover_alpha: SpringVal,
    hover_last: Option<usize>,
    /// Smooth bottom hint visibility (`0..=1`, eases out when dragging begins).
    hint_alpha: f32,
    veil_alpha: f32,
    created_at: Instant,
    last_frame: Instant,
    // Selection state in monitor-local physical pixels
    dragging: bool,
    drag_start: (f32, f32),
    drag_cur: (f32, f32),
    sel_target: Option<(f32, f32, f32, f32)>,
    sel_l: SpringVal,
    sel_t: SpringVal,
    sel_r: SpringVal,
    sel_b: SpringVal,
    sel_init: bool,
    cursor: (f32, f32),
    hover_btn: Option<usize>,
    // Shutter flash / fade-out
    shutter_start: Option<Instant>,
    pending_result: Option<CaptureResult>,
    done: bool,
    // Direct2D resources
    d2d: ID2D1Factory,
    rt: Option<ID2D1HwndRenderTarget>,
    bmp: Option<ID2D1Bitmap>,
    round_stroke: Option<ID2D1StrokeStyle>,
    label_fmt: IDWriteTextFormat,
    small_fmt: IDWriteTextFormat,
}

impl OverlayState {
    fn buttons(&self) -> Vec<ButtonDef> {
        let mut v = vec![
            ButtonDef { label: "Region", kind: BtnKind::Mode(CaptureMode::Region) },
            ButtonDef { label: "Window", kind: BtnKind::Mode(CaptureMode::Window) },
            ButtonDef { label: "Screen", kind: BtnKind::Mode(CaptureMode::Full) },
            ButtonDef { label: "Record", kind: BtnKind::Mode(CaptureMode::Record) },
        ];
        if self.mode == CaptureMode::Record {
            v.push(ButtonDef { label: "Start", kind: BtnKind::StartRec });
        }
        v.push(ButtonDef { label: "", kind: BtnKind::Close });
        v
    }

    /// Returns `(dock_rect, button_rects, divider_x_positions)`.
    fn toolbar_layout(&self) -> (D2D_RECT_F, Vec<(D2D_RECT_F, ButtonDef)>, Vec<f32>) {
        let k = self.k;
        let btns = self.buttons();
        let pad = 8.0 * k;
        let gap = 6.0 * k;
        let div_slot = 14.0 * k; // extra breathing room for subtle vertical divider hairlines
        let btn_h = 42.0 * k;

        let widths: Vec<f32> = btns
            .iter()
            .map(|b| match b.kind {
                BtnKind::Mode(CaptureMode::Region) => 104.0 * k,
                BtnKind::Mode(CaptureMode::Window) => 112.0 * k,
                BtnKind::Mode(CaptureMode::Full) => 104.0 * k,
                BtnKind::Mode(CaptureMode::Record) => 108.0 * k,
                BtnKind::StartRec => 92.0 * k,
                BtnKind::Close => 42.0 * k,
            })
            .collect();

        // Count dividers: one before Record, one before Close.
        let mut total_w = pad * 2.0;
        for (i, &w) in widths.iter().enumerate() {
            if i > 0 {
                let kind = btns[i].kind;
                if kind == BtnKind::Mode(CaptureMode::Record) || kind == BtnKind::Close {
                    total_w += div_slot;
                } else {
                    total_w += gap;
                }
            }
            total_w += w;
        }

        let total_h = btn_h + pad * 2.0; // 58.0 * k
        let left = (self.mon_w - total_w) * 0.5;
        let top = self.toolbar_y.x;
        let bar = D2D_RECT_F {
            left,
            top,
            right: left + total_w,
            bottom: top + total_h,
        };

        let mut x = left + pad;
        let mut rects = Vec::with_capacity(btns.len());
        let mut dividers = Vec::with_capacity(2);
        for (i, (b, w)) in btns.into_iter().zip(widths).enumerate() {
            if i > 0 {
                if b.kind == BtnKind::Mode(CaptureMode::Record) || b.kind == BtnKind::Close {
                    dividers.push(x + div_slot * 0.5);
                    x += div_slot;
                } else {
                    x += gap;
                }
            }
            let r = D2D_RECT_F {
                left: x,
                top: top + pad,
                right: x + w,
                bottom: top + pad + btn_h,
            };
            rects.push((r, b));
            x += w;
        }
        (bar, rects, dividers)
    }

    fn hit_toolbar(&self, x: f32, y: f32) -> Option<(usize, BtnKind)> {
        let (_, btns, _) = self.toolbar_layout();
        for (i, (r, b)) in btns.iter().enumerate() {
            if x >= r.left && x <= r.right && y >= r.top && y <= r.bottom {
                return Some((i, b.kind));
            }
        }
        None
    }

    fn in_toolbar_bar(&self, x: f32, y: f32) -> bool {
        let (bar, _, _) = self.toolbar_layout();
        let pad = 6.0 * self.k;
        x >= bar.left - pad && x <= bar.right + pad && y >= bar.top - pad && y <= bar.bottom + pad
    }

    fn window_under(&self, x: f32, y: f32) -> Option<(f32, f32, f32, f32)> {
        self.windows
            .iter()
            .copied()
            .find(|&(l, t, r, b)| x >= l && x <= r && y >= t && y <= b)
    }

    fn hint_text(&self) -> &'static str {
        match self.mode {
            CaptureMode::Region => "Drag to select · Esc to cancel",
            CaptureMode::Window => "Click a window · Esc to cancel",
            CaptureMode::Full => "Click anywhere to capture screen",
            CaptureMode::Record => "Drag region or press Enter to record",
        }
    }

    fn trigger_full_shot(&mut self) {
        self.sel_target = Some((0.0, 0.0, self.mon_w, self.mon_h));
        self.shutter_start = Some(Instant::now());
        self.pending_result = Some(CaptureResult::Shot {
            pixels: self.frozen.clone(),
            rect: self.mon_rect,
        });
    }

    fn finish_region_shot(&mut self, l: f32, t: f32, r: f32, b: f32) {
        let x0 = l.round().clamp(0.0, self.mon_w) as u32;
        let y0 = t.round().clamp(0.0, self.mon_h) as u32;
        let x1 = r.round().clamp(0.0, self.mon_w) as u32;
        let y1 = b.round().clamp(0.0, self.mon_h) as u32;
        if x1.saturating_sub(x0) < 4 || y1.saturating_sub(y0) < 4 {
            return;
        }
        let pixels = crop_pixels(&self.frozen, x0, y0, x1, y1);
        let rect = (
            self.mon_rect.0 + x0 as i32,
            self.mon_rect.1 + y0 as i32,
            self.mon_rect.0 + x1 as i32,
            self.mon_rect.1 + y1 as i32,
        );
        self.pending_result = Some(CaptureResult::Shot { pixels, rect });
        self.done = true;
    }

    fn start_recording(&mut self, region_local: Option<(f32, f32, f32, f32)>) {
        let region = region_local.and_then(|(l, t, r, b)| {
            let x0 = l.round().clamp(0.0, self.mon_w) as i32;
            let y0 = t.round().clamp(0.0, self.mon_h) as i32;
            let x1 = r.round().clamp(0.0, self.mon_w) as i32;
            let y1 = b.round().clamp(0.0, self.mon_h) as i32;
            if x1 - x0 >= 32 && y1 - y0 >= 32 {
                Some((
                    self.mon_rect.0 + x0,
                    self.mon_rect.1 + y0,
                    self.mon_rect.0 + x1,
                    self.mon_rect.1 + y1,
                ))
            } else {
                None
            }
        });
        self.pending_result = Some(CaptureResult::StartRecord {
            mon_rect: self.mon_rect,
            region,
        });
        self.done = true;
    }

    fn ensure_rt(&mut self, hwnd: HWND) {
        if self.rt.is_some() {
            return;
        }
        let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: self.frozen.w,
                height: self.frozen.h,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
        };
        unsafe {
            if self.round_stroke.is_none() {
                let sprops = D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                };
                self.round_stroke = self.d2d.CreateStrokeStyle(&sprops, None).ok();
            }
            if let Ok(rt) = self.d2d.CreateHwndRenderTarget(&rt_props, &hwnd_props) {
                let bprops = D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                };
                let bmp = rt
                    .CreateBitmap(
                        D2D_SIZE_U {
                            width: self.frozen.w,
                            height: self.frozen.h,
                        },
                        Some(self.frozen.bgra.as_ptr() as _),
                        self.frozen.w * 4,
                        &bprops,
                    )
                    .ok();
                self.bmp = bmp;
                self.rt = Some(rt);
            }
        }
    }

    fn step_and_paint(&mut self, hwnd: HWND) {
        self.ensure_rt(hwnd);
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().clamp(0.001, 0.033);
        self.last_frame = now;
        let k = self.k;

        // Smooth dim veil 0 -> 0.44 over 150 ms cubic-out.
        let age = now.duration_since(self.created_at).as_secs_f32();
        let t_veil = (age / 0.15).clamp(0.0, 1.0);
        let ease_out = 1.0 - (1.0 - t_veil).powi(3);
        self.veil_alpha = ease_out * 0.44;

        // Spring toolbar smoothly from -72*k -> 30*k.
        self.toolbar_y.step(30.0 * k, dt, 380.0, 28.0);

        // Smooth bottom hint fade-in on enter and fast fade-out once dragging starts.
        let hint_target = if self.dragging || self.shutter_start.is_some() { 0.0 } else { ease_out };
        let hint_rate = if hint_target < self.hint_alpha { 14.0 } else { 8.0 };
        self.hint_alpha += (hint_target - self.hint_alpha) * (hint_rate * dt).min(1.0);

        // Smooth hover highlight opacity spring.
        if let Some(hb) = self.hover_btn {
            self.hover_last = Some(hb);
            self.hover_alpha.step(1.0, dt, 520.0, 38.0);
        } else {
            self.hover_alpha.step(0.0, dt, 420.0, 36.0);
            if self.hover_alpha.x < 0.02 {
                self.hover_last = None;
            }
        }

        // Compute toolbar geometry & spring-slide active mode highlight pill.
        let (bar, btns, dividers) = self.toolbar_layout();
        if let Some((ar, _)) = btns.iter().find(|(_, b)| matches!(b.kind, BtnKind::Mode(m) if m == self.mode)) {
            let rel_x = ar.left - bar.left;
            let rel_w = ar.right - ar.left;
            if !self.active_init {
                self.active_x = SpringVal::new(rel_x);
                self.active_w = SpringVal::new(rel_w);
                self.active_init = true;
            } else {
                self.active_x.step(rel_x, dt, 460.0, 31.0);
                self.active_w.step(rel_w, dt, 460.0, 31.0);
            }
        }

        // Determine active selection box target.
        let target = if self.dragging {
            let l = self.drag_start.0.min(self.drag_cur.0);
            let t = self.drag_start.1.min(self.drag_cur.1);
            let r = self.drag_start.0.max(self.drag_cur.0);
            let b = self.drag_start.1.max(self.drag_cur.1);
            Some((l, t, r, b))
        } else if self.mode == CaptureMode::Window {
            if self.in_toolbar_bar(self.cursor.0, self.cursor.1) {
                self.sel_target
            } else {
                self.window_under(self.cursor.0, self.cursor.1)
            }
        } else if self.mode == CaptureMode::Full {
            Some((0.0, 0.0, self.mon_w, self.mon_h))
        } else {
            self.sel_target
        };

        if let Some((tl, tt, tr, tb)) = target {
            if !self.sel_init || self.dragging {
                self.sel_l = SpringVal::new(tl);
                self.sel_t = SpringVal::new(tt);
                self.sel_r = SpringVal::new(tr);
                self.sel_b = SpringVal::new(tb);
                self.sel_init = true;
            } else {
                self.sel_l.step(tl, dt, 480.0, 34.0);
                self.sel_t.step(tt, dt, 480.0, 34.0);
                self.sel_r.step(tr, dt, 480.0, 34.0);
                self.sel_b.step(tb, dt, 480.0, 34.0);
            }
        } else {
            self.sel_init = false;
        }

        // Shutter flash completion (180 ms).
        let mut shutter_alpha = 0.0f32;
        if let Some(st) = self.shutter_start {
            let elapsed = now.duration_since(st).as_secs_f32();
            if elapsed >= 0.18 {
                self.done = true;
                return;
            }
            shutter_alpha = (1.0 - elapsed / 0.18).powi(2) * 0.85;
        }

        let Some(rt) = self.rt.clone() else { return };
        let Some(bmp) = self.bmp.clone() else { return };
        let round_ss = self.round_stroke.as_ref();

        unsafe {
            rt.BeginDraw();
            let full = D2D_RECT_F {
                left: 0.0,
                top: 0.0,
                right: self.mon_w,
                bottom: self.mon_h,
            };
            rt.DrawBitmap(&bmp, Some(&full), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);

            // 1. Dim veil + crisp selection cutout + sleek L-corner brackets + DPI-scaled `W × H` pill.
            if let Some(vb) = make_brush(&rt, 0.0, 0.0, 0.0, self.veil_alpha) {
                if self.sel_init && (self.sel_r.x - self.sel_l.x) > 2.0 && (self.sel_b.x - self.sel_t.x) > 2.0 {
                    let sl = self.sel_l.x.clamp(0.0, self.mon_w);
                    let st = self.sel_t.x.clamp(0.0, self.mon_h);
                    let sr = self.sel_r.x.clamp(sl, self.mon_w);
                    let sb = self.sel_b.x.clamp(st, self.mon_h);
                    rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: 0.0, right: self.mon_w, bottom: st }, &vb);
                    rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: sb, right: self.mon_w, bottom: self.mon_h }, &vb);
                    rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: st, right: sl, bottom: sb }, &vb);
                    rt.FillRectangle(&D2D_RECT_F { left: sr, top: st, right: self.mon_w, bottom: sb }, &vb);

                    let border_col = if self.mode == CaptureMode::Record {
                        (0.937, 0.267, 0.267, 0.96) // #EF4444
                    } else {
                        (1.0, 1.0, 1.0, 0.94)
                    };
                    if let Some(wb) = make_brush(&rt, border_col.0, border_col.1, border_col.2, border_col.3) {
                        rt.DrawRectangle(
                            &D2D_RECT_F { left: sl, top: st, right: sr, bottom: sb },
                            &wb,
                            1.5 * k,
                            None,
                        );
                        if self.mode == CaptureMode::Region || self.mode == CaptureMode::Record {
                            let blen = (14.0 * k).min((sr - sl) * 0.35).min((sb - st) * 0.35);
                            if blen >= 4.0 {
                                let bsw = 2.5 * k;
                                // Top-left L bracket
                                d2d_line(&rt, (sl, st + blen), (sl, st), &wb, bsw, round_ss);
                                d2d_line(&rt, (sl, st), (sl + blen, st), &wb, bsw, round_ss);
                                // Top-right L bracket
                                d2d_line(&rt, (sr - blen, st), (sr, st), &wb, bsw, round_ss);
                                d2d_line(&rt, (sr, st), (sr, st + blen), &wb, bsw, round_ss);
                                // Bottom-left L bracket
                                d2d_line(&rt, (sl, sb - blen), (sl, sb), &wb, bsw, round_ss);
                                d2d_line(&rt, (sl, sb), (sl + blen, sb), &wb, bsw, round_ss);
                                // Bottom-right L bracket
                                d2d_line(&rt, (sr - blen, sb), (sr, sb), &wb, bsw, round_ss);
                                d2d_line(&rt, (sr, sb), (sr, sb - blen), &wb, bsw, round_ss);
                            }
                        }
                    }

                    // Crisp DPI-scaled floating `W × H` capsule pill avoiding top toolbar collision.
                    let sw = (sr - sl).round() as i32;
                    let sh = (sb - st).round() as i32;
                    if sw >= 8 && sh >= 8 && !(self.mode == CaptureMode::Full && self.shutter_start.is_none()) {
                        let dim_txt = format!("{sw} × {sh}");
                        let pill_w = (dim_txt.chars().count() as f32 * 8.2 + 28.0) * k;
                        let pill_h = 30.0 * k;
                        let margin = 12.0 * k;
                        let px = sl.clamp(margin, (self.mon_w - pill_w - margin).max(margin));
                        let above_y = st - pill_h - 10.0 * k;
                        let below_y = (sb + 10.0 * k).min(self.mon_h - pill_h - margin);
                        let collides_bar = |y: f32| {
                            px < bar.right + 8.0 * k
                                && (px + pill_w) > bar.left - 8.0 * k
                                && y < bar.bottom + 10.0 * k
                                && (y + pill_h) > bar.top - 8.0 * k
                        };
                        let py = if above_y >= margin && !collides_bar(above_y) {
                            above_y
                        } else if !collides_bar(below_y) {
                            below_y
                        } else {
                            (st + 10.0 * k).min(self.mon_h - pill_h - margin)
                        };
                        let pr = D2D_RECT_F { left: px, top: py, right: px + pill_w, bottom: py + pill_h };
                        let r_rad = pill_h * 0.5;
                        draw_ambient_shadow(&rt, pr, r_rad, k, 1.0);
                        if let Some(bg) = make_brush(&rt, 0.051, 0.051, 0.063, 0.93) {
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: pr, radiusX: r_rad, radiusY: r_rad }, &bg);
                        }
                        if let Some(hl) = make_brush(&rt, 1.0, 1.0, 1.0, 0.14) {
                            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: pr, radiusX: r_rad, radiusY: r_rad }, &hl, 1.1 * k, None);
                        }
                        if let Some(fg) = make_brush(&rt, 0.96, 0.96, 0.98, 0.98) {
                            let wide: Vec<u16> = dim_txt.encode_utf16().collect();
                            rt.DrawText(&wide, &self.small_fmt, &pr, &fg, Default::default(), Default::default());
                        }
                    }
                } else {
                    rt.FillRectangle(&full, &vb);
                }
            }

            // 2. Subtle hairline crosshair guides in Region mode before dragging (clipped outside toolbar).
            if self.mode == CaptureMode::Region
                && !self.dragging
                && !self.in_toolbar_bar(self.cursor.0, self.cursor.1)
                && self.shutter_start.is_none()
            {
                let (cx, cy) = self.cursor;
                if let Some(gb) = make_brush(&rt, 1.0, 1.0, 1.0, 0.18) {
                    let gpad = 4.0 * k;
                    let bl = bar.left - gpad;
                    let br = bar.right + gpad;
                    let bt = bar.top - gpad;
                    let bb = bar.bottom + gpad;
                    // Vertical line skipping toolbar band if intersecting.
                    if cx >= bl && cx <= br {
                        if bt > 0.0 {
                            d2d_line(&rt, (cx, 0.0), (cx, bt), &gb, 1.0 * k, None);
                        }
                        if bb < self.mon_h {
                            d2d_line(&rt, (cx, bb), (cx, self.mon_h), &gb, 1.0 * k, None);
                        }
                    } else {
                        d2d_line(&rt, (cx, 0.0), (cx, self.mon_h), &gb, 1.0 * k, None);
                    }
                    // Horizontal line skipping toolbar band if intersecting.
                    if cy >= bt && cy <= bb {
                        if bl > 0.0 {
                            d2d_line(&rt, (0.0, cy), (bl, cy), &gb, 1.0 * k, None);
                        }
                        if br < self.mon_w {
                            d2d_line(&rt, (br, cy), (self.mon_w, cy), &gb, 1.0 * k, None);
                        }
                    } else {
                        d2d_line(&rt, (0.0, cy), (self.mon_w, cy), &gb, 1.0 * k, None);
                    }
                }
            }

            // 3. Flagship Floating Glass Dock with multi-layered ambient drop shadow & sliding spring pill.
            let dock_rad = (bar.bottom - bar.top) * 0.5;
            let btn_rad = 21.0 * k;
            draw_ambient_shadow(&rt, bar, dock_rad, k, 1.0);
            // Deep obsidian matte fill (#0D0D10 @ 94%)
            if let Some(bg) = make_brush(&rt, 0.051, 0.051, 0.063, 0.94) {
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar, radiusX: dock_rad, radiusY: dock_rad }, &bg);
            }
            // Crisp top/edge hairline (rgba(255,255,255,0.13), 1.2*k)
            if let Some(hl) = make_brush(&rt, 1.0, 1.0, 1.0, 0.13) {
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar, radiusX: dock_rad, radiusY: dock_rad }, &hl, 1.2 * k, None);
            }

            // Vertical hairline dividers inside the dock.
            if let Some(db) = make_brush(&rt, 1.0, 1.0, 1.0, 0.12) {
                let dv_top = bar.top + 15.0 * k;
                let dv_bot = bar.bottom - 15.0 * k;
                for &dx in &dividers {
                    d2d_line(&rt, (dx, dv_top), (dx, dv_bot), &db, 1.0 * k, None);
                }
            }

            // Smooth hover pill behind hovered non-active button.
            if let Some(h_idx) = self.hover_last {
                if self.hover_alpha.x > 0.02 {
                    if let Some((hr, hb)) = btns.get(h_idx) {
                        let is_active_mode = matches!(hb.kind, BtnKind::Mode(m) if m == self.mode);
                        if !is_active_mode && hb.kind != BtnKind::StartRec {
                            if let Some(hbrush) = make_brush(&rt, 1.0, 1.0, 1.0, 0.11 * self.hover_alpha.x) {
                                rt.FillRoundedRectangle(
                                    &D2D1_ROUNDED_RECT { rect: *hr, radiusX: btn_rad, radiusY: btn_rad },
                                    &hbrush,
                                );
                            }
                        }
                    }
                }
            }

            // Spring-sliding active mode highlight pill!
            if self.active_init {
                let ar = D2D_RECT_F {
                    left: bar.left + self.active_x.x,
                    top: bar.top + 8.0 * k,
                    right: bar.left + self.active_x.x + self.active_w.x,
                    bottom: bar.bottom - 8.0 * k,
                };
                let pill_col = if self.mode == CaptureMode::Record {
                    (0.937, 0.267, 0.267, 0.96) // #EF4444 crimson capsule
                } else {
                    (1.0, 1.0, 1.0, 0.94) // crisp white frosted capsule
                };
                if let Some(ab) = make_brush(&rt, pill_col.0, pill_col.1, pill_col.2, pill_col.3) {
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ar, radiusX: btn_rad, radiusY: btn_rad }, &ab);
                }
            }

            // Draw button vector icons & crisp labels.
            for (idx, (r, b)) in btns.iter().enumerate() {
                let active = matches!(b.kind, BtnKind::Mode(m) if m == self.mode);
                let hovered = self.hover_btn == Some(idx);

                if b.kind == BtnKind::StartRec {
                    let boost = if hovered { 1.0 } else { 0.92 };
                    if let Some(sb) = make_brush(&rt, 0.937, 0.267, 0.267, boost) {
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: *r, radiusX: btn_rad, radiusY: btn_rad }, &sb);
                    }
                }

                let fg = match b.kind {
                    BtnKind::Mode(CaptureMode::Record) if active => (1.0, 1.0, 1.0, 1.0),
                    BtnKind::Mode(_) if active => (0.043, 0.043, 0.051, 1.0), // #0B0B0D
                    BtnKind::StartRec => (1.0, 1.0, 1.0, 1.0),
                    BtnKind::Close => {
                        if hovered { (1.0, 1.0, 1.0, 0.98) } else { (0.85, 0.85, 0.90, 0.88) }
                    }
                    _ => (0.93, 0.93, 0.96, 0.94),
                };

                let cy = (r.top + r.bottom) * 0.5;
                if b.kind == BtnKind::Close {
                    let cx = (r.left + r.right) * 0.5;
                    draw_close_icon(&rt, cx, cy, k, fg, round_ss);
                } else {
                    let icon_cx = r.left + 21.0 * k;
                    match b.kind {
                        BtnKind::Mode(CaptureMode::Region) => draw_region_icon(&rt, icon_cx, cy, k, fg, round_ss),
                        BtnKind::Mode(CaptureMode::Window) => draw_window_icon(&rt, icon_cx, cy, k, fg, round_ss),
                        BtnKind::Mode(CaptureMode::Full) => draw_screen_icon(&rt, icon_cx, cy, k, fg, round_ss),
                        BtnKind::Mode(CaptureMode::Record) => draw_record_icon(&rt, icon_cx, cy, k, active, round_ss),
                        BtnKind::StartRec => draw_start_dot_icon(&rt, icon_cx, cy, k),
                        BtnKind::Close => {}
                    }
                    if let Some(tb) = make_brush(&rt, fg.0, fg.1, fg.2, fg.3) {
                        let txt_r = D2D_RECT_F {
                            left: r.left + 35.0 * k,
                            top: r.top,
                            right: r.right - 8.0 * k,
                            bottom: r.bottom,
                        };
                        let wide: Vec<u16> = b.label.encode_utf16().collect();
                        rt.DrawText(&wide, &self.label_fmt, &txt_r, &tb, Default::default(), Default::default());
                    }
                }
            }

            // 4. Subtle bottom-center glass hint pill (fades out cleanly once dragging starts).
            if self.hint_alpha > 0.02 {
                let hint = self.hint_text();
                let hint_w = (hint.chars().count() as f32 * 7.4 + 34.0) * k;
                let hint_h = 34.0 * k;
                let hx = (self.mon_w - hint_w) * 0.5;
                let hy = self.mon_h - hint_h - 32.0 * k;
                let hr = D2D_RECT_F { left: hx, top: hy, right: hx + hint_w, bottom: hy + hint_h };
                let hrad = hint_h * 0.5;
                draw_ambient_shadow(&rt, hr, hrad, k, self.hint_alpha * 0.8);
                if let Some(bg) = make_brush(&rt, 0.051, 0.051, 0.063, 0.84 * self.hint_alpha) {
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: hr, radiusX: hrad, radiusY: hrad }, &bg);
                }
                if let Some(hl) = make_brush(&rt, 1.0, 1.0, 1.0, 0.11 * self.hint_alpha) {
                    rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: hr, radiusX: hrad, radiusY: hrad }, &hl, 1.0 * k, None);
                }
                if let Some(fg) = make_brush(&rt, 0.90, 0.90, 0.94, 0.90 * self.hint_alpha) {
                    let wide: Vec<u16> = hint.encode_utf16().collect();
                    rt.DrawText(&wide, &self.small_fmt, &hr, &fg, Default::default(), Default::default());
                }
            }

            // 5. Shutter flash overlay for Full Screen capture.
            if shutter_alpha > 0.005 {
                if let Some(fb) = make_brush(&rt, 1.0, 1.0, 1.0, shutter_alpha) {
                    rt.FillRectangle(&full, &fb);
                }
            }

            let _ = rt.EndDraw(None, None);
        }
    }
}

/// Multi-layered soft ambient drop shadow underneath floating glass capsules (3 concentric passes).
unsafe fn draw_ambient_shadow(
    rt: &ID2D1HwndRenderTarget,
    r: D2D_RECT_F,
    radius: f32,
    k: f32,
    alpha_scale: f32,
) {
    let layers = [
        (10.0 * k, 7.0 * k, 0.10 * alpha_scale),
        (5.5 * k, 4.0 * k, 0.16 * alpha_scale),
        (2.0 * k, 2.0 * k, 0.24 * alpha_scale),
    ];
    for (spread, dy, a) in layers {
        if let Some(sb) = make_brush(rt, 0.0, 0.0, 0.0, a) {
            let sr = D2D_RECT_F {
                left: r.left - spread,
                top: r.top - spread * 0.45 + dy,
                right: r.right + spread,
                bottom: r.bottom + spread + dy,
            };
            let srad = radius + spread * 0.7;
            unsafe {
                rt.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT { rect: sr, radiusX: srad, radiusY: srad },
                    &sb,
                );
            }
        }
    }
}

/// Crisp vector corner-bracket capture frame icon (Region).
unsafe fn draw_region_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let r = 6.8 * k;
    let arm = 4.2 * k;
    let sw = 1.85 * k;
    let (l, t, ri, bo) = (cx - r, cy - r, cx + r, cy + r);
    unsafe {
        // TL
        d2d_line(rt, (l, t + arm), (l, t), &b, sw, ss);
        d2d_line(rt, (l, t), (l + arm, t), &b, sw, ss);
        // TR
        d2d_line(rt, (ri - arm, t), (ri, t), &b, sw, ss);
        d2d_line(rt, (ri, t), (ri, t + arm), &b, sw, ss);
        // BL
        d2d_line(rt, (l, bo - arm), (l, bo), &b, sw, ss);
        d2d_line(rt, (l, bo), (l + arm, bo), &b, sw, ss);
        // BR
        d2d_line(rt, (ri - arm, bo), (ri, bo), &b, sw, ss);
        d2d_line(rt, (ri, bo), (ri, bo - arm), &b, sw, ss);
    }
}

/// Crisp rounded app window with top bar icon (Window).
unsafe fn draw_window_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let hw = 7.4 * k;
    let hh = 6.2 * k;
    let sw = 1.75 * k;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: cx - hw, top: cy - hh, right: cx + hw, bottom: cy + hh },
        radiusX: 2.6 * k,
        radiusY: 2.6 * k,
    };
    unsafe {
        rt.DrawRoundedRectangle(&rr, &b, sw, ss);
        let bar_y = cy - hh + 4.0 * k;
        d2d_line(rt, (cx - hw + 1.0 * k, bar_y), (cx + hw - 1.0 * k, bar_y), &b, 1.35 * k, ss);
    }
}

/// Crisp widescreen display with stand icon (Screen).
unsafe fn draw_screen_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let hw = 7.8 * k;
    let top = cy - 6.5 * k;
    let bot = cy + 3.2 * k;
    let sw = 1.75 * k;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: cx - hw, top, right: cx + hw, bottom: bot },
        radiusX: 2.2 * k,
        radiusY: 2.2 * k,
    };
    unsafe {
        rt.DrawRoundedRectangle(&rr, &b, sw, ss);
        d2d_line(rt, (cx, bot + 0.5 * k), (cx, cy + 6.4 * k), &b, sw, ss);
        d2d_line(rt, (cx - 4.0 * k, cy + 6.4 * k), (cx + 4.0 * k, cy + 6.4 * k), &b, sw, ss);
    }
}

/// Crisp crimson ring + solid inner dot icon (Record; turns crisp white when active on crimson capsule).
unsafe fn draw_record_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    active: bool,
    ss: Option<&ID2D1StrokeStyle>,
) {
    let col = if active { (1.0, 1.0, 1.0, 1.0) } else { (0.937, 0.267, 0.267, 1.0) };
    let Some(b) = make_brush(rt, col.0, col.1, col.2, col.3) else { return };
    unsafe {
        rt.DrawEllipse(&d2d_ellipse(cx, cy, 6.6 * k, 6.6 * k), &b, 1.7 * k, ss);
        rt.FillEllipse(&d2d_ellipse(cx, cy, 3.2 * k, 3.2 * k), &b);
    }
}

/// Crisp white inner dot glyph for the vivid crimson Start recording CTA pill.
unsafe fn draw_start_dot_icon(rt: &ID2D1HwndRenderTarget, cx: f32, cy: f32, k: f32) {
    if let Some(b) = make_brush(rt, 1.0, 1.0, 1.0, 1.0) {
        unsafe {
            rt.FillEllipse(&d2d_ellipse(cx, cy, 4.0 * k, 4.0 * k), &b);
        }
    }
}

/// Crisp rounded vector `×` close glyph.
unsafe fn draw_close_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let r = 5.4 * k;
    let sw = 2.0 * k;
    unsafe {
        d2d_line(rt, (cx - r, cy - r), (cx + r, cy + r), &b, sw, ss);
        d2d_line(rt, (cx + r, cy - r), (cx - r, cy + r), &b, sw, ss);
    }
}

fn make_brush(rt: &ID2D1HwndRenderTarget, r: f32, g: f32, b: f32, a: f32) -> Option<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None).ok() }
}

thread_local! {
    static OVERLAY: RefCell<Option<Box<OverlayState>>> = const { RefCell::new(None) };
}

fn collect_monitor_windows(mon_rect: (i32, i32, i32, i32)) -> Vec<(f32, f32, f32, f32)> {
    struct Ctx {
        mon: (i32, i32, i32, i32),
        out: Vec<(f32, f32, f32, f32)>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return true.into();
            }
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 != 0 {
                return true.into();
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            if cloaked != 0 {
                return true.into();
            }
            let mut rc = RECT::default();
            if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut rc as *mut _ as _, size_of::<RECT>() as u32).is_err()
                && GetWindowRect(hwnd, &mut rc).is_err()
            {
                return true.into();
            }
            let ctx = &mut *(lparam.0 as *mut Ctx);
            let (ml, mt, mr, mb) = ctx.mon;
            let l = rc.left.max(ml) - ml;
            let t = rc.top.max(mt) - mt;
            let r = rc.right.min(mr) - ml;
            let b = rc.bottom.min(mb) - mt;
            if r - l >= 48 && b - t >= 48 {
                ctx.out.push((l as f32, t as f32, r as f32, b as f32));
            }
            true.into()
        }
    }
    let mut ctx = Ctx { mon: mon_rect, out: Vec::with_capacity(32) };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.out
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let mouse_xy = |lp: LPARAM| -> (f32, f32) {
        let x = (lp.0 & 0xFFFF) as i16 as f32;
        let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
        (x, y)
    };
    match msg {
        WM_SETCURSOR => {
            let cur = OVERLAY.with_borrow(|o| {
                let Some(st) = o.as_ref() else { return IDC_CROSS };
                if st.hover_btn.is_some() {
                    IDC_HAND
                } else if st.in_toolbar_bar(st.cursor.0, st.cursor.1) {
                    IDC_ARROW
                } else {
                    IDC_CROSS
                }
            });
            unsafe {
                if let Ok(c) = LoadCursorW(None, cur) {
                    SetCursor(Some(c));
                }
            }
            return LRESULT(1);
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_xy(lparam);
            OVERLAY.with_borrow_mut(|o| {
                if let Some(st) = o.as_mut() {
                    st.cursor = (x, y);
                    st.hover_btn = st.hit_toolbar(x, y).map(|(i, _)| i);
                    if st.dragging {
                        st.drag_cur = (x.clamp(0.0, st.mon_w), y.clamp(0.0, st.mon_h));
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_xy(lparam);
            OVERLAY.with_borrow_mut(|o| {
                let Some(st) = o.as_mut() else { return };
                st.cursor = (x, y);
                if let Some((_, kind)) = st.hit_toolbar(x, y) {
                    match kind {
                        BtnKind::Mode(m) => {
                            st.mode = m;
                            st.dragging = false;
                            st.sel_target = None;
                            st.sel_init = false;
                        }
                        BtnKind::StartRec => {
                            let reg = st.sel_target;
                            st.start_recording(reg);
                        }
                        BtnKind::Close => {
                            st.pending_result = Some(CaptureResult::Canceled);
                            st.done = true;
                        }
                    }
                    return;
                }
                if st.in_toolbar_bar(x, y) {
                    return;
                }
                match st.mode {
                    CaptureMode::Full => st.trigger_full_shot(),
                    CaptureMode::Window => {
                        if let Some((l, t, r, b)) = st.window_under(x, y) {
                            st.finish_region_shot(l, t, r, b);
                        }
                    }
                    CaptureMode::Region | CaptureMode::Record => {
                        st.dragging = true;
                        st.drag_start = (x, y);
                        st.drag_cur = (x, y);
                        unsafe {
                            SetCapture(hwnd);
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_xy(lparam);
            OVERLAY.with_borrow_mut(|o| {
                let Some(st) = o.as_mut() else { return };
                if !st.dragging {
                    return;
                }
                st.dragging = false;
                unsafe {
                    let _ = ReleaseCapture();
                }
                let l = st.drag_start.0.min(x.clamp(0.0, st.mon_w));
                let t = st.drag_start.1.min(y.clamp(0.0, st.mon_h));
                let r = st.drag_start.0.max(x.clamp(0.0, st.mon_w));
                let b = st.drag_start.1.max(y.clamp(0.0, st.mon_h));
                match st.mode {
                    CaptureMode::Region if (r - l) >= 6.0 && (b - t) >= 6.0 => {
                        st.finish_region_shot(l, t, r, b);
                    }
                    CaptureMode::Record if (r - l) >= 32.0 && (b - t) >= 32.0 => {
                        st.start_recording(Some((l, t, r, b)));
                    }
                    _ => {}
                }
            });
            return LRESULT(0);
        }
        WM_RBUTTONDOWN => {
            OVERLAY.with_borrow_mut(|o| {
                if let Some(st) = o.as_mut() {
                    st.pending_result = Some(CaptureResult::Canceled);
                    st.done = true;
                }
            });
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            OVERLAY.with_borrow_mut(|o| {
                let Some(st) = o.as_mut() else { return };
                if vk == VK_ESCAPE.0 {
                    st.pending_result = Some(CaptureResult::Canceled);
                    st.done = true;
                } else if vk == VK_RETURN.0 {
                    match st.mode {
                        CaptureMode::Full => st.trigger_full_shot(),
                        CaptureMode::Record => {
                            let reg = st.sel_target;
                            st.start_recording(reg);
                        }
                        CaptureMode::Window => {
                            if let Some((l, t, r, b)) = st.window_under(st.cursor.0, st.cursor.1) {
                                st.finish_region_shot(l, t, r, b);
                            }
                        }
                        CaptureMode::Region => {}
                    }
                }
            });
            return LRESULT(0);
        }
        WM_PAINT => {
            OVERLAY.with_borrow_mut(|o| {
                if let Some(st) = o.as_mut() {
                    st.step_and_paint(hwnd);
                }
            });
        }
        WM_DESTROY => unsafe {
            PostQuitMessage(0);
        },
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Launch Lumo's dedicated borderless fullscreen Direct2D capture overlay on `mon_rect` on a
/// worker thread, freezing the monitor frame BEFORE showing the window so launch is instant & zero-flicker.
pub fn run_capture_overlay(
    initial_mode: CaptureMode,
    mon_rect: (i32, i32, i32, i32),
    include_cursor: bool,
    on_done: impl FnOnce(CaptureResult) + Send + 'static,
) {
    crate::util::thread("capture-overlay", move || {
        let result = run_capture_overlay_blocking(initial_mode, mon_rect, include_cursor);
        on_done(result);
    });
}

fn run_capture_overlay_blocking(
    initial_mode: CaptureMode,
    mon_rect: (i32, i32, i32, i32),
    include_cursor: bool,
) -> CaptureResult {
    // 1. Freeze screen BEFORE creating/showing overlay window for zero flicker.
    let Ok(frozen) = capture_monitor(mon_rect, include_cursor) else {
        return CaptureResult::Canceled;
    };
    let windows = collect_monitor_windows(mon_rect);

    let k = query_monitor_scale(mon_rect);

    let d2d: ID2D1Factory = match unsafe {
        D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
    } {
        Ok(f) => f,
        Err(_) => return CaptureResult::Canceled,
    };
    let dwrite: IDWriteFactory = match unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) } {
        Ok(f) => f,
        Err(_) => return CaptureResult::Canceled,
    };
    let label_fmt = match unsafe {
        dwrite
            .CreateTextFormat(
                w!("Segoe UI Variable Display"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                14.5 * k,
                w!("en-US"),
            )
            .or_else(|_| {
                dwrite.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    14.5 * k,
                    w!("en-US"),
                )
            })
    } {
        Ok(tf) => {
            unsafe {
                let _ = tf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
            tf
        }
        Err(_) => return CaptureResult::Canceled,
    };
    let small_fmt = match unsafe {
        dwrite
            .CreateTextFormat(
                w!("Segoe UI Variable Text"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.5 * k,
                w!("en-US"),
            )
            .or_else(|_| {
                dwrite.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    12.5 * k,
                    w!("en-US"),
                )
            })
    } {
        Ok(tf) => {
            unsafe {
                let _ = tf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
            tf
        }
        Err(_) => return CaptureResult::Canceled,
    };

    let mut cur_pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cur_pt);
    }
    let mon_w = (mon_rect.2 - mon_rect.0).max(1) as f32;
    let mon_h = (mon_rect.3 - mon_rect.1).max(1) as f32;
    let now = Instant::now();

    let state = Box::new(OverlayState {
        mon_rect,
        mon_w,
        mon_h,
        k,
        frozen,
        mode: initial_mode,
        windows,
        toolbar_y: SpringVal::new(-72.0 * k),
        active_x: SpringVal::new(0.0),
        active_w: SpringVal::new(104.0 * k),
        active_init: false,
        hover_alpha: SpringVal::new(0.0),
        hover_last: None,
        hint_alpha: 0.0,
        veil_alpha: 0.0,
        created_at: now,
        last_frame: now,
        dragging: false,
        drag_start: (0.0, 0.0),
        drag_cur: (0.0, 0.0),
        sel_target: None,
        sel_l: SpringVal::new(0.0),
        sel_t: SpringVal::new(0.0),
        sel_r: SpringVal::new(0.0),
        sel_b: SpringVal::new(0.0),
        sel_init: false,
        cursor: ((cur_pt.x - mon_rect.0) as f32, (cur_pt.y - mon_rect.1) as f32),
        hover_btn: None,
        shutter_start: None,
        pending_result: None,
        done: false,
        d2d,
        rt: None,
        bmp: None,
        round_stroke: None,
        label_fmt,
        small_fmt,
    });
    OVERLAY.set(Some(state));

    let class_name: PCWSTR = w!("LumoCaptureOverlay");
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("Lumo Capture"),
            WS_POPUP | WS_VISIBLE,
            mon_rect.0,
            mon_rect.1,
            mon_rect.2 - mon_rect.0,
            mon_rect.3 - mon_rect.1,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            OVERLAY.set(None);
            return CaptureResult::Canceled;
        };

        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        let frame_dt = Duration::from_micros(8_333); // ~120 Hz smooth spring cadence
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let done = OVERLAY.with_borrow_mut(|o| {
                let Some(st) = o.as_mut() else { return true };
                if !st.done {
                    st.step_and_paint(hwnd);
                }
                st.done
            });
            if done {
                break;
            }
            std::thread::sleep(frame_dt);
        }
        let _ = DestroyWindow(hwnd);
    }

    // Drain any remaining quit message on this thread.
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {}
    }

    OVERLAY
        .take()
        .and_then(|st| st.pending_result)
        .unwrap_or(CaptureResult::Canceled)
}

// ---------------------------------------------------------------------------
// Pure-Rust Pixel-Sharp Anti-Aliased Annotation Rasterizer
// ---------------------------------------------------------------------------

#[inline]
fn unpack_argb(c: u32) -> (u8, u8, u8, u8) {
    let a = ((c >> 24) & 0xFF) as u8;
    let r = ((c >> 16) & 0xFF) as u8;
    let g = ((c >> 8) & 0xFF) as u8;
    let b = (c & 0xFF) as u8;
    (b, g, r, a)
}

#[inline]
fn blend_px(bgra: &mut [u8], dims: (usize, usize), pt: (i32, i32), color: (u8, u8, u8, f32)) {
    let (w, h) = dims;
    let (x, y) = pt;
    let (b, g, r, cov) = color;
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || cov <= 0.001 {
        return;
    }
    let a = cov.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    let idx = (y as usize * w + x as usize) * 4;
    bgra[idx] = (b as f32 * a + bgra[idx] as f32 * inv).round().clamp(0.0, 255.0) as u8;
    bgra[idx + 1] = (g as f32 * a + bgra[idx + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
    bgra[idx + 2] = (r as f32 * a + bgra[idx + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
    bgra[idx + 3] = 255;
}

fn draw_aa_segment(
    bgra: &mut [u8],
    dims: (usize, usize),
    p0: (f32, f32),
    p1: (f32, f32),
    radius: f32,
    color: (u8, u8, u8, f32),
) {
    let (w, h) = dims;
    let (x0, y0) = p0;
    let (x1, y1) = p1;
    let rad = radius.max(0.5);
    let min_x = ((x0.min(x1) - rad - 1.5).floor() as i32).max(0);
    let max_x = ((x0.max(x1) + rad + 1.5).ceil() as i32).min(w as i32 - 1);
    let min_y = ((y0.min(y1) - rad - 1.5).floor() as i32).max(0);
    let max_y = ((y0.max(y1) + rad + 1.5).ceil() as i32).min(h as i32 - 1);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = dx * dx + dy * dy;
    let (cb, cg, cr, ca) = color;
    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let t = if len_sq > 1e-6 {
                (((fx - x0) * dx + (fy - y0) * dy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = x0 + t * dx;
            let cy = y0 + t * dy;
            let dist = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            if dist < rad + 1.0 {
                let edge = (rad + 0.5 - dist).clamp(0.0, 1.0);
                blend_px(bgra, dims, (px, py), (cb, cg, cr, edge * ca));
            }
        }
    }
}

fn draw_filled_triangle(
    bgra: &mut [u8],
    dims: (usize, usize),
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    color: (u8, u8, u8, f32),
) {
    let (w, h) = dims;
    let min_x = (p0.0.min(p1.0).min(p2.0).floor() as i32 - 1).max(0);
    let max_x = (p0.0.max(p1.0).max(p2.0).ceil() as i32 + 1).min(w as i32 - 1);
    let min_y = (p0.1.min(p1.1).min(p2.1).floor() as i32 - 1).max(0);
    let max_y = (p0.1.max(p1.1).max(p2.1).ceil() as i32 + 1).min(h as i32 - 1);
    let edge_fn = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> f32 {
        (c.0 - a.0) * (b.1 - a.1) - (c.1 - a.1) * (b.0 - a.0)
    };
    let area = edge_fn(p0, p1, p2);
    if area.abs() < 1e-4 {
        return;
    }
    let sign = area.signum();
    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let p = (fx, fy);
            if edge_fn(p0, p1, p) * sign >= 0.0
                && edge_fn(p1, p2, p) * sign >= 0.0
                && edge_fn(p2, p0, p) * sign >= 0.0
            {
                blend_px(bgra, dims, (px, py), color);
            }
        }
    }
}

fn apply_mosaic_blur(bgra: &mut [u8], dims: (usize, usize), rect: (i32, i32, i32, i32), block: usize) {
    let (w, h) = dims;
    let (x0, y0, x1, y1) = rect;
    let lx = x0.min(x1).clamp(0, w as i32) as usize;
    let rx = x0.max(x1).clamp(0, w as i32) as usize;
    let ty = y0.min(y1).clamp(0, h as i32) as usize;
    let by = y0.max(y1).clamp(0, h as i32) as usize;
    if rx <= lx || by <= ty {
        return;
    }
    let cell = block.max(4);
    let mut y = ty;
    while y < by {
        let y_end = (y + cell).min(by);
        let mut x = lx;
        while x < rx {
            let x_end = (x + cell).min(rx);
            let mut sum = [0u64; 3];
            let mut cnt = 0u64;
            for yy in y..y_end {
                for xx in x..x_end {
                    let i = (yy * w + xx) * 4;
                    sum[0] += bgra[i] as u64;
                    sum[1] += bgra[i + 1] as u64;
                    sum[2] += bgra[i + 2] as u64;
                    cnt += 1;
                }
            }
            if let Some(b0) = sum[0].checked_div(cnt) {
                let avg = [b0 as u8, (sum[1] / cnt) as u8, (sum[2] / cnt) as u8];
                for yy in y..y_end {
                    for xx in x..x_end {
                        let i = (yy * w + xx) * 4;
                        bgra[i] = avg[0];
                        bgra[i + 1] = avg[1];
                        bgra[i + 2] = avg[2];
                        bgra[i + 3] = 255;
                    }
                }
            }
            x = x_end;
        }
        y = y_end;
    }
}

/// Compact 5×7 bitmap font for crisp, self-contained, zero-dependency text rasterization.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        ' ' => [0x00; 7],
        _ => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F],
    }
}

fn draw_text_label(
    bgra: &mut [u8],
    dims: (usize, usize),
    pos: (f32, f32),
    text: &str,
    scale: i32,
    color: (u8, u8, u8, f32),
) {
    let s = scale.clamp(1, 16);
    let ox = pos.0.round() as i32;
    let oy = pos.1.round() as i32;
    let adv = 6 * s;
    let line_h = 9 * s;
    let ca = color.3;
    let mut cx = ox;
    let mut cy = oy;
    for ch in text.chars() {
        if ch == '\n' {
            cx = ox;
            cy += line_h;
            continue;
        }
        let rows = glyph_5x7(ch);
        // Subtle 1px dark shadow for legibility on bright screenshots.
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 != 0 {
                    for sy in 0..s {
                        for sx in 0..s {
                            blend_px(bgra, dims, (cx + rx * s + sx + 1, cy + ry as i32 * s + sy + 1), (0, 0, 0, 0.55 * ca));
                        }
                    }
                }
            }
        }
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 != 0 {
                    for sy in 0..s {
                        for sx in 0..s {
                            blend_px(bgra, dims, (cx + rx * s + sx, cy + ry as i32 * s + sy), color);
                        }
                    }
                }
            }
        }
        cx += adv;
    }
}

fn draw_annotation(bgra: &mut [u8], w: usize, h: usize, item: &Annotation) {
    let dims = (w, h);
    let wf = w as f32;
    let hf = h as f32;
    let scale = (wf.max(hf) / 900.0).clamp(0.6, 3.0);
    let (cb, cg, cr, ca_u8) = unpack_argb(item.color);
    let base_a = if ca_u8 == 0 { 1.0 } else { ca_u8 as f32 / 255.0 };
    let thick = (item.thickness.max(1.0) * scale).max(1.0);

    match &item.kind {
        AnnotationKind::Pen(pts) => {
            if pts.len() == 1 {
                let p = (pts[0].0 * wf, pts[0].1 * hf);
                draw_aa_segment(bgra, dims, p, p, thick * 0.5, (cb, cg, cr, base_a));
            } else {
                for seg in pts.windows(2) {
                    draw_aa_segment(
                        bgra,
                        dims,
                        (seg[0].0 * wf, seg[0].1 * hf),
                        (seg[1].0 * wf, seg[1].1 * hf),
                        thick * 0.5,
                        (cb, cg, cr, base_a),
                    );
                }
            }
        }
        AnnotationKind::Highlighter(pts) => {
            let h_rad = (thick * 2.2).max(4.0);
            let ha = (base_a * 0.36).clamp(0.15, 0.55);
            if pts.len() == 1 {
                let p = (pts[0].0 * wf, pts[0].1 * hf);
                draw_aa_segment(bgra, dims, p, p, h_rad, (cb, cg, cr, ha));
            } else {
                for seg in pts.windows(2) {
                    draw_aa_segment(
                        bgra,
                        dims,
                        (seg[0].0 * wf, seg[0].1 * hf),
                        (seg[1].0 * wf, seg[1].1 * hf),
                        h_rad,
                        (cb, cg, cr, ha),
                    );
                }
            }
        }
        AnnotationKind::Arrow { from, to } => {
            let (x0, y0) = (from.0 * wf, from.1 * hf);
            let (x1, y1) = (to.0 * wf, to.1 * hf);
            let dx = x1 - x0;
            let dy = y1 - y0;
            let len = (dx * dx + dy * dy).sqrt().max(1.0);
            let (ux, uy) = (dx / len, dy / len);
            let head_len = (thick * 4.5).clamp(10.0, len * 0.45);
            let head_w = head_len * 0.58;
            let shaft_end = (x1 - ux * head_len * 0.72, y1 - uy * head_len * 0.72);
            draw_aa_segment(bgra, dims, (x0, y0), shaft_end, thick * 0.5, (cb, cg, cr, base_a));
            let base = (x1 - ux * head_len, y1 - uy * head_len);
            let perp = (-uy * head_w, ux * head_w);
            let p1 = (base.0 + perp.0, base.1 + perp.1);
            let p2 = (base.0 - perp.0, base.1 - perp.1);
            draw_filled_triangle(bgra, dims, (x1, y1), p1, p2, (cb, cg, cr, base_a));
        }
        AnnotationKind::Rect { a, b } => {
            let x0 = a.0.min(b.0) * wf;
            let y0 = a.1.min(b.1) * hf;
            let x1 = a.0.max(b.0) * wf;
            let y1 = a.1.max(b.1) * hf;
            let rad = thick * 0.5;
            let col = (cb, cg, cr, base_a);
            draw_aa_segment(bgra, dims, (x0, y0), (x1, y0), rad, col);
            draw_aa_segment(bgra, dims, (x1, y0), (x1, y1), rad, col);
            draw_aa_segment(bgra, dims, (x1, y1), (x0, y1), rad, col);
            draw_aa_segment(bgra, dims, (x0, y1), (x0, y0), rad, col);
        }
        AnnotationKind::Blur { a, b } => {
            let block = ((wf.max(hf) * 0.015).round() as usize).clamp(6, 24);
            apply_mosaic_blur(
                bgra,
                dims,
                (
                    (a.0 * wf).round() as i32,
                    (a.1 * hf).round() as i32,
                    (b.0 * wf).round() as i32,
                    (b.1 * hf).round() as i32,
                ),
                block,
            );
        }
        AnnotationKind::Text { at, text } => {
            let px_scale = ((thick * 0.85).round() as i32).clamp(2, 10);
            draw_text_label(bgra, dims, (at.0 * wf, at.1 * hf), text, px_scale, (cb, cg, cr, base_a));
        }
    }
}

/// Rasterize all annotations in `doc` onto a copy of `src` and apply `doc.crop` if set.
pub fn rasterize_annotations(src: &Pixels, doc: &AnnotationDoc) -> Pixels {
    let mut out = src.clone();
    let (w, h) = (out.w as usize, out.h as usize);
    if w == 0 || h == 0 {
        return out;
    }
    for item in &doc.items {
        draw_annotation(&mut out.bgra, w, h, item);
    }
    if let Some((cx0, cy0, cx1, cy1)) = doc.crop {
        let l = cx0.min(cx1).clamp(0.0, 1.0);
        let t = cy0.min(cy1).clamp(0.0, 1.0);
        let r = cx0.max(cx1).clamp(0.0, 1.0);
        let b = cy0.max(cy1).clamp(0.0, 1.0);
        let x0 = (l * out.w as f32).round() as u32;
        let y0 = (t * out.h as f32).round() as u32;
        let x1 = (r * out.w as f32).round() as u32;
        let y1 = (b * out.h as f32).round() as u32;
        if x1 > x0 && y1 > y0 {
            return crop_pixels(&out, x0, y0, x1, y1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_canvas(w: u32, h: u32) -> Pixels {
        let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                // Distinct checkerboard so blur visibly averages contrasting pixels.
                let v = if ((x / 2) + (y / 2)) % 2 == 0 { 220u8 } else { 40u8 };
                bgra[i] = v;
                bgra[i + 1] = v;
                bgra[i + 2] = v;
                bgra[i + 3] = 255;
            }
        }
        Pixels { w, h, bgra }
    }

    #[test]
    fn rasterize_every_annotation_tool_and_crop() {
        let src = test_canvas(200, 160);
        let mut doc = AnnotationDoc::default();

        // Pen (pure red)
        doc.push(Annotation {
            kind: AnnotationKind::Pen(vec![(0.05, 0.10), (0.30, 0.10)]),
            color: 0xFFFF_0000,
            thickness: 4.0,
        });
        // Highlighter (translucent yellow)
        doc.push(Annotation {
            kind: AnnotationKind::Highlighter(vec![(0.05, 0.30), (0.35, 0.30)]),
            color: 0xFFFF_FF00,
            thickness: 4.0,
        });
        // Arrow (pure green)
        doc.push(Annotation {
            kind: AnnotationKind::Arrow { from: (0.45, 0.15), to: (0.85, 0.15) },
            color: 0xFF00_FF00,
            thickness: 4.0,
        });
        // Rect (pure blue)
        doc.push(Annotation {
            kind: AnnotationKind::Rect { a: (0.45, 0.35), b: (0.85, 0.55) },
            color: 0xFF00_00FF,
            thickness: 3.5,
        });
        // Mosaic Blur over bottom-left checkerboard
        doc.push(Annotation {
            kind: AnnotationKind::Blur { a: (0.05, 0.65), b: (0.40, 0.90) },
            color: 0xFFFF_FFFF,
            thickness: 3.0,
        });
        // Text (pure white)
        doc.push(Annotation {
            kind: AnnotationKind::Text { at: (0.50, 0.70), text: "LUMO!".into() },
            color: 0xFFFF_FFFF,
            thickness: 3.0,
        });

        let out = rasterize_annotations(&src, &doc);
        assert_eq!((out.w, out.h), (200, 160));
        assert_ne!(out.bgra, src.bgra);

        // Verify red pen pixel near (35, 16).
        let p_pen = &out.bgra[((16 * 200 + 35) * 4) as usize..][..4];
        assert!(p_pen[2] > 200 && p_pen[0] < 40, "expected red pen stroke, got {p_pen:?}");

        // Verify yellow translucent highlighter blends instead of replacing completely.
        let p_hi = &out.bgra[((48 * 200 + 40) * 4) as usize..][..4];
        assert!(p_hi[2] > p_hi[0] + 40 && p_hi[1] > p_hi[0] + 40, "expected yellow tint, got {p_hi:?}");

        // Verify green arrowhead near tip (168, 24).
        let p_arr = &out.bgra[((24 * 200 + 166) * 4) as usize..][..4];
        assert!(p_arr[1] > 200 && p_arr[2] < 40, "expected green arrow, got {p_arr:?}");

        // Verify blue rectangle top edge near (130, 56).
        let p_rect = &out.bgra[((56 * 200 + 130) * 4) as usize..][..4];
        assert!(p_rect[0] > 200 && p_rect[2] < 40, "expected blue rect, got {p_rect:?}");

        // Verify mosaic blur averaged out the 40/220 checkerboard into a mid-gray near (30, 120).
        let p_blur = &out.bgra[((120 * 200 + 30) * 4) as usize..][..4];
        assert!((80..=180).contains(&p_blur[0]), "expected blurred mid-gray, got {p_blur:?}");

        // Verify text drew bright white pixels in the bottom-right text region.
        let mut bright_text_px = 0usize;
        for y in 112..140 {
            for x in 100..190 {
                let p = &out.bgra[((y * 200 + x) * 4) as usize..][..4];
                if p[0] > 245 && p[1] > 245 && p[2] > 245 {
                    bright_text_px += 1;
                }
            }
        }
        assert!(bright_text_px > 25, "expected readable white text pixels, got {bright_text_px}");

        // Verify crop produces exact sub-image dimensions.
        doc.crop = Some((0.25, 0.25, 0.75, 0.75));
        let cropped = rasterize_annotations(&src, &doc);
        assert_eq!((cropped.w, cropped.h), (100, 80));
    }

    #[test]
    fn save_screenshot_writes_png_and_jpeg() {
        let px = test_canvas(64, 48);
        let dir = std::env::temp_dir().join(format!("lumo-cap-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let png = save_screenshot(&px, ShotQuality::Lossless, Some(&dir)).expect("save png");
        assert!(png.extension().is_some_and(|e| e == "png"));
        assert!(std::fs::metadata(&png).unwrap().len() > 64);

        let jpg = save_screenshot(&px, ShotQuality::High, Some(&dir)).expect("save jpg");
        assert!(jpg.extension().is_some_and(|e| e == "jpg"));
        assert!(std::fs::metadata(&jpg).unwrap().len() > 64);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
