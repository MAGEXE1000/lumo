//! Native Windows screenshot capture, sleek Direct2D spring-animated selection & in-place
//! annotation overlay (dual Action × Target floating top bar + anchored 2-row bottom annotation
//! dock using crisp rounded vector icons), WIC PNG/JPEG saving, and pure-Rust pixel-sharp
//! annotation rasterizer.
use crate::image::{self, Pixels};
use lumo_core::annotate::{Annotation, AnnotationDoc, AnnotationKind, AnnotationTool};
use lumo_core::config::{CaptureMode, ShotQuality};
use std::cell::RefCell;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    MonitorFromRect, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT,
    DIB_RGB_COLORS, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_ESCAPE, VK_F11, VK_RETURN,
    VK_SHIFT, VK_SNAPSHOT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, DrawIconEx, EnumWindows,
    GetClassNameW, GetCursorInfo, GetCursorPos, GetIconInfo, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, LoadCursorW, PeekMessageW, PostMessageW,
    PostQuitMessage, RegisterClassW, SetCursor, SetForegroundWindow, SetWindowDisplayAffinity,
    ShowWindow, TranslateMessage, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, GWL_EXSTYLE, HICON,
    ICONINFO, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE,
    IDC_SIZEWE, MSG, PM_REMOVE, SW_SHOW, WDA_EXCLUDEFROMCAPTURE, WM_APP, WM_CHAR, WM_DESTROY,
    WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_QUIT, WM_RBUTTONDOWN,
    WM_SETCURSOR, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const WM_APP_CLOSE_CAPTURE: u32 = WM_APP + 77;
static CAPTURE_OPEN: AtomicBool = AtomicBool::new(false);
static CAPTURE_HWND: AtomicIsize = AtomicIsize::new(0);
static CLOSE_REQUESTED: AtomicBool = AtomicBool::new(false);

/// True while Lumo's capture overlay is currently open on screen.
pub fn is_capture_open() -> bool {
    CAPTURE_OPEN.load(Ordering::SeqCst)
}

/// Smoothly close the active capture overlay if one is open. Returns `true` if a live overlay
/// existed and was signaled to close (so callers toggle it closed instead of stacking a second one).
pub fn close_capture_overlay() -> bool {
    if !CAPTURE_OPEN.load(Ordering::SeqCst) {
        return false;
    }
    CLOSE_REQUESTED.store(true, Ordering::SeqCst);
    let raw = CAPTURE_HWND.load(Ordering::SeqCst);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_APP_CLOSE_CAPTURE, WPARAM(0), LPARAM(0));
        }
    }
    true
}

/// Initial capture & audio toggle state passed into the capture overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordOverlayOpts {
    pub audio_system: bool,
    pub audio_mic: bool,
    pub copy_clipboard: bool,
}

/// Action chosen by the user when completing a screenshot in the overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotAction {
    Copy,
    Save,
    Shelf,
}

/// Result returned when the native capture overlay completes or cancels.
#[derive(Clone, Debug)]
pub enum CaptureResult {
    Shot {
        pixels: Pixels,
        rect: (i32, i32, i32, i32),
        action: ShotAction,
    },
    StartRecord {
        mon_rect: (i32, i32, i32, i32),
        region: Option<(i32, i32, i32, i32)>,
        target_hwnd: Option<isize>,
        audio_system: bool,
        audio_mic: bool,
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
// Direct2D Sleek Capture + In-Place Floating Annotation Overlay
// ---------------------------------------------------------------------------

const COLOR_SWATCHES: [u32; 6] = [
    0xFFEF_4444, // Red #EF4444
    0xFFFA_CC15, // Yellow #FACC15
    0xFF22_C55E, // Green #22C55E
    0xFF3B_82F6, // Blue #3B82F6
    0xFFFF_FFFF, // White #FFFFFF
    0xFF18_181B, // Dark #18181B
];

const SIZE_PRESETS: [(f32, f32); 3] = [
    (2.5, 2.2), // small dot (4.4*k dia)
    (4.5, 3.6), // medium dot (7.2*k dia)
    (8.0, 5.2), // large dot (10.4*k dia)
];

const ANNO_TOOLS: [AnnotationTool; 6] = [
    AnnotationTool::Arrow,
    AnnotationTool::Rect,
    AnnotationTool::Pen,
    AnnotationTool::Text,
    AnnotationTool::Highlighter,
    AnnotationTool::Blur,
];

fn tool_name(t: AnnotationTool) -> &'static str {
    match t {
        AnnotationTool::Arrow => "Arrow",
        AnnotationTool::Rect => "Rectangle",
        AnnotationTool::Pen => "Pen",
        AnnotationTool::Text => "Text",
        AnnotationTool::Highlighter => "Highlight",
        AnnotationTool::Blur => "Blur",
        AnnotationTool::Crop => "Crop",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Selecting,
    Annotating,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CaptureAction {
    Screenshot,
    Record,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CaptureTarget {
    Region,
    Window,
    Full,
}

#[derive(Clone, Copy)]
struct TopButtonDef {
    label: &'static str,
    kind: TopBtnKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TopBtnKind {
    Action(CaptureAction),
    Target(CaptureTarget),
    ToggleSysAudio,
    ToggleMicAudio,
    StartRec,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DockHit {
    Tool(AnnotationTool),
    Undo,
    Redo,
    Action(ShotAction),
    Close,
    Color(usize),
    Size(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResizeEdge {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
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

pub(crate) fn query_monitor_scale(mon_rect: (i32, i32, i32, i32)) -> f32 {
    let rc = RECT {
        left: mon_rect.0,
        top: mon_rect.1,
        right: mon_rect.2,
        bottom: mon_rect.3,
    };
    unsafe {
        let hmon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (0u32, 0u32);
        if !hmon.is_invalid()
            && GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok()
            && dx >= 96
        {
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

#[inline]
fn argb_to_f32(c: u32) -> (f32, f32, f32, f32) {
    let a = ((c >> 24) & 0xFF) as f32 / 255.0;
    let r = ((c >> 16) & 0xFF) as f32 / 255.0;
    let g = ((c >> 8) & 0xFF) as f32 / 255.0;
    let b = (c & 0xFF) as f32 / 255.0;
    (r, g, b, if a <= 0.0 { 1.0 } else { a })
}

#[inline]
fn rect_contains(r: D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

/// Returns dark text color on bright accents and crisp white on deep accents.
#[inline]
fn contrast_ink_on(rgb: (f32, f32, f32)) -> (f32, f32, f32, f32) {
    let luma = 0.2126 * rgb.0 + 0.7152 * rgb.1 + 0.0722 * rgb.2;
    if luma > 0.45 {
        (0.067, 0.067, 0.078, 1.0) // #111114
    } else {
        (0.98, 0.98, 1.0, 1.0)
    }
}

/// Clamped floating 2-row dock position anchored below `sel` (flipping cleanly inside bottom edge if needed).
fn compute_dock_origin(
    sel: (f32, f32, f32, f32),
    dock_w: f32,
    dock_h: f32,
    mon_w: f32,
    mon_h: f32,
    k: f32,
) -> (f32, f32) {
    let (sl, _, sr, sb) = sel;
    let margin = 12.0 * k;
    let gap = 10.0 * k;
    let cx = (sl + sr) * 0.5;
    let x = (cx - dock_w * 0.5).clamp(margin, (mon_w - dock_w - margin).max(margin));
    let below_y = sb + gap;
    let y = if below_y + dock_h <= mon_h - margin {
        below_y
    } else {
        (sb - dock_h - gap).clamp(margin, (mon_h - dock_h - margin).max(margin))
    };
    (x, y)
}

struct DockLayout {
    outer: D2D_RECT_F,
    items: Vec<(D2D_RECT_F, DockHit)>,
    row1_dividers: Vec<(f32, f32, f32)>, // (x, y0, y1)
    row2_divider: (f32, f32, f32),
    tool_label_rect: D2D_RECT_F,
}

struct OverlayState {
    mon_rect: (i32, i32, i32, i32),
    mon_w: f32,
    mon_h: f32,
    k: f32,
    open_editor: bool,
    copy_clipboard: bool,
    accent: (f32, f32, f32),
    frozen: Pixels,
    stage: Stage,
    action: CaptureAction,
    target: CaptureTarget,
    rec_audio_system: bool,
    rec_audio_mic: bool,
    windows: Vec<(isize, (f32, f32, f32, f32))>,
    // Top bar spring & fade
    toolbar_y: SpringVal,
    toolbar_alpha: f32,
    action_x: SpringVal,
    action_w: SpringVal,
    action_init: bool,
    target_x: SpringVal,
    target_w: SpringVal,
    target_init: bool,
    hover_alpha: SpringVal,
    hover_last: Option<usize>,
    hint_alpha: f32,
    veil_alpha: f32,
    created_at: Instant,
    closing_at: Option<Instant>,
    last_frame: Instant,
    // Always-drag selection state (dragging works in EVERY mode!)
    press_down: bool,
    drag_moved: bool,
    dragging: bool,
    drag_start: (f32, f32),
    drag_cur: (f32, f32),
    sel_target: Option<(f32, f32, f32, f32)>,
    sel_window_hwnd: Option<isize>,
    sel_l: SpringVal,
    sel_t: SpringVal,
    sel_r: SpringVal,
    sel_b: SpringVal,
    sel_init: bool,
    // In-place annotation state (`Stage::Annotating`)
    anno_entered: Option<Instant>,
    dock_lift: SpringVal,
    dock_alpha: f32,
    anno_pill_x: SpringVal,
    anno_pill_init: bool,
    anno_sel: (f32, f32, f32, f32),
    anno_tool: AnnotationTool,
    anno_color_idx: usize,
    anno_size_idx: usize,
    doc: AnnotationDoc,
    active_anno: Option<Annotation>,
    drawing_anno: bool,
    resizing_edge: Option<ResizeEdge>,
    resize_anchor: (f32, f32),
    resize_orig: (f32, f32, f32, f32),
    text_edit: Option<((f32, f32), String)>,
    hover_dock: Option<DockHit>,
    // Cursor & finish state
    cursor: (f32, f32),
    hover_btn: Option<usize>,
    shutter_start: Option<Instant>,
    pending_result: Option<CaptureResult>,
    done: bool,
    // Direct2D / DirectWrite resources
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    rt: Option<ID2D1HwndRenderTarget>,
    bmp: Option<ID2D1Bitmap>,
    round_stroke: Option<ID2D1StrokeStyle>,
    label_fmt: IDWriteTextFormat,
    small_fmt: IDWriteTextFormat,
    left_small_fmt: IDWriteTextFormat,
}

impl OverlayState {
    fn begin_close(&mut self) {
        if self.closing_at.is_none() {
            self.closing_at = Some(Instant::now());
            self.pending_result = Some(CaptureResult::Canceled);
        }
    }

    fn top_buttons(&self) -> Vec<TopButtonDef> {
        let mut v = vec![
            TopButtonDef { label: "Shot", kind: TopBtnKind::Action(CaptureAction::Screenshot) },
            TopButtonDef { label: "Record", kind: TopBtnKind::Action(CaptureAction::Record) },
            TopButtonDef { label: "Region", kind: TopBtnKind::Target(CaptureTarget::Region) },
            TopButtonDef { label: "Window", kind: TopBtnKind::Target(CaptureTarget::Window) },
            TopButtonDef { label: "Screen", kind: TopBtnKind::Target(CaptureTarget::Full) },
        ];
        if self.action == CaptureAction::Record {
            v.push(TopButtonDef { label: "", kind: TopBtnKind::ToggleSysAudio });
            v.push(TopButtonDef { label: "", kind: TopBtnKind::ToggleMicAudio });
            v.push(TopButtonDef { label: "Start", kind: TopBtnKind::StartRec });
        }
        v.push(TopButtonDef { label: "", kind: TopBtnKind::Close });
        v
    }

    /// Sleek Lumo dark-glass dual Action × Target top bar (`btn_h = 34*k`, `pad = 6*k`, `total_h = 46*k`).
    fn top_bar_layout(&self) -> (D2D_RECT_F, Vec<(D2D_RECT_F, TopButtonDef)>, Vec<f32>) {
        let k = self.k;
        let btns = self.top_buttons();
        let pad = 6.0 * k;
        let gap = 3.0 * k;
        let div_slot = 13.0 * k;
        let btn_h = 34.0 * k;

        let widths: Vec<f32> = btns
            .iter()
            .map(|b| match b.kind {
                TopBtnKind::Action(CaptureAction::Screenshot) => 78.0 * k,
                TopBtnKind::Action(CaptureAction::Record) => 92.0 * k,
                TopBtnKind::Target(CaptureTarget::Region) => 88.0 * k,
                TopBtnKind::Target(CaptureTarget::Window) => 96.0 * k,
                TopBtnKind::Target(CaptureTarget::Full) => 88.0 * k,
                TopBtnKind::ToggleSysAudio | TopBtnKind::ToggleMicAudio => 34.0 * k,
                TopBtnKind::StartRec => 80.0 * k,
                TopBtnKind::Close => 34.0 * k,
            })
            .collect();

        let needs_div = |kind: TopBtnKind| {
            matches!(
                kind,
                TopBtnKind::Target(CaptureTarget::Region)
                    | TopBtnKind::ToggleSysAudio
                    | TopBtnKind::Close
            )
        };

        let mut total_w = pad * 2.0;
        for (i, &w) in widths.iter().enumerate() {
            if i > 0 {
                if needs_div(btns[i].kind) {
                    total_w += div_slot;
                } else {
                    total_w += gap;
                }
            }
            total_w += w;
        }

        let total_h = btn_h + pad * 2.0; // 46 * k
        let left = (self.mon_w - total_w) * 0.5;
        let top = self.toolbar_y.x;
        let bar = D2D_RECT_F { left, top, right: left + total_w, bottom: top + total_h };

        let mut x = left + pad;
        let mut rects = Vec::with_capacity(btns.len());
        let mut dividers = Vec::with_capacity(3);
        for (i, (b, w)) in btns.into_iter().zip(widths).enumerate() {
            if i > 0 {
                if needs_div(b.kind) {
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

    fn hit_top_bar(&self, x: f32, y: f32) -> Option<(usize, TopBtnKind)> {
        if self.stage != Stage::Selecting {
            return None;
        }
        let (_, btns, _) = self.top_bar_layout();
        for (i, (r, b)) in btns.iter().enumerate() {
            if rect_contains(*r, x, y) {
                return Some((i, b.kind));
            }
        }
        None
    }

    fn in_top_bar(&self, x: f32, y: f32) -> bool {
        if self.stage != Stage::Selecting {
            return false;
        }
        let (bar, _, _) = self.top_bar_layout();
        let pad = 4.0 * self.k;
        x >= bar.left - pad && x <= bar.right + pad && y >= bar.top - pad && y <= bar.bottom + pad
    }

    /// Compact 2-row in-place annotation & action dock anchored below `self.anno_sel`.
    fn dock_layout(&self) -> DockLayout {
        let k = self.k;
        let pad_x = 10.0 * k;
        let pad_top = 8.0 * k;
        let pad_bot = 8.0 * k;
        let row_gap = 6.0 * k;
        let r1_h = 36.0 * k;
        let r2_h = 30.0 * k;
        let gap = 4.0 * k;
        let div_w = 13.0 * k;

        // Row 1 measurements:
        // 6 tool icon buttons (34*k) + div + Undo/Redo (30*k) + div + Copy (84*k) + Save (78*k) + Shelf (80*k) + Close (34*k)
        let tool_w = 34.0 * k;
        let ur_w = 30.0 * k;
        let copy_w = 82.0 * k;
        let save_w = 78.0 * k;
        let shelf_w = 80.0 * k;
        let close_w = 34.0 * k;

        let r1_content_w = (tool_w * 6.0 + gap * 5.0)
            + div_w
            + (ur_w * 2.0 + gap)
            + div_w
            + (copy_w + gap + save_w + gap + shelf_w + gap + close_w);
        let dock_w = r1_content_w + pad_x * 2.0;
        let dock_h = pad_top + r1_h + row_gap + r2_h + pad_bot;

        let (ox, base_y) = compute_dock_origin(self.anno_sel, dock_w, dock_h, self.mon_w, self.mon_h, k);
        let oy = base_y + self.dock_lift.x;
        let outer = D2D_RECT_F { left: ox, top: oy, right: ox + dock_w, bottom: oy + dock_h };

        let mut items = Vec::with_capacity(24);
        let mut row1_dividers = Vec::with_capacity(2);

        // Row 1
        let r1_y = oy + pad_top;
        let mut x = ox + pad_x;
        for (idx, &tool) in ANNO_TOOLS.iter().enumerate() {
            if idx > 0 {
                x += gap;
            }
            items.push((
                D2D_RECT_F { left: x, top: r1_y, right: x + tool_w, bottom: r1_y + r1_h },
                DockHit::Tool(tool),
            ));
            x += tool_w;
        }
        row1_dividers.push((x + div_w * 0.5, r1_y + 7.0 * k, r1_y + r1_h - 7.0 * k));
        x += div_w;

        items.push((
            D2D_RECT_F { left: x, top: r1_y, right: x + ur_w, bottom: r1_y + r1_h },
            DockHit::Undo,
        ));
        x += ur_w + gap;
        items.push((
            D2D_RECT_F { left: x, top: r1_y, right: x + ur_w, bottom: r1_y + r1_h },
            DockHit::Redo,
        ));
        x += ur_w;

        row1_dividers.push((x + div_w * 0.5, r1_y + 7.0 * k, r1_y + r1_h - 7.0 * k));
        x += div_w;

        for (w, hit) in [
            (copy_w, DockHit::Action(ShotAction::Copy)),
            (save_w, DockHit::Action(ShotAction::Save)),
            (shelf_w, DockHit::Action(ShotAction::Shelf)),
            (close_w, DockHit::Close),
        ] {
            items.push((
                D2D_RECT_F { left: x, top: r1_y, right: x + w, bottom: r1_y + r1_h },
                hit,
            ));
            x += w + gap;
        }

        // Row 2: 6 color swatches + divider + 3 visual dot-size buttons + active tool name
        let r2_y = r1_y + r1_h + row_gap;
        let mut x2 = ox + pad_x + 2.0 * k;
        let sw_box = 24.0 * k;
        let sw_gap = 6.0 * k;
        for idx in 0..COLOR_SWATCHES.len() {
            if idx > 0 {
                x2 += sw_gap;
            }
            items.push((
                D2D_RECT_F { left: x2, top: r2_y + 3.0 * k, right: x2 + sw_box, bottom: r2_y + r2_h - 3.0 * k },
                DockHit::Color(idx),
            ));
            x2 += sw_box;
        }
        let row2_divider = (x2 + div_w * 0.5, r2_y + 6.0 * k, r2_y + r2_h - 6.0 * k);
        x2 += div_w;

        let sz_w = 28.0 * k;
        let sz_h = 26.0 * k;
        let sz_y = r2_y + (r2_h - sz_h) * 0.5;
        for idx in 0..SIZE_PRESETS.len() {
            if idx > 0 {
                x2 += gap;
            }
            items.push((
                D2D_RECT_F { left: x2, top: sz_y, right: x2 + sz_w, bottom: sz_y + sz_h },
                DockHit::Size(idx),
            ));
            x2 += sz_w;
        }
        x2 += 12.0 * k;
        let tool_label_rect = D2D_RECT_F {
            left: x2,
            top: r2_y,
            right: outer.right - pad_x,
            bottom: r2_y + r2_h,
        };

        DockLayout { outer, items, row1_dividers, row2_divider, tool_label_rect }
    }

    fn hit_dock(&self, x: f32, y: f32) -> Option<DockHit> {
        if self.stage != Stage::Annotating {
            return None;
        }
        let dl = self.dock_layout();
        for (r, hit) in &dl.items {
            if rect_contains(*r, x, y) {
                return Some(*hit);
            }
        }
        None
    }

    fn in_dock(&self, x: f32, y: f32) -> bool {
        if self.stage != Stage::Annotating {
            return false;
        }
        let dl = self.dock_layout();
        rect_contains(dl.outer, x, y)
    }

    fn hit_resize_edge(&self, x: f32, y: f32) -> Option<ResizeEdge> {
        if self.stage != Stage::Annotating {
            return None;
        }
        let (l, t, r, b) = self.anno_sel;
        let tol = 8.0 * self.k;
        let near_l = (x - l).abs() <= tol;
        let near_r = (x - r).abs() <= tol;
        let near_t = (y - t).abs() <= tol;
        let near_b = (y - b).abs() <= tol;
        let in_x = x >= l - tol && x <= r + tol;
        let in_y = y >= t - tol && y <= b + tol;
        if near_l && near_t { return Some(ResizeEdge::TopLeft); }
        if near_r && near_t { return Some(ResizeEdge::TopRight); }
        if near_l && near_b { return Some(ResizeEdge::BottomLeft); }
        if near_r && near_b { return Some(ResizeEdge::BottomRight); }
        if near_t && in_x { return Some(ResizeEdge::Top); }
        if near_b && in_x { return Some(ResizeEdge::Bottom); }
        if near_l && in_y { return Some(ResizeEdge::Left); }
        if near_r && in_y { return Some(ResizeEdge::Right); }
        None
    }

    fn in_anno_sel(&self, x: f32, y: f32) -> bool {
        let (l, t, r, b) = self.anno_sel;
        x >= l && x <= r && y >= t && y <= b
    }

    fn to_norm(&self, x: f32, y: f32) -> (f32, f32) {
        let (l, t, r, b) = self.anno_sel;
        let w = (r - l).max(1.0);
        let h = (b - t).max(1.0);
        (((x - l) / w).clamp(0.0, 1.0), ((y - t) / h).clamp(0.0, 1.0))
    }

    fn commit_text_if_any(&mut self) {
        if let Some((at, txt)) = self.text_edit.take() {
            let trimmed = txt.trim().to_string();
            if !trimmed.is_empty() {
                self.doc.push(Annotation {
                    kind: AnnotationKind::Text { at, text: trimmed },
                    color: COLOR_SWATCHES[self.anno_color_idx],
                    thickness: SIZE_PRESETS[self.anno_size_idx].0,
                });
            }
        }
    }

    fn enter_annotating(&mut self, l: f32, t: f32, r: f32, b: f32) {
        let l = l.round().clamp(0.0, self.mon_w - 8.0);
        let t = t.round().clamp(0.0, self.mon_h - 8.0);
        let r = r.round().clamp(l + 8.0, self.mon_w);
        let b = b.round().clamp(t + 8.0, self.mon_h);
        if !self.open_editor {
            let act = if self.copy_clipboard { ShotAction::Copy } else { ShotAction::Save };
            self.finish_shot_immediately(l, t, r, b, act);
            return;
        }
        self.anno_sel = (l, t, r, b);
        self.stage = Stage::Annotating;
        self.anno_entered = Some(Instant::now());
        self.dock_lift = SpringVal::new(12.0 * self.k);
        self.dock_alpha = 0.0;
        self.hover_btn = None;
        self.hover_dock = None;
    }

    fn finish_shot_immediately(&mut self, l: f32, t: f32, r: f32, b: f32, action: ShotAction) {
        let x0 = l.round().clamp(0.0, self.mon_w) as u32;
        let y0 = t.round().clamp(0.0, self.mon_h) as u32;
        let x1 = r.round().clamp(0.0, self.mon_w) as u32;
        let y1 = b.round().clamp(0.0, self.mon_h) as u32;
        if x1.saturating_sub(x0) < 4 || y1.saturating_sub(y0) < 4 {
            self.pending_result = Some(CaptureResult::Canceled);
            self.done = true;
            return;
        }
        let cropped = crop_pixels(&self.frozen, x0, y0, x1, y1);
        let pixels = if self.doc.items.is_empty() {
            cropped
        } else {
            rasterize_annotations(&cropped, &self.doc)
        };
        let rect = (
            self.mon_rect.0 + x0 as i32,
            self.mon_rect.1 + y0 as i32,
            self.mon_rect.0 + x1 as i32,
            self.mon_rect.1 + y1 as i32,
        );
        self.pending_result = Some(CaptureResult::Shot { pixels, rect, action });
        self.done = true;
    }

    fn complete_annotating(&mut self, action: ShotAction) {
        self.commit_text_if_any();
        let (l, t, r, b) = self.anno_sel;
        self.finish_shot_immediately(l, t, r, b, action);
    }

    fn window_under(&self, x: f32, y: f32) -> Option<(isize, (f32, f32, f32, f32))> {
        self.windows
            .iter()
            .copied()
            .find(|&(_, (l, t, r, b))| x >= l && x <= r && y >= t && y <= b)
    }

    fn hint_text(&self) -> &'static str {
        match (self.action, self.target) {
            (CaptureAction::Screenshot, CaptureTarget::Region) => "Drag to capture · Esc or F11 to close",
            (CaptureAction::Screenshot, CaptureTarget::Window) => "Click a window or drag a region · Esc to close",
            (CaptureAction::Screenshot, CaptureTarget::Full) => "Click to capture screen or drag a region",
            (CaptureAction::Record, CaptureTarget::Region) => "Drag a region to record · Enter for fullscreen",
            (CaptureAction::Record, CaptureTarget::Window) => "Click a window to record or drag a region",
            (CaptureAction::Record, CaptureTarget::Full) => "Click anywhere or Start to record fullscreen",
        }
    }

    fn trigger_full_shot(&mut self) {
        if self.open_editor {
            self.enter_annotating(0.0, 0.0, self.mon_w, self.mon_h);
        } else {
            self.sel_target = Some((0.0, 0.0, self.mon_w, self.mon_h));
            self.shutter_start = Some(Instant::now());
            let act = if self.copy_clipboard { ShotAction::Copy } else { ShotAction::Save };
            self.pending_result = Some(CaptureResult::Shot {
                pixels: self.frozen.clone(),
                rect: self.mon_rect,
                action: act,
            });
        }
    }

    fn start_recording(&mut self, region_local: Option<(f32, f32, f32, f32)>, target_hwnd: Option<isize>) {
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
            target_hwnd: if region.is_some() { target_hwnd } else { None },
            audio_system: self.rec_audio_system,
            audio_mic: self.rec_audio_mic,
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
            pixelSize: D2D_SIZE_U { width: self.frozen.w, height: self.frozen.h },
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
                rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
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
                        D2D_SIZE_U { width: self.frozen.w, height: self.frozen.h },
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

        // Smooth enter fade (150ms cubic-out) & smooth exit fade (130ms cubic-out).
        let age = now.duration_since(self.created_at).as_secs_f32();
        let t_veil = (age / 0.15).clamp(0.0, 1.0);
        let ease_in = 1.0 - (1.0 - t_veil).powi(3);
        let close_mul = if let Some(ca) = self.closing_at {
            let ct = (now.duration_since(ca).as_secs_f32() / 0.13).clamp(0.0, 1.0);
            if ct >= 1.0 {
                self.done = true;
                return;
            }
            1.0 - ct * ct
        } else {
            1.0
        };
        let is_closing = self.closing_at.is_some();
        self.veil_alpha = ease_in * 0.44 * close_mul;

        // Top mode bar slides in during Selecting and smoothly slides/fades away on Annotating or close.
        if self.stage == Stage::Selecting && !is_closing {
            self.toolbar_y.step(22.0 * k, dt, 420.0, 30.0);
            self.toolbar_alpha = (self.toolbar_alpha + dt * 8.0).min(1.0);
        } else {
            self.toolbar_y.step(-72.0 * k, dt, 380.0, 30.0);
            self.toolbar_alpha = (self.toolbar_alpha - dt * 9.5).max(0.0);
        }

        // Bottom annotation dock springs up smoothly by 12*k + alpha fade over 160 ms.
        if self.stage == Stage::Annotating {
            if is_closing {
                self.dock_lift.step(14.0 * k, dt, 380.0, 30.0);
                self.dock_alpha = (self.dock_alpha * close_mul).max(0.0);
            } else {
                self.dock_lift.step(0.0, dt, 420.0, 30.0);
                if let Some(at) = self.anno_entered {
                    let ta = (now.duration_since(at).as_secs_f32() / 0.16).clamp(0.0, 1.0);
                    self.dock_alpha = 1.0 - (1.0 - ta).powi(3);
                }
            }
            // Spring-gliding active tool highlight inside annotation dock
            let dl = self.dock_layout();
            if let Some((tr, _)) = dl.items.iter().find(|(_, hit)| *hit == DockHit::Tool(self.anno_tool)) {
                let rel_x = tr.left - dl.outer.left;
                if !self.anno_pill_init {
                    self.anno_pill_x = SpringVal::new(rel_x);
                    self.anno_pill_init = true;
                } else {
                    self.anno_pill_x.step(rel_x, dt, 460.0, 32.0);
                }
            }
        }

        // Hint pill fade
        let hint_target = if self.stage == Stage::Selecting && !is_closing && !self.dragging && self.shutter_start.is_none() {
            ease_in
        } else {
            0.0
        };
        let hint_rate = if hint_target < self.hint_alpha { 14.0 } else { 8.0 };
        self.hint_alpha += (hint_target - self.hint_alpha) * (hint_rate * dt).min(1.0);

        // Hover spring for top bar
        if let Some(hb) = self.hover_btn {
            self.hover_last = Some(hb);
            self.hover_alpha.step(1.0, dt, 520.0, 38.0);
        } else {
            self.hover_alpha.step(0.0, dt, 420.0, 36.0);
            if self.hover_alpha.x < 0.02 {
                self.hover_last = None;
            }
        }

        let (bar, btns, dividers) = self.top_bar_layout();
        // Spring-sliding Action highlight pill (`Shot` | `Record`)
        if let Some((ar, _)) = btns.iter().find(|(_, b)| matches!(b.kind, TopBtnKind::Action(a) if a == self.action)) {
            let rel_x = ar.left - bar.left;
            let rel_w = ar.right - ar.left;
            if !self.action_init {
                self.action_x = SpringVal::new(rel_x);
                self.action_w = SpringVal::new(rel_w);
                self.action_init = true;
            } else {
                self.action_x.step(rel_x, dt, 460.0, 32.0);
                self.action_w.step(rel_w, dt, 460.0, 32.0);
            }
        }
        // Spring-sliding Target highlight pill (`Region` | `Window` | `Screen`)
        if let Some((tr, _)) = btns.iter().find(|(_, b)| matches!(b.kind, TopBtnKind::Target(t) if t == self.target)) {
            let rel_x = tr.left - bar.left;
            let rel_w = tr.right - tr.left;
            if !self.target_init {
                self.target_x = SpringVal::new(rel_x);
                self.target_w = SpringVal::new(rel_w);
                self.target_init = true;
            } else {
                self.target_x.step(rel_x, dt, 460.0, 32.0);
                self.target_w.step(rel_w, dt, 460.0, 32.0);
            }
        }

        // Selection box during Selecting (Always-Drag overrides Window/Full cleanly!)
        if self.stage == Stage::Selecting {
            let target = if self.dragging {
                let l = self.drag_start.0.min(self.drag_cur.0);
                let t = self.drag_start.1.min(self.drag_cur.1);
                let r = self.drag_start.0.max(self.drag_cur.0);
                let b = self.drag_start.1.max(self.drag_cur.1);
                Some((l, t, r, b))
            } else if self.target == CaptureTarget::Window {
                if self.in_top_bar(self.cursor.0, self.cursor.1) {
                    self.sel_target
                } else if let Some((h, rect)) = self.window_under(self.cursor.0, self.cursor.1) {
                    self.sel_window_hwnd = Some(h);
                    self.sel_target = Some(rect);
                    Some(rect)
                } else {
                    self.sel_window_hwnd = None;
                    self.sel_target = None;
                    None
                }
            } else if self.target == CaptureTarget::Full {
                self.sel_window_hwnd = None;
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
        }

        // Shutter flash (only when open_editor == false)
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
        let acc = self.accent;
        let is_rec = self.action == CaptureAction::Record;

        unsafe {
            rt.BeginDraw();
            let full = D2D_RECT_F { left: 0.0, top: 0.0, right: self.mon_w, bottom: self.mon_h };
            rt.DrawBitmap(&bmp, Some(&full), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);

            // Active selection bounds (either Selecting or Annotating)
            let active_sel = if self.stage == Stage::Annotating {
                Some(self.anno_sel)
            } else if self.sel_init && (self.sel_r.x - self.sel_l.x) > 2.0 && (self.sel_b.x - self.sel_t.x) > 2.0 {
                Some((
                    self.sel_l.x.clamp(0.0, self.mon_w),
                    self.sel_t.x.clamp(0.0, self.mon_h),
                    self.sel_r.x.clamp(self.sel_l.x.clamp(0.0, self.mon_w), self.mon_w),
                    self.sel_b.x.clamp(self.sel_t.x.clamp(0.0, self.mon_h), self.mon_h),
                ))
            } else {
                None
            };

            if let Some(vb) = make_brush(&rt, 0.0, 0.0, 0.0, self.veil_alpha) {
                if let Some((sl, st, sr, sb)) = active_sel {
                    rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: 0.0, right: self.mon_w, bottom: st }, &vb);
                    rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: sb, right: self.mon_w, bottom: self.mon_h }, &vb);
                    rt.FillRectangle(&D2D_RECT_F { left: 0.0, top: st, right: sl, bottom: sb }, &vb);
                    rt.FillRectangle(&D2D_RECT_F { left: sr, top: st, right: self.mon_w, bottom: sb }, &vb);

                    // Live in-place annotations clipped cleanly to `anno_sel`!
                    if self.stage == Stage::Annotating {
                        let clip_r = D2D_RECT_F { left: sl, top: st, right: sr, bottom: sb };
                        rt.PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        for item in &self.doc.items {
                            self.draw_live_annotation(&rt, item, (sl, st, sr, sb), round_ss);
                        }
                        if let Some(ref cur) = self.active_anno {
                            self.draw_live_annotation(&rt, cur, (sl, st, sr, sb), round_ss);
                        }
                        if let Some((at, ref txt)) = self.text_edit {
                            self.draw_live_text_input(&rt, at, txt, (sl, st, sr, sb), now);
                        }
                        rt.PopAxisAlignedClip();
                    }

                    // Selection frame border + soft outer glow in Record mode + crisp corner handles
                    let border_col = if self.stage == Stage::Annotating {
                        (acc.0, acc.1, acc.2, 0.92 * close_mul)
                    } else if is_rec {
                        (0.945, 0.267, 0.267, 0.96 * close_mul)
                    } else {
                        (acc.0, acc.1, acc.2, 0.92 * close_mul)
                    };
                    // Subtle soft crimson preview halo around Record target bounds
                    if self.stage == Stage::Selecting && is_rec {
                        let pulse = 0.65 + 0.35 * (0.5 + 0.5 * (age * 3.0).sin());
                        for (spread, a) in [(6.0 * k, 0.14 * pulse * close_mul), (3.0 * k, 0.24 * pulse * close_mul)] {
                            if let Some(gb) = make_brush(&rt, 0.945, 0.267, 0.267, a) {
                                rt.DrawRectangle(
                                    &D2D_RECT_F {
                                        left: (sl - spread * 0.5).max(1.0),
                                        top: (st - spread * 0.5).max(1.0),
                                        right: (sr + spread * 0.5).min(self.mon_w - 1.0),
                                        bottom: (sb + spread * 0.5).min(self.mon_h - 1.0),
                                    },
                                    &gb,
                                    spread,
                                    None,
                                );
                            }
                        }
                    }
                    if let Some(wb) = make_brush(&rt, border_col.0, border_col.1, border_col.2, border_col.3) {
                        rt.DrawRectangle(
                            &D2D_RECT_F { left: sl, top: st, right: sr, bottom: sb },
                            &wb,
                            (if is_rec && self.stage == Stage::Selecting { 2.0 } else { 1.5 }) * k,
                            None,
                        );
                        if self.stage == Stage::Annotating {
                            // Subtle corner & edge resize handles
                            let mx = (sl + sr) * 0.5;
                            let my = (st + sb) * 0.5;
                            let hr = 3.6 * k;
                            if let Some(fill) = make_brush(&rt, 0.98, 0.98, 1.0, 0.96 * close_mul) {
                                for (hx, hy) in [
                                    (sl, st), (mx, st), (sr, st),
                                    (sl, my), (sr, my),
                                    (sl, sb), (mx, sb), (sr, sb),
                                ] {
                                    let hrect = D2D_RECT_F {
                                        left: hx - hr,
                                        top: hy - hr,
                                        right: hx + hr,
                                        bottom: hy + hr,
                                    };
                                    rt.FillRoundedRectangle(
                                        &D2D1_ROUNDED_RECT { rect: hrect, radiusX: 2.0 * k, radiusY: 2.0 * k },
                                        &fill,
                                    );
                                    rt.DrawRoundedRectangle(
                                        &D2D1_ROUNDED_RECT { rect: hrect, radiusX: 2.0 * k, radiusY: 2.0 * k },
                                        &wb,
                                        1.2 * k,
                                        None,
                                    );
                                }
                            }
                        } else if self.dragging || self.target == CaptureTarget::Region {
                            let blen = (13.0 * k).min((sr - sl) * 0.35).min((sb - st) * 0.35);
                            if blen >= 4.0 {
                                let bsw = 2.5 * k;
                                d2d_line(&rt, (sl, st + blen), (sl, st), &wb, bsw, round_ss);
                                d2d_line(&rt, (sl, st), (sl + blen, st), &wb, bsw, round_ss);
                                d2d_line(&rt, (sr - blen, st), (sr, st), &wb, bsw, round_ss);
                                d2d_line(&rt, (sr, st), (sr, st + blen), &wb, bsw, round_ss);
                                d2d_line(&rt, (sl, sb - blen), (sl, sb), &wb, bsw, round_ss);
                                d2d_line(&rt, (sl, sb), (sl + blen, sb), &wb, bsw, round_ss);
                                d2d_line(&rt, (sr - blen, sb), (sr, sb), &wb, bsw, round_ss);
                                d2d_line(&rt, (sr, sb), (sr, sb - blen), &wb, bsw, round_ss);
                            }
                        }
                    }

                    // Compact `W × H` pill just above top-left of selection (`8*k` radius, `#111115` @ 92%).
                    let sw = (sr - sl).round() as i32;
                    let sh = (sb - st).round() as i32;
                    let show_dim = sw >= 8 && sh >= 8 && (self.stage == Stage::Annotating || self.dragging || self.target != CaptureTarget::Full);
                    if show_dim {
                        let dim_txt = format!("{sw} × {sh}");
                        let pill_w = (dim_txt.chars().count() as f32 * 7.8 + 20.0) * k;
                        let pill_h = 26.0 * k;
                        let margin = 10.0 * k;
                        let px = sl.clamp(margin, (self.mon_w - pill_w - margin).max(margin));
                        let above_y = st - pill_h - 8.0 * k;
                        let collides_top = self.toolbar_alpha > 0.05
                            && px < bar.right + 6.0 * k
                            && (px + pill_w) > bar.left - 6.0 * k
                            && above_y < bar.bottom + 8.0 * k
                            && (above_y + pill_h) > bar.top - 6.0 * k;
                        let py = if above_y >= margin && !collides_top {
                            above_y
                        } else {
                            (st + 8.0 * k).min(self.mon_h - pill_h - margin)
                        };
                        let pr = D2D_RECT_F { left: px, top: py, right: px + pill_w, bottom: py + pill_h };
                        let prad = 8.0 * k;
                        if let Some(bg) = make_brush(&rt, 0.067, 0.067, 0.082, 0.92 * close_mul) {
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: pr, radiusX: prad, radiusY: prad }, &bg);
                        }
                        if let Some(hl) = make_brush(&rt, 1.0, 1.0, 1.0, 0.11 * close_mul) {
                            rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: pr, radiusX: prad, radiusY: prad }, &hl, 1.0 * k, None);
                        }
                        if let Some(fg) = make_brush(&rt, 0.95, 0.95, 0.97, 0.96 * close_mul) {
                            let wide: Vec<u16> = dim_txt.encode_utf16().collect();
                            rt.DrawText(&wide, &self.small_fmt, &pr, &fg, Default::default(), Default::default());
                        }
                    }
                } else {
                    rt.FillRectangle(&full, &vb);
                }
            }

            // Subtle precision crosshair guides when ready to drag in Region target
            if self.stage == Stage::Selecting
                && !is_closing
                && self.target == CaptureTarget::Region
                && !self.dragging
                && !self.in_top_bar(self.cursor.0, self.cursor.1)
                && self.shutter_start.is_none()
            {
                let (cx, cy) = self.cursor;
                if let Some(gb) = make_brush(&rt, 1.0, 1.0, 1.0, 0.15 * ease_in) {
                    let gpad = 4.0 * k;
                    let (bl, br, bt, bb) = (bar.left - gpad, bar.right + gpad, bar.top - gpad, bar.bottom + gpad);
                    if cx >= bl && cx <= br {
                        if bt > 0.0 { d2d_line(&rt, (cx, 0.0), (cx, bt), &gb, 1.0 * k, None); }
                        if bb < self.mon_h { d2d_line(&rt, (cx, bb), (cx, self.mon_h), &gb, 1.0 * k, None); }
                    } else {
                        d2d_line(&rt, (cx, 0.0), (cx, self.mon_h), &gb, 1.0 * k, None);
                    }
                    if cy >= bt && cy <= bb {
                        if bl > 0.0 { d2d_line(&rt, (0.0, cy), (bl, cy), &gb, 1.0 * k, None); }
                        if br < self.mon_w { d2d_line(&rt, (br, cy), (self.mon_w, cy), &gb, 1.0 * k, None); }
                    } else {
                        d2d_line(&rt, (0.0, cy), (self.mon_w, cy), &gb, 1.0 * k, None);
                    }
                }
            }

            // Sleek Lumo dark-glass top capture bar (Action × Target + Record controls)
            if self.toolbar_alpha > 0.01 {
                let ta = self.toolbar_alpha;
                let dock_rad = 15.0 * k;
                let btn_rad = 10.0 * k;
                draw_ambient_shadow(&rt, bar, dock_rad, k, ta);
                if let Some(bg) = make_brush(&rt, 0.067, 0.067, 0.082, 0.94 * ta) {
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar, radiusX: dock_rad, radiusY: dock_rad }, &bg);
                }
                if let Some(hl) = make_brush(&rt, 1.0, 1.0, 1.0, 0.10 * ta) {
                    rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: bar, radiusX: dock_rad, radiusY: dock_rad }, &hl, 1.0 * k, None);
                }
                if let Some(db) = make_brush(&rt, 1.0, 1.0, 1.0, 0.10 * ta) {
                    let (dv_t, dv_b) = (bar.top + 11.0 * k, bar.bottom - 11.0 * k);
                    for &dx in &dividers {
                        d2d_line(&rt, (dx, dv_t), (dx, dv_b), &db, 1.0 * k, None);
                    }
                }

                // Hover tint on non-active top button
                if let Some(h_idx) = self.hover_last {
                    if self.hover_alpha.x > 0.02 {
                        if let Some((hr, hb)) = btns.get(h_idx) {
                            let is_active = matches!(hb.kind, TopBtnKind::Action(a) if a == self.action)
                                || matches!(hb.kind, TopBtnKind::Target(t) if t == self.target);
                            if !is_active && hb.kind != TopBtnKind::StartRec {
                                if let Some(hbr) = make_brush(&rt, 1.0, 1.0, 1.0, 0.08 * self.hover_alpha.x * ta) {
                                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: *hr, radiusX: btn_rad, radiusY: btn_rad }, &hbr);
                                }
                            }
                        }
                    }
                }

                // Spring-sliding Action highlight pill (`Shot` | `Record`)
                if self.action_init {
                    let ar = D2D_RECT_F {
                        left: bar.left + self.action_x.x,
                        top: bar.top + 6.0 * k,
                        right: bar.left + self.action_x.x + self.action_w.x,
                        bottom: bar.bottom - 6.0 * k,
                    };
                    let (cr, cg, cb, ca) = if is_rec {
                        (0.937, 0.267, 0.267, 0.24 * ta)
                    } else {
                        (acc.0, acc.1, acc.2, 0.22 * ta)
                    };
                    if let Some(ab) = make_brush(&rt, cr, cg, cb, ca) {
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ar, radiusX: btn_rad, radiusY: btn_rad }, &ab);
                    }
                    if let Some(ring) = make_brush(&rt, cr, cg, cb, 0.34 * ta) {
                        rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: ar, radiusX: btn_rad, radiusY: btn_rad }, &ring, 1.0 * k, None);
                    }
                }

                // Spring-sliding Target highlight pill (`Region` | `Window` | `Screen`)
                if self.target_init {
                    let tr = D2D_RECT_F {
                        left: bar.left + self.target_x.x,
                        top: bar.top + 6.0 * k,
                        right: bar.left + self.target_x.x + self.target_w.x,
                        bottom: bar.bottom - 6.0 * k,
                    };
                    if let Some(tb) = make_brush(&rt, 1.0, 1.0, 1.0, 0.12 * ta) {
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: tr, radiusX: btn_rad, radiusY: btn_rad }, &tb);
                    }
                    if let Some(ring) = make_brush(&rt, 1.0, 1.0, 1.0, 0.16 * ta) {
                        rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: tr, radiusX: btn_rad, radiusY: btn_rad }, &ring, 1.0 * k, None);
                    }
                }

                for (idx, (r, b)) in btns.iter().enumerate() {
                    let active_act = matches!(b.kind, TopBtnKind::Action(a) if a == self.action);
                    let active_tgt = matches!(b.kind, TopBtnKind::Target(t) if t == self.target);
                    let hovered = self.hover_btn == Some(idx);

                    if b.kind == TopBtnKind::StartRec {
                        let boost = if hovered { 0.98 } else { 0.90 };
                        if let Some(sb) = make_brush(&rt, 0.937, 0.267, 0.267, boost * ta) {
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: *r, radiusX: btn_rad, radiusY: btn_rad }, &sb);
                        }
                    } else if matches!(b.kind, TopBtnKind::ToggleSysAudio | TopBtnKind::ToggleMicAudio) {
                        let on = match b.kind {
                            TopBtnKind::ToggleSysAudio => self.rec_audio_system,
                            TopBtnKind::ToggleMicAudio => self.rec_audio_mic,
                            _ => false,
                        };
                        if on {
                            if let Some(ab) = make_brush(&rt, acc.0, acc.1, acc.2, 0.20 * ta) {
                                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: *r, radiusX: btn_rad, radiusY: btn_rad }, &ab);
                            }
                        }
                    }

                    let icon_col = match b.kind {
                        TopBtnKind::Action(CaptureAction::Record) => (0.96, 0.30, 0.29, ta),
                        TopBtnKind::Action(CaptureAction::Screenshot) if active_act => (acc.0, acc.1, acc.2, ta),
                        TopBtnKind::Target(_) if active_tgt => if is_rec { (0.96, 0.38, 0.36, ta) } else { (acc.0, acc.1, acc.2, ta) },
                        TopBtnKind::ToggleSysAudio => {
                            if self.rec_audio_system { (acc.0, acc.1, acc.2, ta) } else { (0.58, 0.58, 0.64, 0.80 * ta) }
                        }
                        TopBtnKind::ToggleMicAudio => {
                            if self.rec_audio_mic { (acc.0, acc.1, acc.2, ta) } else { (0.58, 0.58, 0.64, 0.80 * ta) }
                        }
                        TopBtnKind::StartRec => (1.0, 1.0, 1.0, ta),
                        TopBtnKind::Close => {
                            if hovered { (1.0, 1.0, 1.0, 0.96 * ta) } else { (0.76, 0.76, 0.82, 0.86 * ta) }
                        }
                        _ => (0.78, 0.78, 0.84, 0.88 * ta),
                    };
                    let text_col = match b.kind {
                        TopBtnKind::Action(_) if active_act => (0.99, 0.99, 1.0, ta),
                        TopBtnKind::Target(_) if active_tgt => (0.99, 0.99, 1.0, ta),
                        TopBtnKind::StartRec => (1.0, 1.0, 1.0, ta),
                        _ => (0.82, 0.82, 0.87, 0.88 * ta),
                    };

                    let cy = (r.top + r.bottom) * 0.5;
                    let cx = (r.left + r.right) * 0.5;
                    match b.kind {
                        TopBtnKind::Close => {
                            draw_close_icon(&rt, cx, cy, k, icon_col, round_ss);
                        }
                        TopBtnKind::ToggleSysAudio => {
                            draw_audio_sys_icon(&rt, cx, cy, k, self.rec_audio_system, icon_col, round_ss);
                        }
                        TopBtnKind::ToggleMicAudio => {
                            draw_audio_mic_icon(&rt, cx, cy, k, self.rec_audio_mic, icon_col, round_ss);
                        }
                        _ => {
                            let icx = r.left + 17.5 * k;
                            match b.kind {
                                TopBtnKind::Action(CaptureAction::Screenshot) => draw_shot_icon(&rt, icx, cy, k, icon_col, round_ss),
                                TopBtnKind::Action(CaptureAction::Record) => draw_record_icon(&rt, icx, cy, k, icon_col, round_ss),
                                TopBtnKind::Target(CaptureTarget::Region) => draw_region_icon(&rt, icx, cy, k, icon_col, round_ss),
                                TopBtnKind::Target(CaptureTarget::Window) => draw_window_icon(&rt, icx, cy, k, icon_col, round_ss),
                                TopBtnKind::Target(CaptureTarget::Full) => draw_screen_icon(&rt, icx, cy, k, icon_col, round_ss),
                                TopBtnKind::StartRec => draw_start_dot_icon(&rt, icx, cy, k, ta),
                                _ => {}
                            }
                            if let Some(tb) = make_brush(&rt, text_col.0, text_col.1, text_col.2, text_col.3) {
                                let txt_r = D2D_RECT_F {
                                    left: r.left + 30.0 * k,
                                    top: r.top,
                                    right: r.right - 6.0 * k,
                                    bottom: r.bottom,
                                };
                                let wide: Vec<u16> = b.label.encode_utf16().collect();
                                rt.DrawText(&wide, &self.label_fmt, &txt_r, &tb, Default::default(), Default::default());
                            }
                        }
                    }
                }
            }

            // In-Place Anchored 2-Row Floating Annotation & Action Dock (`Stage::Annotating`)
            if self.stage == Stage::Annotating && self.dock_alpha > 0.01 {
                self.paint_annotation_dock(&rt, round_ss);
            }

            // Subtle bottom-center hint pill while Selecting
            if self.hint_alpha > 0.02 {
                let hint = self.hint_text();
                let hint_w = (hint.chars().count() as f32 * 7.0 + 30.0) * k;
                let hint_h = 31.0 * k;
                let hx = (self.mon_w - hint_w) * 0.5;
                let hy = self.mon_h - hint_h - 26.0 * k;
                let hr = D2D_RECT_F { left: hx, top: hy, right: hx + hint_w, bottom: hy + hint_h };
                let hrad = hint_h * 0.5;
                draw_ambient_shadow(&rt, hr, hrad, k, self.hint_alpha * 0.72);
                if let Some(bg) = make_brush(&rt, 0.067, 0.067, 0.082, 0.88 * self.hint_alpha) {
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: hr, radiusX: hrad, radiusY: hrad }, &bg);
                }
                if let Some(hl) = make_brush(&rt, 1.0, 1.0, 1.0, 0.10 * self.hint_alpha) {
                    rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: hr, radiusX: hrad, radiusY: hrad }, &hl, 1.0 * k, None);
                }
                if let Some(fg) = make_brush(&rt, 0.88, 0.88, 0.92, 0.90 * self.hint_alpha) {
                    let wide: Vec<u16> = hint.encode_utf16().collect();
                    rt.DrawText(&wide, &self.small_fmt, &hr, &fg, Default::default(), Default::default());
                }
            }

            if shutter_alpha > 0.005 {
                if let Some(fb) = make_brush(&rt, 1.0, 1.0, 1.0, shutter_alpha) {
                    rt.FillRectangle(&full, &fb);
                }
            }

            let _ = rt.EndDraw(None, None);
        }
    }

    unsafe fn paint_annotation_dock(&self, rt: &ID2D1HwndRenderTarget, ss: Option<&ID2D1StrokeStyle>) {
        let k = self.k;
        let da = self.dock_alpha;
        let acc = self.accent;
        let dl = self.dock_layout();
        let rad = 14.0 * k;

        unsafe {
            draw_ambient_shadow(rt, dl.outer, rad, k, da);
            // #111115 @ 95% fill + 1*k rgba(255,255,255,0.10) hairline
            if let Some(bg) = make_brush(rt, 0.067, 0.067, 0.082, 0.95 * da) {
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: dl.outer, radiusX: rad, radiusY: rad }, &bg);
            }
            if let Some(hl) = make_brush(rt, 1.0, 1.0, 1.0, 0.10 * da) {
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: dl.outer, radiusX: rad, radiusY: rad }, &hl, 1.0 * k, None);
            }

            // Hairline dividers
            if let Some(db) = make_brush(rt, 1.0, 1.0, 1.0, 0.10 * da) {
                for &(dx, y0, y1) in &dl.row1_dividers {
                    d2d_line(rt, (dx, y0), (dx, y1), &db, 1.0 * k, None);
                }
                let (dx, y0, y1) = dl.row2_divider;
                d2d_line(rt, (dx, y0), (dx, y1), &db, 1.0 * k, None);
            }

            let btn_r = 8.0 * k;
            let ink_on_acc = contrast_ink_on(acc);

            // Spring-gliding active tool highlight pill
            if self.anno_pill_init {
                if let Some((first_r, _)) = dl.items.first() {
                    let pr = D2D_RECT_F {
                        left: dl.outer.left + self.anno_pill_x.x,
                        top: first_r.top,
                        right: dl.outer.left + self.anno_pill_x.x + (first_r.right - first_r.left),
                        bottom: first_r.bottom,
                    };
                    if let Some(fb) = make_brush(rt, acc.0, acc.1, acc.2, 0.24 * da) {
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: pr, radiusX: btn_r, radiusY: btn_r }, &fb);
                    }
                    if let Some(ring) = make_brush(rt, acc.0, acc.1, acc.2, 0.36 * da) {
                        rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: pr, radiusX: btn_r, radiusY: btn_r }, &ring, 1.0 * k, None);
                    }
                }
            }

            for &(r, hit) in &dl.items {
                let hovered = self.hover_dock == Some(hit);
                let cx = (r.left + r.right) * 0.5;
                let cy = (r.top + r.bottom) * 0.5;

                match hit {
                    DockHit::Tool(tool) => {
                        let active = self.anno_tool == tool;
                        if !active && hovered {
                            if let Some(hb) = make_brush(rt, 1.0, 1.0, 1.0, 0.09 * da) {
                                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: btn_r, radiusY: btn_r }, &hb);
                            }
                        }
                        let ic = if active { (acc.0, acc.1, acc.2, da) } else { (0.86, 0.86, 0.90, 0.92 * da) };
                        draw_anno_tool_icon(rt, tool, cx, cy, k, ic, ss);
                    }
                    DockHit::Undo => {
                        let enabled = self.doc.can_undo();
                        if enabled && hovered {
                            if let Some(hb) = make_brush(rt, 1.0, 1.0, 1.0, 0.09 * da) {
                                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: btn_r, radiusY: btn_r }, &hb);
                            }
                        }
                        let a = if enabled { 0.90 * da } else { 0.30 * da };
                        draw_undo_redo_icon(rt, cx, cy, k, false, (0.88, 0.88, 0.92, a), ss);
                    }
                    DockHit::Redo => {
                        let enabled = self.doc.can_redo();
                        if enabled && hovered {
                            if let Some(hb) = make_brush(rt, 1.0, 1.0, 1.0, 0.09 * da) {
                                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: btn_r, radiusY: btn_r }, &hb);
                            }
                        }
                        let a = if enabled { 0.90 * da } else { 0.30 * da };
                        draw_undo_redo_icon(rt, cx, cy, k, true, (0.88, 0.88, 0.92, a), ss);
                    }
                    DockHit::Action(ShotAction::Copy) => {
                        let boost = if hovered { 1.0 } else { 0.92 };
                        if let Some(fb) = make_brush(rt, acc.0, acc.1, acc.2, boost * da) {
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: btn_r, radiusY: btn_r }, &fb);
                        }
                        let fg = (ink_on_acc.0, ink_on_acc.1, ink_on_acc.2, ink_on_acc.3 * da);
                        draw_copy_icon(rt, r.left + 17.0 * k, cy, k, fg, ss);
                        if let Some(tb) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) {
                            let tr = D2D_RECT_F { left: r.left + 29.0 * k, top: r.top, right: r.right - 6.0 * k, bottom: r.bottom };
                            let wide: Vec<u16> = "Copy".encode_utf16().collect();
                            rt.DrawText(&wide, &self.label_fmt, &tr, &tb, Default::default(), Default::default());
                        }
                    }
                    DockHit::Action(ShotAction::Save) => {
                        let bg_col = if hovered { (0.19, 0.19, 0.21, 0.98 * da) } else { (0.137, 0.133, 0.149, 0.96 * da) };
                        if let Some(fb) = make_brush(rt, bg_col.0, bg_col.1, bg_col.2, bg_col.3) {
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: btn_r, radiusY: btn_r }, &fb);
                        }
                        let fg = (0.93, 0.93, 0.96, 0.95 * da);
                        draw_save_icon(rt, r.left + 17.0 * k, cy, k, fg, ss);
                        if let Some(tb) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) {
                            let tr = D2D_RECT_F { left: r.left + 29.0 * k, top: r.top, right: r.right - 6.0 * k, bottom: r.bottom };
                            let wide: Vec<u16> = "Save".encode_utf16().collect();
                            rt.DrawText(&wide, &self.label_fmt, &tr, &tb, Default::default(), Default::default());
                        }
                    }
                    DockHit::Action(ShotAction::Shelf) => {
                        let bg_col = if hovered { (0.19, 0.19, 0.21, 0.98 * da) } else { (0.137, 0.133, 0.149, 0.96 * da) };
                        if let Some(fb) = make_brush(rt, bg_col.0, bg_col.1, bg_col.2, bg_col.3) {
                            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: btn_r, radiusY: btn_r }, &fb);
                        }
                        let fg = (0.93, 0.93, 0.96, 0.95 * da);
                        draw_shelf_icon(rt, r.left + 17.0 * k, cy, k, fg, ss);
                        if let Some(tb) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) {
                            let tr = D2D_RECT_F { left: r.left + 29.0 * k, top: r.top, right: r.right - 6.0 * k, bottom: r.bottom };
                            let wide: Vec<u16> = "Shelf".encode_utf16().collect();
                            rt.DrawText(&wide, &self.label_fmt, &tr, &tb, Default::default(), Default::default());
                        }
                    }
                    DockHit::Close => {
                        if hovered {
                            if let Some(hb) = make_brush(rt, 1.0, 1.0, 1.0, 0.10 * da) {
                                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: btn_r, radiusY: btn_r }, &hb);
                            }
                        }
                        let ic = if hovered { (1.0, 1.0, 1.0, 0.98 * da) } else { (0.76, 0.76, 0.82, 0.86 * da) };
                        draw_close_icon(rt, cx, cy, k, ic, ss);
                    }
                    DockHit::Color(idx) => {
                        let active = self.anno_color_idx == idx;
                        let (cr, cg, cb, _) = argb_to_f32(COLOR_SWATCHES[idx]);
                        let dot_r = 8.0 * k;
                        if let Some(sb) = make_brush(rt, cr, cg, cb, da) {
                            rt.FillEllipse(&d2d_ellipse(cx, cy, dot_r, dot_r), &sb);
                        }
                        // Subtle edge on dark swatch so it reads cleanly on dark glass.
                        if idx == 5 {
                            if let Some(rim) = make_brush(rt, 1.0, 1.0, 1.0, 0.28 * da) {
                                rt.DrawEllipse(&d2d_ellipse(cx, cy, dot_r, dot_r), &rim, 1.0 * k, None);
                            }
                        }
                        if active {
                            if let Some(ring) = make_brush(rt, 1.0, 1.0, 1.0, 0.96 * da) {
                                rt.DrawEllipse(&d2d_ellipse(cx, cy, dot_r + 2.4 * k, dot_r + 2.4 * k), &ring, 1.9 * k, None);
                            }
                        } else if hovered {
                            if let Some(ring) = make_brush(rt, 1.0, 1.0, 1.0, 0.42 * da) {
                                rt.DrawEllipse(&d2d_ellipse(cx, cy, dot_r + 2.0 * k, dot_r + 2.0 * k), &ring, 1.3 * k, None);
                            }
                        }
                    }
                    DockHit::Size(idx) => {
                        let active = self.anno_size_idx == idx;
                        let sr = 7.0 * k;
                        if active {
                            if let Some(fb) = make_brush(rt, acc.0, acc.1, acc.2, 0.26 * da) {
                                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: sr, radiusY: sr }, &fb);
                            }
                        } else if hovered {
                            if let Some(hb) = make_brush(rt, 1.0, 1.0, 1.0, 0.09 * da) {
                                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: sr, radiusY: sr }, &hb);
                            }
                        }
                        let dot_r = SIZE_PRESETS[idx].1 * k;
                        let dc = if active { (acc.0, acc.1, acc.2, da) } else { (0.78, 0.78, 0.84, 0.90 * da) };
                        if let Some(db) = make_brush(rt, dc.0, dc.1, dc.2, dc.3) {
                            rt.FillEllipse(&d2d_ellipse(cx, cy, dot_r, dot_r), &db);
                        }
                    }
                }
            }

            // Active tool name cleanly rendered in subtle dim text beside the size dots (never clips!)
            if let Some(tb) = make_brush(rt, 0.68, 0.68, 0.74, 0.88 * da) {
                let wide: Vec<u16> = tool_name(self.anno_tool).encode_utf16().collect();
                rt.DrawText(&wide, &self.left_small_fmt, &dl.tool_label_rect, &tb, Default::default(), Default::default());
            }
        }
    }

    unsafe fn draw_live_annotation(
        &self,
        rt: &ID2D1HwndRenderTarget,
        item: &Annotation,
        sel: (f32, f32, f32, f32),
        ss: Option<&ID2D1StrokeStyle>,
    ) {
        let (sl, st, sr, sb) = sel;
        let sw = (sr - sl).max(1.0);
        let sh = (sb - st).max(1.0);
        let scale = (sw.max(sh) / 900.0).clamp(0.6, 3.0);
        let (cr, cg, cb, ca) = argb_to_f32(item.color);
        let thick = (item.thickness.max(1.0) * scale).max(1.2);
        let map = |(nx, ny): (f32, f32)| (sl + nx * sw, st + ny * sh);

        unsafe {
            match &item.kind {
                AnnotationKind::Pen(pts) => {
                    let Some(b) = make_brush(rt, cr, cg, cb, ca) else { return };
                    if pts.len() == 1 {
                        let p = map(pts[0]);
                        rt.FillEllipse(&d2d_ellipse(p.0, p.1, thick * 0.5, thick * 0.5), &b);
                    } else {
                        for seg in pts.windows(2) {
                            d2d_line(rt, map(seg[0]), map(seg[1]), &b, thick, ss);
                        }
                    }
                }
                AnnotationKind::Highlighter(pts) => {
                    let ha = (ca * 0.36).clamp(0.15, 0.55);
                    let hthick = (thick * 4.4).max(8.0);
                    let Some(b) = make_brush(rt, cr, cg, cb, ha) else { return };
                    if pts.len() == 1 {
                        let p = map(pts[0]);
                        rt.FillEllipse(&d2d_ellipse(p.0, p.1, hthick * 0.5, hthick * 0.5), &b);
                    } else {
                        for seg in pts.windows(2) {
                            d2d_line(rt, map(seg[0]), map(seg[1]), &b, hthick, ss);
                        }
                    }
                }
                AnnotationKind::Arrow { from, to } => {
                    let Some(b) = make_brush(rt, cr, cg, cb, ca) else { return };
                    let (x0, y0) = map(*from);
                    let (x1, y1) = map(*to);
                    let dx = x1 - x0;
                    let dy = y1 - y0;
                    let len = (dx * dx + dy * dy).sqrt().max(1.0);
                    let (ux, uy) = (dx / len, dy / len);
                    let head_len = (thick * 4.5).clamp(10.0, len * 0.45);
                    let head_w = head_len * 0.58;
                    let shaft_end = (x1 - ux * head_len * 0.55, y1 - uy * head_len * 0.55);
                    d2d_line(rt, (x0, y0), shaft_end, &b, thick, ss);
                    let base = (x1 - ux * head_len, y1 - uy * head_len);
                    let perp = (-uy * head_w, ux * head_w);
                    let p1 = (base.0 + perp.0, base.1 + perp.1);
                    let p2 = (base.0 - perp.0, base.1 - perp.1);
                    d2d_line(rt, (x1, y1), p1, &b, thick * 1.15, ss);
                    d2d_line(rt, (x1, y1), p2, &b, thick * 1.15, ss);
                    d2d_line(rt, p1, p2, &b, thick * 0.9, ss);
                }
                AnnotationKind::Rect { a, b: pt_b } => {
                    let Some(br) = make_brush(rt, cr, cg, cb, ca) else { return };
                    let (ax, ay) = map(*a);
                    let (bx, by) = map(*pt_b);
                    rt.DrawRectangle(
                        &D2D_RECT_F {
                            left: ax.min(bx),
                            top: ay.min(by),
                            right: ax.max(bx),
                            bottom: ay.max(by),
                        },
                        &br,
                        thick,
                        ss,
                    );
                }
                AnnotationKind::Blur { a, b: pt_b } => {
                    // Live mosaic blur sampled directly from `self.frozen` (zero bitmap reallocations!).
                    let (ax, ay) = map(*a);
                    let (bx, by) = map(*pt_b);
                    let lx = ax.min(bx).round().clamp(0.0, self.mon_w) as usize;
                    let rx = ax.max(bx).round().clamp(0.0, self.mon_w) as usize;
                    let ty = ay.min(by).round().clamp(0.0, self.mon_h) as usize;
                    let by_u = ay.max(by).round().clamp(0.0, self.mon_h) as usize;
                    if rx <= lx || by_u <= ty {
                        return;
                    }
                    let cell = ((sw.max(sh) * 0.015).round() as usize).clamp(8, 26);
                    let fw = self.frozen.w as usize;
                    let fh = self.frozen.h as usize;
                    let mut y = ty;
                    while y < by_u {
                        let ye = (y + cell).min(by_u);
                        let sy = ((y + ye) / 2).min(fh.saturating_sub(1));
                        let mut x = lx;
                        while x < rx {
                            let xe = (x + cell).min(rx);
                            let sx = ((x + xe) / 2).min(fw.saturating_sub(1));
                            let off = (sy * fw + sx) * 4;
                            if off + 3 < self.frozen.bgra.len() {
                                let pb = self.frozen.bgra[off] as f32 / 255.0;
                                let pg = self.frozen.bgra[off + 1] as f32 / 255.0;
                                let pr = self.frozen.bgra[off + 2] as f32 / 255.0;
                                if let Some(mb) = make_brush(rt, pr, pg, pb, 1.0) {
                                    rt.FillRectangle(
                                        &D2D_RECT_F {
                                            left: x as f32,
                                            top: y as f32,
                                            right: xe as f32,
                                            bottom: ye as f32,
                                        },
                                        &mb,
                                    );
                                }
                            }
                            x = xe;
                        }
                        y = ye;
                    }
                }
                AnnotationKind::Text { at, text } => {
                    let (tx, ty) = map(*at);
                    let fsz = (thick * 6.0).clamp(14.0, 56.0);
                    if let Ok(tf) = self.dwrite.CreateTextFormat(
                        w!("Segoe UI Variable Display"),
                        None,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        fsz,
                        w!("en-US"),
                    ) {
                        let _ = tf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                        let wide: Vec<u16> = text.encode_utf16().collect();
                        let sr_box = D2D_RECT_F { left: tx + 1.5, top: ty + 1.5, right: sr - 4.0, bottom: sb - 4.0 };
                        let tr_box = D2D_RECT_F { left: tx, top: ty, right: sr - 4.0, bottom: sb - 4.0 };
                        if let Some(shb) = make_brush(rt, 0.0, 0.0, 0.0, 0.55 * ca) {
                            rt.DrawText(&wide, &tf, &sr_box, &shb, Default::default(), Default::default());
                        }
                        if let Some(fb) = make_brush(rt, cr, cg, cb, ca) {
                            rt.DrawText(&wide, &tf, &tr_box, &fb, Default::default(), Default::default());
                        }
                    }
                }
            }
        }
    }

    unsafe fn draw_live_text_input(
        &self,
        rt: &ID2D1HwndRenderTarget,
        at: (f32, f32),
        txt: &str,
        sel: (f32, f32, f32, f32),
        now: Instant,
    ) {
        let (sl, st, sr, sb) = sel;
        let sw = (sr - sl).max(1.0);
        let sh = (sb - st).max(1.0);
        let scale = (sw.max(sh) / 900.0).clamp(0.6, 3.0);
        let thick = (SIZE_PRESETS[self.anno_size_idx].0 * scale).max(1.2);
        let fsz = (thick * 6.0).clamp(14.0, 56.0);
        let (cr, cg, cb, ca) = argb_to_f32(COLOR_SWATCHES[self.anno_color_idx]);
        let tx = sl + at.0 * sw;
        let ty = st + at.1 * sh;
        let blink = (now.duration_since(self.created_at).as_millis() / 500).is_multiple_of(2);
        let display = if blink { format!("{txt}|") } else { txt.to_string() };
        unsafe {
            if let Ok(tf) = self.dwrite.CreateTextFormat(
                w!("Segoe UI Variable Display"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                fsz,
                w!("en-US"),
            ) {
                let _ = tf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let wide: Vec<u16> = display.encode_utf16().collect();
                let r_box = D2D_RECT_F { left: tx, top: ty, right: sr - 4.0, bottom: sb - 4.0 };
                let s_box = D2D_RECT_F { left: tx + 1.5, top: ty + 1.5, right: sr - 4.0, bottom: sb - 4.0 };
                if let Some(shb) = make_brush(rt, 0.0, 0.0, 0.0, 0.6) {
                    rt.DrawText(&wide, &tf, &s_box, &shb, Default::default(), Default::default());
                }
                if let Some(fb) = make_brush(rt, cr, cg, cb, ca) {
                    rt.DrawText(&wide, &tf, &r_box, &fb, Default::default(), Default::default());
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Direct2D Vector Icons & Shadows
// ---------------------------------------------------------------------------

unsafe fn draw_ambient_shadow(
    rt: &ID2D1HwndRenderTarget,
    r: D2D_RECT_F,
    radius: f32,
    k: f32,
    alpha_scale: f32,
) {
    let layers = [
        (9.0 * k, 6.0 * k, 0.11 * alpha_scale),
        (5.0 * k, 3.5 * k, 0.17 * alpha_scale),
        (1.8 * k, 1.5 * k, 0.24 * alpha_scale),
    ];
    for (spread, dy, a) in layers {
        if let Some(sb) = make_brush(rt, 0.0, 0.0, 0.0, a) {
            let sr = D2D_RECT_F {
                left: r.left - spread,
                top: r.top - spread * 0.4 + dy,
                right: r.right + spread,
                bottom: r.bottom + spread + dy,
            };
            let srad = radius + spread * 0.65;
            unsafe {
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: sr, radiusX: srad, radiusY: srad }, &sb);
            }
        }
    }
}

unsafe fn draw_shot_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let hw = 6.6 * k;
    let hh = 4.6 * k;
    let sw = 1.6 * k;
    let body = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: cx - hw, top: cy - hh + 0.9 * k, right: cx + hw, bottom: cy + hh + 0.9 * k },
        radiusX: 2.2 * k,
        radiusY: 2.2 * k,
    };
    unsafe {
        rt.DrawRoundedRectangle(&body, &b, sw, ss);
        // Camera top viewfinder hump
        d2d_line(rt, (cx - 2.6 * k, cy - hh + 0.9 * k), (cx - 1.6 * k, cy - hh - 1.1 * k), &b, sw, ss);
        d2d_line(rt, (cx - 1.6 * k, cy - hh - 1.1 * k), (cx + 1.6 * k, cy - hh - 1.1 * k), &b, sw, ss);
        d2d_line(rt, (cx + 1.6 * k, cy - hh - 1.1 * k), (cx + 2.6 * k, cy - hh + 0.9 * k), &b, sw, ss);
        // Lens circle
        rt.DrawEllipse(&d2d_ellipse(cx, cy + 0.9 * k, 2.3 * k, 2.3 * k), &b, 1.5 * k, ss);
    }
}

unsafe fn draw_region_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let r = 6.2 * k;
    let arm = 3.8 * k;
    let sw = 1.65 * k;
    let (l, t, ri, bo) = (cx - r, cy - r, cx + r, cy + r);
    unsafe {
        d2d_line(rt, (l, t + arm), (l, t), &b, sw, ss);
        d2d_line(rt, (l, t), (l + arm, t), &b, sw, ss);
        d2d_line(rt, (ri - arm, t), (ri, t), &b, sw, ss);
        d2d_line(rt, (ri, t), (ri, t + arm), &b, sw, ss);
        d2d_line(rt, (l, bo - arm), (l, bo), &b, sw, ss);
        d2d_line(rt, (l, bo), (l + arm, bo), &b, sw, ss);
        d2d_line(rt, (ri - arm, bo), (ri, bo), &b, sw, ss);
        d2d_line(rt, (ri, bo), (ri, bo - arm), &b, sw, ss);
    }
}

unsafe fn draw_window_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let hw = 6.8 * k;
    let hh = 5.6 * k;
    let sw = 1.6 * k;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: cx - hw, top: cy - hh, right: cx + hw, bottom: cy + hh },
        radiusX: 2.3 * k,
        radiusY: 2.3 * k,
    };
    unsafe {
        rt.DrawRoundedRectangle(&rr, &b, sw, ss);
        let bar_y = cy - hh + 3.6 * k;
        d2d_line(rt, (cx - hw + 0.9 * k, bar_y), (cx + hw - 0.9 * k, bar_y), &b, 1.25 * k, ss);
    }
}

unsafe fn draw_screen_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let hw = 7.2 * k;
    let top = cy - 5.9 * k;
    let bot = cy + 2.9 * k;
    let sw = 1.6 * k;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F { left: cx - hw, top, right: cx + hw, bottom: bot },
        radiusX: 2.0 * k,
        radiusY: 2.0 * k,
    };
    unsafe {
        rt.DrawRoundedRectangle(&rr, &b, sw, ss);
        d2d_line(rt, (cx, bot + 0.4 * k), (cx, cy + 5.8 * k), &b, sw, ss);
        d2d_line(rt, (cx - 3.8 * k, cy + 5.8 * k), (cx + 3.8 * k, cy + 5.8 * k), &b, sw, ss);
    }
}

unsafe fn draw_record_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    unsafe {
        rt.DrawEllipse(&d2d_ellipse(cx, cy, 6.0 * k, 6.0 * k), &b, 1.6 * k, ss);
        rt.FillEllipse(&d2d_ellipse(cx, cy, 2.9 * k, 2.9 * k), &b);
    }
}

unsafe fn draw_audio_sys_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    on: bool,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let sw = 1.6 * k;
    unsafe {
        // Crisp rounded speaker body
        d2d_line(rt, (cx - 6.2 * k, cy - 2.1 * k), (cx - 3.6 * k, cy - 2.1 * k), &b, sw, ss);
        d2d_line(rt, (cx - 3.6 * k, cy - 2.1 * k), (cx - 0.6 * k, cy - 4.8 * k), &b, sw, ss);
        d2d_line(rt, (cx - 0.6 * k, cy - 4.8 * k), (cx - 0.6 * k, cy + 4.8 * k), &b, sw, ss);
        d2d_line(rt, (cx - 0.6 * k, cy + 4.8 * k), (cx - 3.6 * k, cy + 2.1 * k), &b, sw, ss);
        d2d_line(rt, (cx - 3.6 * k, cy + 2.1 * k), (cx - 6.2 * k, cy + 2.1 * k), &b, sw, ss);
        d2d_line(rt, (cx - 6.2 * k, cy + 2.1 * k), (cx - 6.2 * k, cy - 2.1 * k), &b, sw, ss);
        if on {
            // Two clean acoustic waves
            d2d_line(rt, (cx + 2.2 * k, cy - 2.6 * k), (cx + 3.2 * k, cy), &b, sw, ss);
            d2d_line(rt, (cx + 3.2 * k, cy), (cx + 2.2 * k, cy + 2.6 * k), &b, sw, ss);
            d2d_line(rt, (cx + 4.6 * k, cy - 4.5 * k), (cx + 6.2 * k, cy), &b, sw, ss);
            d2d_line(rt, (cx + 6.2 * k, cy), (cx + 4.6 * k, cy + 4.5 * k), &b, sw, ss);
        } else {
            // Muted X
            d2d_line(rt, (cx + 2.1 * k, cy - 2.2 * k), (cx + 6.1 * k, cy + 2.2 * k), &b, sw, ss);
            d2d_line(rt, (cx + 6.1 * k, cy - 2.2 * k), (cx + 2.1 * k, cy + 2.2 * k), &b, sw, ss);
        }
    }
}

unsafe fn draw_audio_mic_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    on: bool,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let sw = 1.6 * k;
    let cap = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: cx - 2.4 * k,
            top: cy - 6.0 * k,
            right: cx + 2.4 * k,
            bottom: cy + 0.8 * k,
        },
        radiusX: 2.4 * k,
        radiusY: 2.4 * k,
    };
    unsafe {
        rt.DrawRoundedRectangle(&cap, &b, sw, ss);
        // Cradle U-curve + stand
        d2d_line(rt, (cx - 4.8 * k, cy - 0.6 * k), (cx - 4.2 * k, cy + 2.4 * k), &b, sw, ss);
        d2d_line(rt, (cx - 4.2 * k, cy + 2.4 * k), (cx, cy + 3.8 * k), &b, sw, ss);
        d2d_line(rt, (cx, cy + 3.8 * k), (cx + 4.2 * k, cy + 2.4 * k), &b, sw, ss);
        d2d_line(rt, (cx + 4.2 * k, cy + 2.4 * k), (cx + 4.8 * k, cy - 0.6 * k), &b, sw, ss);
        d2d_line(rt, (cx, cy + 3.8 * k), (cx, cy + 6.2 * k), &b, sw, ss);
        d2d_line(rt, (cx - 2.6 * k, cy + 6.2 * k), (cx + 2.6 * k, cy + 6.2 * k), &b, sw, ss);
        if !on {
            d2d_line(rt, (cx - 5.6 * k, cy - 5.6 * k), (cx + 5.6 * k, cy + 5.6 * k), &b, 1.75 * k, ss);
        }
    }
}

unsafe fn draw_start_dot_icon(rt: &ID2D1HwndRenderTarget, cx: f32, cy: f32, k: f32, alpha: f32) {
    if let Some(b) = make_brush(rt, 1.0, 1.0, 1.0, alpha) {
        unsafe {
            rt.FillEllipse(&d2d_ellipse(cx, cy, 3.6 * k, 3.6 * k), &b);
        }
    }
}

unsafe fn draw_close_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let r = 4.8 * k;
    let sw = 1.75 * k;
    unsafe {
        d2d_line(rt, (cx - r, cy - r), (cx + r, cy + r), &b, sw, ss);
        d2d_line(rt, (cx + r, cy - r), (cx - r, cy + r), &b, sw, ss);
    }
}

unsafe fn draw_anno_tool_icon(
    rt: &ID2D1HwndRenderTarget,
    tool: AnnotationTool,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let sw = 1.7 * k;
    unsafe {
        match tool {
            AnnotationTool::Arrow => {
                let r = 5.8 * k;
                d2d_line(rt, (cx - r, cy + r), (cx + r, cy - r), &b, sw, ss);
                d2d_line(rt, (cx + r, cy - r), (cx + r - 5.2 * k, cy - r), &b, sw, ss);
                d2d_line(rt, (cx + r, cy - r), (cx + r, cy - r + 5.2 * k), &b, sw, ss);
            }
            AnnotationTool::Rect => {
                let hw = 6.4 * k;
                let hh = 5.2 * k;
                rt.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F { left: cx - hw, top: cy - hh, right: cx + hw, bottom: cy + hh },
                        radiusX: 2.0 * k,
                        radiusY: 2.0 * k,
                    },
                    &b,
                    sw,
                    ss,
                );
            }
            AnnotationTool::Pen => {
                d2d_line(rt, (cx - 5.5 * k, cy + 5.5 * k), (cx + 4.5 * k, cy - 4.5 * k), &b, 2.2 * k, ss);
                d2d_line(rt, (cx - 6.4 * k, cy + 6.4 * k), (cx - 4.2 * k, cy + 4.2 * k), &b, 1.4 * k, ss);
                d2d_line(rt, (cx + 3.2 * k, cy - 5.8 * k), (cx + 5.8 * k, cy - 3.2 * k), &b, 2.0 * k, ss);
            }
            AnnotationTool::Text => {
                d2d_line(rt, (cx - 5.6 * k, cy - 5.4 * k), (cx + 5.6 * k, cy - 5.4 * k), &b, 1.9 * k, ss);
                d2d_line(rt, (cx, cy - 5.4 * k), (cx, cy + 6.0 * k), &b, 1.9 * k, ss);
                d2d_line(rt, (cx - 2.6 * k, cy + 6.0 * k), (cx + 2.6 * k, cy + 6.0 * k), &b, 1.6 * k, ss);
            }
            AnnotationTool::Highlighter => {
                d2d_line(rt, (cx - 4.2 * k, cy + 2.4 * k), (cx + 4.2 * k, cy - 6.0 * k), &b, 3.0 * k, ss);
                d2d_line(rt, (cx - 6.2 * k, cy + 6.2 * k), (cx + 5.4 * k, cy + 6.2 * k), &b, 2.1 * k, ss);
            }
            AnnotationTool::Blur => {
                let step = 4.4 * k;
                let hs = 1.45 * k;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let px = cx + dx as f32 * step;
                        let py = cy + dy as f32 * step;
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: D2D_RECT_F { left: px - hs, top: py - hs, right: px + hs, bottom: py + hs },
                                radiusX: 0.7 * k,
                                radiusY: 0.7 * k,
                            },
                            &b,
                        );
                    }
                }
            }
            AnnotationTool::Crop => {
                draw_region_icon(rt, cx, cy, k, fg, ss);
            }
        }
    }
}

unsafe fn draw_undo_redo_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    redo: bool,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let sw = 1.65 * k;
    let dir = if redo { 1.0 } else { -1.0 };
    let tip = (cx + dir * 5.2 * k, cy - 2.4 * k);
    let mid_top = (cx - dir * 1.5 * k, cy - 2.4 * k);
    let turn = (cx - dir * 5.0 * k, cy + 0.8 * k);
    let tail = (cx - dir * 1.0 * k, cy + 4.4 * k);
    unsafe {
        d2d_line(rt, tip, mid_top, &b, sw, ss);
        d2d_line(rt, mid_top, turn, &b, sw, ss);
        d2d_line(rt, turn, tail, &b, sw, ss);
        d2d_line(rt, tip, (tip.0 - dir * 3.2 * k, tip.1 - 3.0 * k), &b, sw, ss);
        d2d_line(rt, tip, (tip.0 - dir * 3.2 * k, tip.1 + 3.0 * k), &b, sw, ss);
    }
}

unsafe fn draw_copy_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let sw = 1.55 * k;
    let front = D2D_RECT_F { left: cx - 2.2 * k, top: cy - 2.4 * k, right: cx + 5.6 * k, bottom: cy + 5.8 * k };
    unsafe {
        rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT { rect: front, radiusX: 1.6 * k, radiusY: 1.6 * k },
            &b,
            sw,
            ss,
        );
        d2d_line(rt, (cx - 5.2 * k, cy + 2.6 * k), (cx - 5.2 * k, cy - 5.4 * k), &b, sw, ss);
        d2d_line(rt, (cx - 5.2 * k, cy - 5.4 * k), (cx + 2.4 * k, cy - 5.4 * k), &b, sw, ss);
    }
}

unsafe fn draw_save_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let sw = 1.55 * k;
    unsafe {
        d2d_line(rt, (cx, cy - 5.6 * k), (cx, cy + 2.2 * k), &b, sw, ss);
        d2d_line(rt, (cx - 3.2 * k, cy - 0.8 * k), (cx, cy + 2.4 * k), &b, sw, ss);
        d2d_line(rt, (cx + 3.2 * k, cy - 0.8 * k), (cx, cy + 2.4 * k), &b, sw, ss);
        d2d_line(rt, (cx - 5.4 * k, cy + 2.8 * k), (cx - 5.4 * k, cy + 5.6 * k), &b, sw, ss);
        d2d_line(rt, (cx - 5.4 * k, cy + 5.6 * k), (cx + 5.4 * k, cy + 5.6 * k), &b, sw, ss);
        d2d_line(rt, (cx + 5.4 * k, cy + 5.6 * k), (cx + 5.4 * k, cy + 2.8 * k), &b, sw, ss);
    }
}

unsafe fn draw_shelf_icon(
    rt: &ID2D1HwndRenderTarget,
    cx: f32,
    cy: f32,
    k: f32,
    fg: (f32, f32, f32, f32),
    ss: Option<&ID2D1StrokeStyle>,
) {
    let Some(b) = make_brush(rt, fg.0, fg.1, fg.2, fg.3) else { return };
    let sw = 1.55 * k;
    let hw = 5.6 * k;
    let hh = 5.0 * k;
    unsafe {
        rt.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F { left: cx - hw, top: cy - hh, right: cx + hw, bottom: cy + hh },
                radiusX: 2.0 * k,
                radiusY: 2.0 * k,
            },
            &b,
            sw,
            ss,
        );
        d2d_line(rt, (cx - hw + 0.8 * k, cy + 0.8 * k), (cx - 2.0 * k, cy + 0.8 * k), &b, sw, ss);
        d2d_line(rt, (cx + 2.0 * k, cy + 0.8 * k), (cx + hw - 0.8 * k, cy + 0.8 * k), &b, sw, ss);
        d2d_line(rt, (cx - 2.0 * k, cy + 0.8 * k), (cx, cy + 2.6 * k), &b, sw, ss);
        d2d_line(rt, (cx, cy + 2.6 * k), (cx + 2.0 * k, cy + 0.8 * k), &b, sw, ss);
    }
}

fn make_brush(rt: &ID2D1HwndRenderTarget, r: f32, g: f32, b: f32, a: f32) -> Option<ID2D1SolidColorBrush> {
    unsafe { rt.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None).ok() }
}

// ---------------------------------------------------------------------------
// Win32 Overlay Window Loop & Input Handling
// ---------------------------------------------------------------------------

thread_local! {
    static OVERLAY: RefCell<Option<Box<OverlayState>>> = const { RefCell::new(None) };
}

fn collect_monitor_windows(mon_rect: (i32, i32, i32, i32)) -> Vec<(isize, (f32, f32, f32, f32))> {
    struct Ctx {
        mon: (i32, i32, i32, i32),
        self_pid: u32,
        out: Vec<(isize, (f32, f32, f32, f32))>,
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
            let ctx = &mut *(lparam.0 as *mut Ctx);
            let mut pid = 0u32;
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == ctx.self_pid {
                return true.into();
            }
            let mut cls_buf = [0u16; 64];
            let cls_len = GetClassNameW(hwnd, &mut cls_buf) as usize;
            if cls_len > 0 {
                let cls = String::from_utf16_lossy(&cls_buf[..cls_len]);
                if matches!(
                    cls.as_str(),
                    "Progman"
                        | "WorkerW"
                        | "Shell_TrayWnd"
                        | "Shell_SecondaryTrayWnd"
                        | "DV2ControlHost"
                        | "TopLevelWindowForOverflowXamlIsland"
                ) {
                    return true.into();
                }
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            if cloaked != 0 {
                return true.into();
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
                return true.into();
            }
            let (ml, mt, mr, mb) = ctx.mon;
            let l = rc.left.max(ml) - ml;
            let t = rc.top.max(mt) - mt;
            let r = rc.right.min(mr) - ml;
            let b = rc.bottom.min(mb) - mt;
            if r - l >= 48 && b - t >= 48 {
                ctx.out.push((hwnd.0 as isize, (l as f32, t as f32, r as f32, b as f32)));
            }
            true.into()
        }
    }
    let self_pid = unsafe { GetCurrentProcessId() };
    let mut ctx = Ctx { mon: mon_rect, self_pid, out: Vec::with_capacity(32) };
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.out
}

fn ctrl_down() -> bool {
    unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 }
}

fn shift_down() -> bool {
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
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
        WM_APP_CLOSE_CAPTURE => {
            OVERLAY.with_borrow_mut(|o| {
                if let Some(st) = o.as_mut() {
                    st.begin_close();
                }
            });
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            let cur = OVERLAY.with_borrow(|o| {
                let Some(st) = o.as_ref() else { return IDC_CROSS };
                match st.stage {
                    Stage::Selecting => {
                        if st.hover_btn.is_some() {
                            IDC_HAND
                        } else if st.in_top_bar(st.cursor.0, st.cursor.1) {
                            IDC_ARROW
                        } else if st.target == CaptureTarget::Window && !st.dragging {
                            IDC_HAND
                        } else {
                            IDC_CROSS
                        }
                    }
                    Stage::Annotating => {
                        if st.hover_dock.is_some() {
                            IDC_HAND
                        } else if st.in_dock(st.cursor.0, st.cursor.1) {
                            IDC_ARROW
                        } else if let Some(edge) = st.resizing_edge.or_else(|| st.hit_resize_edge(st.cursor.0, st.cursor.1)) {
                            match edge {
                                ResizeEdge::TopLeft | ResizeEdge::BottomRight => IDC_SIZENWSE,
                                ResizeEdge::TopRight | ResizeEdge::BottomLeft => IDC_SIZENESW,
                                ResizeEdge::Left | ResizeEdge::Right => IDC_SIZEWE,
                                ResizeEdge::Top | ResizeEdge::Bottom => IDC_SIZENS,
                            }
                        } else if st.in_anno_sel(st.cursor.0, st.cursor.1) {
                            if st.anno_tool == AnnotationTool::Text { IDC_IBEAM } else { IDC_CROSS }
                        } else {
                            IDC_ARROW
                        }
                    }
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
                let Some(st) = o.as_mut() else { return };
                st.cursor = (x, y);
                match st.stage {
                    Stage::Selecting => {
                        st.hover_btn = st.hit_top_bar(x, y).map(|(i, _)| i);
                        if st.press_down {
                            let cx = x.clamp(0.0, st.mon_w);
                            let cy = y.clamp(0.0, st.mon_h);
                            st.drag_cur = (cx, cy);
                            if !st.drag_moved && (cx - st.drag_start.0).hypot(cy - st.drag_start.1) >= 7.0 {
                                st.drag_moved = true;
                                st.dragging = true;
                                st.sel_window_hwnd = None;
                            }
                        }
                    }
                    Stage::Annotating => {
                        st.hover_dock = st.hit_dock(x, y);
                        if let Some(edge) = st.resizing_edge {
                            let dx = x - st.resize_anchor.0;
                            let dy = y - st.resize_anchor.1;
                            let (mut l, mut t, mut r, mut b) = st.resize_orig;
                            let min_s = 24.0;
                            match edge {
                                ResizeEdge::TopLeft => {
                                    l = (l + dx).clamp(0.0, r - min_s);
                                    t = (t + dy).clamp(0.0, b - min_s);
                                }
                                ResizeEdge::Top => {
                                    t = (t + dy).clamp(0.0, b - min_s);
                                }
                                ResizeEdge::TopRight => {
                                    r = (r + dx).clamp(l + min_s, st.mon_w);
                                    t = (t + dy).clamp(0.0, b - min_s);
                                }
                                ResizeEdge::Right => {
                                    r = (r + dx).clamp(l + min_s, st.mon_w);
                                }
                                ResizeEdge::BottomRight => {
                                    r = (r + dx).clamp(l + min_s, st.mon_w);
                                    b = (b + dy).clamp(t + min_s, st.mon_h);
                                }
                                ResizeEdge::Bottom => {
                                    b = (b + dy).clamp(t + min_s, st.mon_h);
                                }
                                ResizeEdge::BottomLeft => {
                                    l = (l + dx).clamp(0.0, r - min_s);
                                    b = (b + dy).clamp(t + min_s, st.mon_h);
                                }
                                ResizeEdge::Left => {
                                    l = (l + dx).clamp(0.0, r - min_s);
                                }
                            }
                            st.anno_sel = (l, t, r, b);
                        } else if st.drawing_anno {
                            let np = st.to_norm(x, y);
                            if let Some(ref mut a) = st.active_anno {
                                match &mut a.kind {
                                    AnnotationKind::Pen(pts) | AnnotationKind::Highlighter(pts) => {
                                        if pts.last().is_none_or(|&(px, py)| (px - np.0).hypot(py - np.1) > 0.002) {
                                            pts.push(np);
                                        }
                                    }
                                    AnnotationKind::Arrow { to, .. } => *to = np,
                                    AnnotationKind::Rect { b, .. } => *b = np,
                                    AnnotationKind::Blur { b, .. } => *b = np,
                                    AnnotationKind::Text { .. } => {}
                                }
                            }
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_xy(lparam);
            OVERLAY.with_borrow_mut(|o| {
                let Some(st) = o.as_mut() else { return };
                if st.closing_at.is_some() {
                    return;
                }
                st.cursor = (x, y);
                match st.stage {
                    Stage::Selecting => {
                        if let Some((_, kind)) = st.hit_top_bar(x, y) {
                            match kind {
                                TopBtnKind::Action(act) => {
                                    st.action = act;
                                    st.press_down = false;
                                    st.dragging = false;
                                    st.drag_moved = false;
                                }
                                TopBtnKind::Target(tgt) => {
                                    st.target = tgt;
                                    st.press_down = false;
                                    st.dragging = false;
                                    st.drag_moved = false;
                                    st.sel_target = None;
                                    st.sel_window_hwnd = None;
                                    st.sel_init = false;
                                }
                                TopBtnKind::ToggleSysAudio => {
                                    st.rec_audio_system ^= true;
                                }
                                TopBtnKind::ToggleMicAudio => {
                                    st.rec_audio_mic ^= true;
                                }
                                TopBtnKind::StartRec => {
                                    match st.target {
                                        CaptureTarget::Full => st.start_recording(None, None),
                                        CaptureTarget::Window => {
                                            let reg = st.sel_target;
                                            let wh = st.sel_window_hwnd;
                                            st.start_recording(reg, wh);
                                        }
                                        CaptureTarget::Region => {
                                            let reg = st.sel_target;
                                            st.start_recording(reg, None);
                                        }
                                    }
                                }
                                TopBtnKind::Close => st.begin_close(),
                            }
                            return;
                        }
                        if st.in_top_bar(x, y) {
                            return;
                        }
                        // Always-Drag: pressing outside the top bar tracks both clicks (for Window/Full)
                        // AND drags (for freehand Region in ANY mode)!
                        st.press_down = true;
                        st.drag_moved = false;
                        st.dragging = st.target == CaptureTarget::Region;
                        st.drag_start = (x.clamp(0.0, st.mon_w), y.clamp(0.0, st.mon_h));
                        st.drag_cur = st.drag_start;
                        unsafe { SetCapture(hwnd); }
                    }
                    Stage::Annotating => {
                        if let Some(hit) = st.hit_dock(x, y) {
                            match hit {
                                DockHit::Tool(t) => {
                                    st.commit_text_if_any();
                                    st.anno_tool = t;
                                }
                                DockHit::Undo => {
                                    st.commit_text_if_any();
                                    st.doc.undo();
                                }
                                DockHit::Redo => {
                                    st.commit_text_if_any();
                                    st.doc.redo();
                                }
                                DockHit::Action(act) => st.complete_annotating(act),
                                DockHit::Close => st.begin_close(),
                                DockHit::Color(idx) => st.anno_color_idx = idx,
                                DockHit::Size(idx) => st.anno_size_idx = idx,
                            }
                            return;
                        }
                        if st.in_dock(x, y) {
                            return;
                        }
                        // Check crop/selection resize handles first
                        if let Some(edge) = st.hit_resize_edge(x, y) {
                            st.commit_text_if_any();
                            st.resizing_edge = Some(edge);
                            st.resize_anchor = (x, y);
                            st.resize_orig = st.anno_sel;
                            unsafe { SetCapture(hwnd); }
                            return;
                        }
                        if !st.in_anno_sel(x, y) {
                            st.commit_text_if_any();
                            return;
                        }
                        let np = st.to_norm(x, y);
                        if st.anno_tool == AnnotationTool::Text {
                            st.commit_text_if_any();
                            st.text_edit = Some((np, String::new()));
                            return;
                        }
                        st.commit_text_if_any();
                        let color = COLOR_SWATCHES[st.anno_color_idx];
                        let thickness = SIZE_PRESETS[st.anno_size_idx].0;
                        let kind = match st.anno_tool {
                            AnnotationTool::Pen => AnnotationKind::Pen(vec![np]),
                            AnnotationTool::Highlighter => AnnotationKind::Highlighter(vec![np]),
                            AnnotationTool::Arrow => AnnotationKind::Arrow { from: np, to: np },
                            AnnotationTool::Rect => AnnotationKind::Rect { a: np, b: np },
                            AnnotationTool::Blur => AnnotationKind::Blur { a: np, b: np },
                            AnnotationTool::Text | AnnotationTool::Crop => return,
                        };
                        st.active_anno = Some(Annotation { kind, color, thickness });
                        st.drawing_anno = true;
                        unsafe { SetCapture(hwnd); }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_xy(lparam);
            OVERLAY.with_borrow_mut(|o| {
                let Some(st) = o.as_mut() else { return };
                match st.stage {
                    Stage::Selecting => {
                        if !st.press_down {
                            return;
                        }
                        st.press_down = false;
                        let dragged = st.drag_moved;
                        st.drag_moved = false;
                        st.dragging = false;
                        unsafe { let _ = ReleaseCapture(); }

                        let cx = x.clamp(0.0, st.mon_w);
                        let cy = y.clamp(0.0, st.mon_h);
                        let l = st.drag_start.0.min(cx);
                        let t = st.drag_start.1.min(cy);
                        let r = st.drag_start.0.max(cx);
                        let b = st.drag_start.1.max(cy);

                        if dragged {
                            // Always-Drag: releasing a dragged box captures or records that exact region!
                            match st.action {
                                CaptureAction::Screenshot if (r - l) >= 8.0 && (b - t) >= 8.0 => {
                                    st.enter_annotating(l, t, r, b);
                                }
                                CaptureAction::Record if (r - l) >= 32.0 && (b - t) >= 32.0 => {
                                    st.start_recording(Some((l, t, r, b)), None);
                                }
                                _ => {}
                            }
                        } else {
                            // Click without drag: execute selected target mode (Window or Fullscreen)!
                            match (st.action, st.target) {
                                (CaptureAction::Screenshot, CaptureTarget::Full) => st.trigger_full_shot(),
                                (CaptureAction::Screenshot, CaptureTarget::Window) => {
                                    if let Some((_, (wl, wt, wr, wb))) = st.window_under(cx, cy) {
                                        st.enter_annotating(wl, wt, wr, wb);
                                    }
                                }
                                (CaptureAction::Record, CaptureTarget::Full) => {
                                    st.start_recording(None, None);
                                }
                                (CaptureAction::Record, CaptureTarget::Window) => {
                                    if let Some((wh, (wl, wt, wr, wb))) = st.window_under(cx, cy) {
                                        st.start_recording(Some((wl, wt, wr, wb)), Some(wh));
                                    }
                                }
                                (_, CaptureTarget::Region) => {}
                            }
                        }
                    }
                    Stage::Annotating => {
                        if st.resizing_edge.take().is_some() {
                            unsafe { let _ = ReleaseCapture(); }
                        }
                        if st.drawing_anno {
                            st.drawing_anno = false;
                            unsafe { let _ = ReleaseCapture(); }
                            if let Some(a) = st.active_anno.take() {
                                st.doc.push(a);
                            }
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_RBUTTONDOWN => {
            OVERLAY.with_borrow_mut(|o| {
                if let Some(st) = o.as_mut() {
                    if st.text_edit.is_some() {
                        st.text_edit = None;
                    } else {
                        st.begin_close();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_CHAR => {
            let ch_u32 = wparam.0 as u32;
            OVERLAY.with_borrow_mut(|o| {
                let Some(st) = o.as_mut() else { return };
                if st.stage != Stage::Annotating {
                    return;
                }
                if let Some((_, ref mut txt)) = st.text_edit {
                    if ch_u32 >= 0x20 && ch_u32 != 0x7F {
                        if let Some(c) = char::from_u32(ch_u32) {
                            if txt.len() < 160 {
                                txt.push(c);
                            }
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            OVERLAY.with_borrow_mut(|o| {
                let Some(st) = o.as_mut() else { return };
                // Pressing F11 or PrintScreen while the overlay is open ALWAYS smoothly closes it!
                if vk == VK_F11.0 || vk == VK_SNAPSHOT.0 {
                    st.begin_close();
                    return;
                }
                if st.stage == Stage::Annotating && st.text_edit.is_some() {
                    if vk == VK_ESCAPE.0 {
                        st.text_edit = None;
                    } else if vk == VK_RETURN.0 {
                        st.commit_text_if_any();
                    } else if vk == VK_BACK.0 {
                        if let Some((_, ref mut txt)) = st.text_edit {
                            txt.pop();
                        }
                    }
                    return;
                }
                if vk == VK_ESCAPE.0 {
                    st.begin_close();
                    return;
                }
                match st.stage {
                    Stage::Selecting => {
                        if vk == VK_RETURN.0 {
                            match (st.action, st.target) {
                                (CaptureAction::Screenshot, CaptureTarget::Full) => st.trigger_full_shot(),
                                (CaptureAction::Screenshot, CaptureTarget::Window) => {
                                    if let Some((_, (l, t, r, b))) = st.window_under(st.cursor.0, st.cursor.1) {
                                        st.enter_annotating(l, t, r, b);
                                    }
                                }
                                (CaptureAction::Screenshot, CaptureTarget::Region) => {}
                                (CaptureAction::Record, CaptureTarget::Full) => st.start_recording(None, None),
                                (CaptureAction::Record, CaptureTarget::Window) => {
                                    if let Some((wh, rect)) = st.window_under(st.cursor.0, st.cursor.1) {
                                        st.start_recording(Some(rect), Some(wh));
                                    } else {
                                        st.start_recording(None, None);
                                    }
                                }
                                (CaptureAction::Record, CaptureTarget::Region) => {
                                    let reg = st.sel_target;
                                    st.start_recording(reg, None);
                                }
                            }
                        }
                    }
                    Stage::Annotating => {
                        let ctrl = ctrl_down();
                        let shift = shift_down();
                        if vk == VK_RETURN.0 || (ctrl && vk == b'C' as u16) {
                            st.complete_annotating(ShotAction::Copy);
                        } else if ctrl && vk == b'S' as u16 {
                            st.complete_annotating(ShotAction::Save);
                        } else if ctrl && vk == b'Z' as u16 {
                            if shift { st.doc.redo(); } else { st.doc.undo(); }
                        } else if ctrl && vk == b'Y' as u16 {
                            st.doc.redo();
                        }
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

struct CaptureOpenGuard;
impl Drop for CaptureOpenGuard {
    fn drop(&mut self) {
        CAPTURE_HWND.store(0, Ordering::SeqCst);
        CLOSE_REQUESTED.store(false, Ordering::SeqCst);
        CAPTURE_OPEN.store(false, Ordering::SeqCst);
    }
}

/// Launch Lumo's dedicated borderless fullscreen Direct2D capture & in-place annotation overlay
/// on `mon_rect` on a worker thread, freezing the monitor frame BEFORE showing the window so
/// launch is instant & zero-flicker. Guarantees at most one overlay exists at a time.
pub fn run_capture_overlay(
    initial_mode: CaptureMode,
    mon_rect: (i32, i32, i32, i32),
    include_cursor: bool,
    open_editor: bool,
    accent_rgb: (f32, f32, f32),
    rec_opts: RecordOverlayOpts,
    on_done: impl FnOnce(CaptureResult) + Send + 'static,
) {
    // Ironclad singleton guard: if an overlay is already open, smoothly close it instead of stacking!
    if CAPTURE_OPEN
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        let _ = close_capture_overlay();
        return;
    }
    CLOSE_REQUESTED.store(false, Ordering::SeqCst);
    crate::util::thread("capture-overlay", move || {
        let _guard = CaptureOpenGuard;
        let result = run_capture_overlay_blocking(
            initial_mode,
            mon_rect,
            include_cursor,
            open_editor,
            accent_rgb,
            rec_opts,
        );
        on_done(result);
    });
}

fn run_capture_overlay_blocking(
    initial_mode: CaptureMode,
    mon_rect: (i32, i32, i32, i32),
    include_cursor: bool,
    open_editor: bool,
    accent_rgb: (f32, f32, f32),
    rec_opts: RecordOverlayOpts,
) -> CaptureResult {
    // 1. Freeze screen BEFORE creating/showing overlay window for zero flicker.
    let Ok(frozen) = capture_monitor(mon_rect, include_cursor) else {
        return CaptureResult::Canceled;
    };
    if CLOSE_REQUESTED.load(Ordering::SeqCst) {
        return CaptureResult::Canceled;
    }
    let windows = collect_monitor_windows(mon_rect);
    let k = query_monitor_scale(mon_rect);

    let d2d: ID2D1Factory = match unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) } {
        Ok(f) => f,
        Err(_) => return CaptureResult::Canceled,
    };
    let dwrite: IDWriteFactory = match unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) } {
        Ok(f) => f,
        Err(_) => return CaptureResult::Canceled,
    };
    let make_fmt = |sz: f32, align| -> Option<IDWriteTextFormat> {
        let tf = unsafe {
            dwrite
                .CreateTextFormat(
                    w!("Segoe UI Variable Display"),
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    sz,
                    w!("en-US"),
                )
                .or_else(|_| {
                    dwrite.CreateTextFormat(
                        w!("Segoe UI"),
                        None,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        sz,
                        w!("en-US"),
                    )
                })
                .ok()?
        };
        unsafe {
            let _ = tf.SetTextAlignment(align);
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
        Some(tf)
    };
    let Some(label_fmt) = make_fmt(13.0 * k, DWRITE_TEXT_ALIGNMENT_LEADING) else {
        return CaptureResult::Canceled;
    };
    let Some(small_fmt) = make_fmt(12.2 * k, DWRITE_TEXT_ALIGNMENT_CENTER) else {
        return CaptureResult::Canceled;
    };
    let Some(left_small_fmt) = make_fmt(12.0 * k, DWRITE_TEXT_ALIGNMENT_LEADING) else {
        return CaptureResult::Canceled;
    };

    let mut cur_pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cur_pt);
    }
    let mon_w = (mon_rect.2 - mon_rect.0).max(1) as f32;
    let mon_h = (mon_rect.3 - mon_rect.1).max(1) as f32;
    let now = Instant::now();
    let accent = (
        accent_rgb.0.clamp(0.0, 1.0),
        accent_rgb.1.clamp(0.0, 1.0),
        accent_rgb.2.clamp(0.0, 1.0),
    );
    let (action, target) = match initial_mode {
        CaptureMode::Region => (CaptureAction::Screenshot, CaptureTarget::Region),
        CaptureMode::Window => (CaptureAction::Screenshot, CaptureTarget::Window),
        CaptureMode::Full => (CaptureAction::Screenshot, CaptureTarget::Full),
        CaptureMode::Record => (CaptureAction::Record, CaptureTarget::Region),
    };

    let state = Box::new(OverlayState {
        mon_rect,
        mon_w,
        mon_h,
        k,
        open_editor,
        copy_clipboard: rec_opts.copy_clipboard,
        accent,
        frozen,
        stage: Stage::Selecting,
        action,
        target,
        rec_audio_system: rec_opts.audio_system,
        rec_audio_mic: rec_opts.audio_mic,
        windows,
        toolbar_y: SpringVal::new(-64.0 * k),
        toolbar_alpha: 0.0,
        action_x: SpringVal::new(0.0),
        action_w: SpringVal::new(78.0 * k),
        action_init: false,
        target_x: SpringVal::new(0.0),
        target_w: SpringVal::new(88.0 * k),
        target_init: false,
        hover_alpha: SpringVal::new(0.0),
        hover_last: None,
        hint_alpha: 0.0,
        veil_alpha: 0.0,
        created_at: now,
        closing_at: None,
        last_frame: now,
        press_down: false,
        drag_moved: false,
        dragging: false,
        drag_start: (0.0, 0.0),
        drag_cur: (0.0, 0.0),
        sel_target: None,
        sel_window_hwnd: None,
        sel_l: SpringVal::new(0.0),
        sel_t: SpringVal::new(0.0),
        sel_r: SpringVal::new(0.0),
        sel_b: SpringVal::new(0.0),
        sel_init: false,
        anno_entered: None,
        dock_lift: SpringVal::new(12.0 * k),
        dock_alpha: 0.0,
        anno_pill_x: SpringVal::new(0.0),
        anno_pill_init: false,
        anno_sel: (0.0, 0.0, mon_w, mon_h),
        anno_tool: AnnotationTool::Arrow,
        anno_color_idx: 0, // Red default
        anno_size_idx: 1,  // Medium dot default
        doc: AnnotationDoc::default(),
        active_anno: None,
        drawing_anno: false,
        resizing_edge: None,
        resize_anchor: (0.0, 0.0),
        resize_orig: (0.0, 0.0, mon_w, mon_h),
        text_edit: None,
        hover_dock: None,
        cursor: ((cur_pt.x - mon_rect.0) as f32, (cur_pt.y - mon_rect.1) as f32),
        hover_btn: None,
        shutter_start: None,
        pending_result: None,
        done: false,
        d2d,
        dwrite,
        rt: None,
        bmp: None,
        round_stroke: None,
        label_fmt,
        small_fmt,
        left_small_fmt,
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

        CAPTURE_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        let frame_dt = Duration::from_micros(8_333);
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
                if CLOSE_REQUESTED.load(Ordering::SeqCst) {
                    st.begin_close();
                }
                if !st.done {
                    st.step_and_paint(hwnd);
                }
                st.done
            });
            if done {
                break;
            }
            if DwmFlush().is_err() {
                std::thread::sleep(frame_dt);
            }
        }
        CAPTURE_HWND.store(0, Ordering::SeqCst);
        let _ = DestroyWindow(hwnd);
    }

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
    fn dock_origin_anchors_below_and_flips_inside_at_bottom_edge() {
        // Mid-screen selection -> sits right below selection, horizontally centered.
        let (x, y) = compute_dock_origin((300.0, 200.0, 900.0, 600.0), 500.0, 88.0, 1920.0, 1080.0, 1.0);
        assert!((x - 350.0).abs() < 0.5);
        assert!((y - 610.0).abs() < 0.5);

        // Full-height selection reaching bottom edge -> flips cleanly inside bottom edge & clamps X.
        let (x2, y2) = compute_dock_origin((0.0, 0.0, 1920.0, 1080.0), 500.0, 88.0, 1920.0, 1080.0, 1.0);
        assert!(x2 >= 12.0 && x2 + 500.0 <= 1908.0);
        assert!(y2 >= 12.0 && y2 + 88.0 <= 1068.0);
        assert!((y2 - (1080.0 - 88.0 - 10.0)).abs() < 15.0);
    }

    #[test]
    fn rasterize_every_annotation_tool_and_crop() {
        let src = test_canvas(200, 160);
        let mut doc = AnnotationDoc::default();

        doc.push(Annotation {
            kind: AnnotationKind::Pen(vec![(0.05, 0.10), (0.30, 0.10)]),
            color: 0xFFFF_0000,
            thickness: 4.0,
        });
        doc.push(Annotation {
            kind: AnnotationKind::Highlighter(vec![(0.05, 0.30), (0.35, 0.30)]),
            color: 0xFFFF_FF00,
            thickness: 4.0,
        });
        doc.push(Annotation {
            kind: AnnotationKind::Arrow { from: (0.45, 0.15), to: (0.85, 0.15) },
            color: 0xFF00_FF00,
            thickness: 4.0,
        });
        doc.push(Annotation {
            kind: AnnotationKind::Rect { a: (0.45, 0.35), b: (0.85, 0.55) },
            color: 0xFF00_00FF,
            thickness: 3.5,
        });
        doc.push(Annotation {
            kind: AnnotationKind::Blur { a: (0.05, 0.65), b: (0.40, 0.90) },
            color: 0xFFFF_FFFF,
            thickness: 3.0,
        });
        doc.push(Annotation {
            kind: AnnotationKind::Text { at: (0.50, 0.70), text: "LUMO!".into() },
            color: 0xFFFF_FFFF,
            thickness: 3.0,
        });

        let out = rasterize_annotations(&src, &doc);
        assert_eq!((out.w, out.h), (200, 160));
        assert_ne!(out.bgra, src.bgra);

        let p_pen = &out.bgra[((16 * 200 + 35) * 4) as usize..][..4];
        assert!(p_pen[2] > 200 && p_pen[0] < 40, "expected red pen stroke, got {p_pen:?}");

        let p_hi = &out.bgra[((48 * 200 + 40) * 4) as usize..][..4];
        assert!(p_hi[2] > p_hi[0] + 40 && p_hi[1] > p_hi[0] + 40, "expected yellow tint, got {p_hi:?}");

        let p_arr = &out.bgra[((24 * 200 + 166) * 4) as usize..][..4];
        assert!(p_arr[1] > 200 && p_arr[2] < 40, "expected green arrow, got {p_arr:?}");

        let p_rect = &out.bgra[((56 * 200 + 130) * 4) as usize..][..4];
        assert!(p_rect[0] > 200 && p_rect[2] < 40, "expected blue rect, got {p_rect:?}");

        let p_blur = &out.bgra[((120 * 200 + 30) * 4) as usize..][..4];
        assert!((80..=180).contains(&p_blur[0]), "expected blurred mid-gray, got {p_blur:?}");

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

    #[test]
    fn singleton_capture_guard_starts_closed_and_close_is_noop() {
        assert!(!is_capture_open());
        assert!(!close_capture_overlay());
    }
}
