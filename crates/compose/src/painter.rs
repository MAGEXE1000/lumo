//! A small vocabulary for drawing interface: rounded boxes, text, icons, rings, charts.
//! All coordinates are device-independent pixels.
use crate::gfx::Gfx;
use lumo_shapes::color::Color;
use lumo_shapes::{rect, Rect};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use windows::core::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::{Matrix3x2, Vector2};

const ICONS: &str = "Segoe Fluent Icons";
const ICONS_FALLBACK: &str = "Segoe MDL2 Assets";
pub const BUNDLED_FAMILY: &str = "Google Sans Flex";

/// Embedded Material 3 Expressive Google Sans Flex static weights (400–800, OFL-1.1).
/// Lives in read-only PE `.rdata` (zero private heap copy via DirectWrite in-memory font loader).
const GOOGLE_SANS_FLEX: &[&[u8]] = &[
    include_bytes!("../fonts/GoogleSansFlex-400.ttf"),
    include_bytes!("../fonts/GoogleSansFlex-500.ttf"),
    include_bytes!("../fonts/GoogleSansFlex-600.ttf"),
    include_bytes!("../fonts/GoogleSansFlex-700.ttf"),
    include_bytes!("../fonts/GoogleSansFlex-800.ttf"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub align: Align,
    pub color: Color,
    /// Break into lines instead of ending with an ellipsis.
    pub wrap: bool,
}

type Key = (u32, u16, Align, bool, bool);

/// Fonts; the same for every device.
pub struct Shared {
    dwrite: IDWriteFactory,
    bundled: Option<(IDWriteInMemoryFontFileLoader, IDWriteFontCollection)>,
    use_bundled: RefCell<bool>,
    formats: RefCell<HashMap<Key, IDWriteTextFormat>>,
    family: RefCell<(HSTRING, HSTRING)>,
    /// The language of the texts. It decides which typeface stands in for signs that the chosen one does not have.
    locale: RefCell<HSTRING>,
    round: ID2D1StrokeStyle,
    /// Figures of equal width, so clocks and percentages do not wobble.
    tabular: IDWriteTypography,
    widths: RefCell<Widths>,
    /// Texts that did not fit where they were drawn, once somebody asked for them.
    cut: RefCell<Option<std::collections::BTreeSet<String>>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        if let Some((loader, _)) = self.bundled.take() {
            unsafe {
                let _ = self.dwrite.UnregisterFontFileLoader(&loader);
            }
        }
    }
}

/// The size of a line of text, by its text, size and weight.
type Widths = HashMap<(String, u32, u16), (f32, f32)>;

fn load_bundled_fonts(dwrite: &IDWriteFactory) -> Option<(IDWriteInMemoryFontFileLoader, IDWriteFontCollection)> {
    unsafe {
        let f5: IDWriteFactory5 = dwrite.cast().ok()?;
        let loader = f5.CreateInMemoryFontFileLoader().ok()?;
        f5.RegisterFontFileLoader(&loader).ok()?;
        let builder = f5.CreateFontSetBuilder().ok()?;
        for bytes in GOOGLE_SANS_FLEX {
            let file = loader
                .CreateInMemoryFontFileReference(dwrite, bytes.as_ptr() as *const core::ffi::c_void, bytes.len() as u32, None)
                .ok()?;
            builder.AddFontFile(&file).ok()?;
        }
        let set = builder.CreateFontSet().ok()?;
        let col1 = f5.CreateFontCollectionFromFontSet(&set).ok()?;
        let col: IDWriteFontCollection = col1.cast().ok()?;
        Some((loader, col))
    }
}

impl Shared {
    pub(crate) fn new(factory: &ID2D1Factory1) -> Result<Self> {
        unsafe {
            let cap = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 1.0, ..Default::default() };
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let bundled = load_bundled_fonts(&dwrite);
            let tabular = dwrite.CreateTypography()?;
            tabular.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 })?;
            let sh = Self {
                dwrite,
                bundled,
                use_bundled: RefCell::new(false),
                tabular,
                widths: Default::default(),
                cut: Default::default(),
                formats: Default::default(),
                family: RefCell::new((HSTRING::new(), HSTRING::new())),
                locale: Default::default(),
                round: factory.cast::<ID2D1Factory>()?.CreateStrokeStyle(&cap, None)?,
            };
            sh.set_family("");
            Ok(sh)
        }
    }
    pub fn has_bundled(&self) -> bool {
        self.bundled.is_some()
    }
    fn system_families(&self) -> (HSTRING, HSTRING) {
        if self.has_family("Segoe UI Variable Text") {
            let disp = if self.has_family("Segoe UI Variable Display") { "Segoe UI Variable Display" } else { "Segoe UI Variable Text" };
            ("Segoe UI Variable Text".into(), disp.into())
        } else if self.has_family("Segoe UI Variable") {
            ("Segoe UI Variable".into(), "Segoe UI Variable".into())
        } else {
            ("Segoe UI".into(), "Segoe UI".into())
        }
    }
    /// Empty name or `"Google Sans Flex"`: use the bundled Material 3 Expressive Google Sans Flex
    /// typeface everywhere (falling back to Windows system variable font only if unavailable).
    pub fn set_family(&self, name: &str) {
        let trimmed = name.trim();
        let want_bundled = trimmed.is_empty() || trimmed.eq_ignore_ascii_case(BUNDLED_FAMILY);
        if want_bundled && self.bundled.is_some() {
            *self.use_bundled.borrow_mut() = true;
            *self.family.borrow_mut() = (BUNDLED_FAMILY.into(), BUNDLED_FAMILY.into());
        } else if !trimmed.is_empty() && self.has_family(trimmed) {
            *self.use_bundled.borrow_mut() = false;
            *self.family.borrow_mut() = (trimmed.into(), trimmed.into());
        } else if self.bundled.is_some() {
            *self.use_bundled.borrow_mut() = true;
            *self.family.borrow_mut() = (BUNDLED_FAMILY.into(), BUNDLED_FAMILY.into());
        } else {
            *self.use_bundled.borrow_mut() = false;
            *self.family.borrow_mut() = self.system_families();
        }
        self.formats.borrow_mut().clear();
        self.widths.borrow_mut().clear();
    }
    /// Texts that were drawn since the last call and had to be cut. Nothing is collected before the first one.
    pub fn cut(&self) -> Vec<String> {
        self.cut.replace(Some(Default::default())).into_iter().flatten().collect()
    }
    /// A tag such as `ja-JP`.
    pub fn set_locale(&self, tag: &str) {
        if *self.locale.borrow() != tag {
            *self.locale.borrow_mut() = tag.into();
            self.formats.borrow_mut().clear();
            self.widths.borrow_mut().clear();
        }
    }
    /// Release cached text measurements and excess DirectWrite format objects.
    pub fn trim(&self) {
        self.widths.borrow_mut().clear();
        self.widths.borrow_mut().shrink_to_fit();
        let mut fmts = self.formats.borrow_mut();
        if fmts.len() > 24 {
            fmts.clear();
            fmts.shrink_to_fit();
        }
    }
    pub fn has_family(&self, name: &str) -> bool {
        unsafe {
            let mut c = None;
            let (mut i, mut ok) = (0, BOOL(0));
            self.dwrite.GetSystemFontCollection(&mut c, false).is_ok() && c.is_some_and(|c: IDWriteFontCollection| c.FindFamilyName(&HSTRING::from(name), &mut i, &mut ok).is_ok()) && ok.as_bool()
        }
    }
    fn format(&self, size: f32, weight: u16, align: Align, wrap: bool, icon: bool) -> Result<IDWriteTextFormat> {
        let key = ((size * 100.0) as u32, weight, align, wrap, icon);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        unsafe {
            let fam = self.family.borrow();
            let name = if icon {
                HSTRING::from(if self.has_family(ICONS) { ICONS } else { ICONS_FALLBACK })
            } else if size >= 18.0 {
                fam.1.clone()
            } else {
                fam.0.clone()
            };
            let collection = if !icon && *self.use_bundled.borrow() {
                self.bundled.as_ref().map(|(_, c)| c)
            } else {
                None
            };
            // Boost thin legacy weights (<= 400) up to 500 when rendering Google Sans Flex so
            // body & labels stay expressive, crisp, and professional everywhere.
            let eff_weight = if !icon && *self.use_bundled.borrow() && weight <= 400 { 500 } else { weight };
            let f = self.dwrite.CreateTextFormat(&name, collection, DWRITE_FONT_WEIGHT(eff_weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, &*self.locale.borrow())?;
            f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            f.SetParagraphAlignment(if wrap { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER })?;
            f.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
            if !icon {
                let dots = self.dwrite.CreateEllipsisTrimmingSign(&f)?;
                f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &dots)?;
            }
            let mut fmts = self.formats.borrow_mut();
            if fmts.len() >= 48 {
                fmts.clear();
            }
            fmts.insert(key, f.clone());
            Ok(f)
        }
    }
    fn layout(&self, text: &str, size: f32, weight: u16, wrap: Option<f32>) -> Result<IDWriteTextLayout> {
        unsafe {
            let f = self.format(size, weight, Align::Left, wrap.is_some(), false)?;
            let l = self.dwrite.CreateTextLayout(&text.encode_utf16().collect::<Vec<_>>(), &f, wrap.unwrap_or(1e5), 1e5)?;
            l.SetTypography(&self.tabular, DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX })?;
            Ok(l)
        }
    }
    /// Width and height of one line, or of a wrapped paragraph.
    pub fn measure(&self, text: &str, size: f32, weight: u16, wrap: Option<f32>) -> (f32, f32) {
        let key = (text.to_string(), (size * 100.0) as u32, weight);
        if let Some(m) = self.widths.borrow().get(&key).filter(|_| wrap.is_none()) {
            return *m;
        }
        let mut m = DWRITE_TEXT_METRICS::default();
        let Ok(()) = self.layout(text, size, weight, wrap).and_then(|l| unsafe { l.GetMetrics(&mut m) }) else { return (0.0, 0.0) };
        let out = (m.widthIncludingTrailingWhitespace, m.height);
        if wrap.is_none() {
            let mut w = self.widths.borrow_mut();
            if w.len() >= 512 {
                w.clear();
            }
            w.insert(key, out);
        }
        out
    }
    /// Which character is at `x`.
    pub fn char_at(&self, text: &str, size: f32, weight: u16, x: f32) -> usize {
        unsafe {
            let (mut trail, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
            let Ok(l) = self.layout(text, size, weight, None) else { return 0 };
            if l.HitTestPoint(x, 1.0, &mut trail, &mut inside, &mut m).is_err() {
                return 0;
            }
            let u16s = m.textPosition as usize + if trail.as_bool() { m.length as usize } else { 0 };
            let mut n = 0;
            text.chars()
                .take_while(|c| {
                    n += c.len_utf16();
                    n <= u16s
                })
                .count()
        }
    }
}

/// An image in main memory; uploaded once per device.
pub struct Bitmap {
    pub w: u32,
    pub h: u32,
    /// Premultiplied BGRA.
    pub bgra: Vec<u8>,
    gpu: RefCell<Option<(u64, ID2D1Bitmap1)>>,
}

impl Bitmap {
    pub fn new(w: u32, h: u32, bgra: Vec<u8>) -> Rc<Bitmap> {
        assert_eq!(bgra.len(), (w * h * 4) as usize);
        Rc::new(Bitmap { w, h, bgra, gpu: RefCell::new(None) })
    }
    /// Build a premultiplied-BGRA `Bitmap` from straight (unpremultiplied) RGBA bytes (e.g.
    /// decoded inline/remote Mail images or Clipboard image thumbnails).
    pub fn from_rgba(w: u32, h: u32, rgba: &[u8]) -> Rc<Bitmap> {
        assert_eq!(rgba.len(), (w * h * 4) as usize);
        let mut bgra = Vec::with_capacity(rgba.len());
        for p in rgba.as_chunks::<4>().0 {
            let a = p[3] as u16;
            let r = ((p[0] as u16 * a + 127) / 255) as u8;
            let g = ((p[1] as u16 * a + 127) / 255) as u8;
            let b = ((p[2] as u16 * a + 127) / 255) as u8;
            bgra.extend_from_slice(&[b, g, r, p[3]]);
        }
        Rc::new(Bitmap { w, h, bgra, gpu: RefCell::new(None) })
    }
    /// Release the cached Direct2D/WARP bitmap copy while preserving CPU pixels.
    pub fn evict_gpu(&self) {
        *self.gpu.borrow_mut() = None;
    }
    /// CPU pixel buffer size in bytes.
    pub fn byte_len(&self) -> usize {
        self.bgra.len()
    }
    /// Extract this bitmap's dominant chromatic hue (ignoring transparent, white, black, and
    /// neutral gray pixels) for subtle ambient app-color notification card gradients.
    pub fn dominant_color(&self) -> Option<Color> {
        lumo_shapes::color::dominant_color_bgra(self.w, self.h, &self.bgra)
    }
}

pub struct Painter<'a> {
    dc: &'a ID2D1DeviceContext,
    gfx: &'a Gfx,
    base: Matrix3x2,
    pub scale: f32,
    pub size: (f32, f32),
    /// What can be seen of the area; anything outside is not worth drawing.
    seen: Rect,
    clips: Vec<Rect>,
    /// Reused solid color brush to avoid per-primitive COM heap churn.
    solid: Option<ID2D1SolidColorBrush>,
}

fn c(v: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: v.r, g: v.g, b: v.b, a: v.a }
}
fn r(v: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: v.x, top: v.y, right: v.right(), bottom: v.bottom() }
}
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

impl<'a> Painter<'a> {
    pub(crate) fn new(dc: &'a ID2D1DeviceContext, gfx: &'a Gfx, base: Matrix3x2, scale: f32, size: (f32, f32)) -> Self {
        let solid = unsafe {
            dc.SetTransform(&base);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.CreateSolidColorBrush(&c(Color::WHITE), None).ok()
        };
        Self { dc, gfx, base, scale, size, seen: rect(0.0, 0.0, size.0, size.1), clips: vec![], solid }
    }
    pub fn shared(&self) -> &'a Shared {
        &self.gfx.shared
    }
    pub fn area(&self) -> Rect {
        rect(0.0, 0.0, self.size.0, self.size.1)
    }
    /// Whether any of `a` shows.
    pub fn sees(&self, a: Rect) -> bool {
        a.x < self.seen.right() && a.right() > self.seen.x && a.y < self.seen.bottom() && a.bottom() > self.seen.y
    }
    fn brush(&self, col: Color) -> Option<&ID2D1SolidColorBrush> {
        let b = self.solid.as_ref()?;
        unsafe { b.SetColor(&c(col)) };
        Some(b)
    }
    fn gradient(&self, stops: &[(f32, Color)], a: (f32, f32), b: (f32, f32)) -> Option<ID2D1LinearGradientBrush> {
        unsafe {
            let s: Vec<_> = stops.iter().map(|s| D2D1_GRADIENT_STOP { position: s.0, color: c(s.1) }).collect();
            let col = self.dc.cast::<ID2D1RenderTarget>().ok()?.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
            self.dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2(a.0, a.1), endPoint: v2(b.0, b.1) }, None, &col).ok()
        }
    }
    pub fn fill(&self, a: Rect, radius: f32, col: Color) {
        if col.a <= 0.0 || a.w <= 0.0 || a.h <= 0.0 || !self.sees(a) {
            return;
        }
        let q = radius.min(a.w / 2.0).min(a.h / 2.0);
        if let Some(b) = self.brush(col) {
            unsafe { self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r(a), radiusX: q, radiusY: q }, b) }
        }
    }
    pub fn fill_gradient(&self, a: Rect, radius: f32, stops: &[(f32, Color)], horizontal: bool) {
        let q = radius.min(a.w / 2.0).min(a.h / 2.0);
        let end = if horizontal { (a.right(), a.y) } else { (a.x, a.bottom()) };
        if let Some(b) = self.gradient(stops, (a.x, a.y), end) {
            unsafe { self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r(a), radiusX: q, radiusY: q }, &b) }
        }
    }
    /// Render a matte notification/feature card with an optional subtle left-to-right ambient color
    /// wash tinted by the app icon's dominant color (fading seamlessly into `base` toward the right
    /// so text and timestamps stay crystal clear).
    pub fn tinted_card(&self, a: Rect, radius: f32, base: Color, tint: Option<Color>, dark: bool) {
        if a.w <= 0.0 || a.h <= 0.0 || !self.sees(a) {
            return;
        }
        let Some(t) = tint else {
            self.fill(a, radius, base);
            return;
        };
        let (h, s, l) = t.hsl();
        if dark {
            let glow = Color::from_hsl(h, s.clamp(0.40, 0.80), l.clamp(0.36, 0.52));
            self.fill_gradient(
                a,
                radius,
                &[
                    (0.00, base.mix(glow, 0.27)),
                    (0.24, base.mix(glow, 0.16)),
                    (0.58, base.mix(glow, 0.04)),
                    (1.00, base),
                ],
                true,
            );
            self.stroke(a, radius, 1.0, glow.alpha(0.12));
        } else {
            let glow = Color::from_hsl(h, s.clamp(0.38, 0.72), l.clamp(0.44, 0.58));
            self.fill_gradient(
                a,
                radius,
                &[
                    (0.00, base.mix(glow, 0.16)),
                    (0.28, base.mix(glow, 0.08)),
                    (0.62, base.mix(glow, 0.02)),
                    (1.00, base),
                ],
                true,
            );
            self.stroke(a, radius, 1.0, glow.alpha(0.14));
        }
    }
    pub fn stroke(&self, a: Rect, radius: f32, width: f32, col: Color) {
        let a = a.inset(width / 2.0, width / 2.0);
        let q = (radius - width / 2.0).max(0.0).min(a.w / 2.0).min(a.h / 2.0);
        if let Some(b) = self.brush(col) {
            unsafe { self.dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r(a), radiusX: q, radiusY: q }, b, width, None) }
        }
    }
    pub fn circle(&self, x: f32, y: f32, radius: f32, col: Color) {
        if let Some(b) = self.brush(col) {
            unsafe { self.dc.FillEllipse(&D2D1_ELLIPSE { point: v2(x, y), radiusX: radius, radiusY: radius }, b) }
        }
    }
    /// A rounded-cap line segment between `a` and `b`.
    pub fn line(&self, a: (f32, f32), b: (f32, f32), width: f32, col: Color) {
        if col.a <= 0.0 || width <= 0.0 {
            return;
        }
        if let Some(br) = self.brush(col) {
            unsafe { self.dc.DrawLine(v2(a.0, a.1), v2(b.0, b.1), br, width, &self.gfx.shared.round) }
        }
    }
    /// A rounded-cap, rounded-join polyline (open or closed).
    pub fn polyline(&self, pts: &[(f32, f32)], width: f32, col: Color, closed: bool) {
        if pts.len() < 2 || col.a <= 0.0 || width <= 0.0 {
            return;
        }
        let g = self.path(|s| unsafe {
            s.BeginFigure(v2(pts[0].0, pts[0].1), D2D1_FIGURE_BEGIN_HOLLOW);
            for &(x, y) in &pts[1..] {
                s.AddLine(v2(x, y));
            }
            s.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        });
        if let (Some(g), Some(br)) = (g, self.brush(col)) {
            unsafe { self.dc.DrawGeometry(&g, br, width, &self.gfx.shared.round) }
        }
    }
    /// A solid filled polygon.
    pub fn polygon(&self, pts: &[(f32, f32)], col: Color) {
        if pts.len() < 3 || col.a <= 0.0 {
            return;
        }
        let g = self.path(|s| unsafe {
            s.BeginFigure(v2(pts[0].0, pts[0].1), D2D1_FIGURE_BEGIN_FILLED);
            for &(x, y) in &pts[1..] {
                s.AddLine(v2(x, y));
            }
            s.EndFigure(D2D1_FIGURE_END_CLOSED);
        });
        if let (Some(g), Some(br)) = (g, self.brush(col)) {
            unsafe { self.dc.FillGeometry(&g, br, None) }
        }
    }
    /// Render an SVG path `d` string scaled from its 24×24 coordinate space by `u` at `(ox, oy)`.
    /// Supports `M/m`, `L/l`, `H/h`, `V/v`, `C/c`, `S/s`, `Q/q`, `T/t`, `A/a`, and `Z/z`.
    pub fn svg_path(&self, d: &str, ox: f32, oy: f32, u: f32, stroke: Option<(f32, Color)>, fill: Option<Color>) {
        let stroke = stroke.filter(|(w, c)| *w > 0.0 && c.a > 0.0);
        let fill = fill.filter(|c| c.a > 0.0);
        if stroke.is_none() && fill.is_none() {
            return;
        }
        let begin_mode = if fill.is_some() { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
        let g = self.path(|s| build_svg_path(s, d, ox, oy, u, begin_mode));
        let Some(g) = g else { return };
        if let Some(fc) = fill {
            if let Some(br) = self.brush(fc) {
                unsafe { self.dc.FillGeometry(&g, br, None) }
            }
        }
        if let Some((sw, sc)) = stroke {
            if let Some(br) = self.brush(sc) {
                unsafe { self.dc.DrawGeometry(&g, br, sw, &self.gfx.shared.round) }
            }
        }
    }
    /// Discrete segmented vertical-capsule audio level meter (Smooth Call `You` / `Others` bars).
    pub fn level_meter(&self, a: Rect, bars: usize, level: f32, active: Color, inactive: Color) {
        if bars == 0 || a.w <= 0.0 || a.h <= 0.0 || !self.sees(a) {
            return;
        }
        let level = level.clamp(0.0, 1.0);
        let lit = (level * bars as f32).round() as usize;
        let step = a.w / bars as f32;
        let bw = (step * 0.48).clamp(2.0, 3.2);
        let rad = bw * 0.5;
        for i in 0..bars {
            let x = a.x + i as f32 * step + (step - bw) * 0.5;
            let col = if i < lit { active } else { inactive };
            self.fill(rect(x, a.y, bw, a.h), rad, col);
        }
    }
    fn path(&self, build: impl FnOnce(&ID2D1GeometrySink)) -> Option<ID2D1PathGeometry1> {
        unsafe {
            let g = self.gfx.factory.CreatePathGeometry().ok()?;
            let s = g.Open().ok()?;
            build(&s);
            s.Close().ok()?;
            Some(g)
        }
    }
    /// An arc from twelve o'clock, clockwise; `from` and `to` in 0..=1.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&self, x: f32, y: f32, radius: f32, width: f32, from: f32, to: f32, col: Color) {
        let len = (to - from).clamp(0.0, 1.0);
        if len <= 0.002 {
            return;
        }
        if len >= 0.999 {
            if let Some(b) = self.brush(col) {
                unsafe { self.dc.DrawEllipse(&D2D1_ELLIPSE { point: v2(x, y), radiusX: radius, radiusY: radius }, b, width, None) }
            }
            return;
        }
        let at = |t: f32| {
            let (s, c) = (t * std::f32::consts::TAU).sin_cos();
            v2(x + radius * s, y - radius * c)
        };
        let g = self.path(|s| unsafe {
            s.BeginFigure(at(from), D2D1_FIGURE_BEGIN_HOLLOW);
            s.AddArc(&D2D1_ARC_SEGMENT {
                point: at(from + len),
                size: D2D_SIZE_F { width: radius, height: radius },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if len > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            s.EndFigure(D2D1_FIGURE_END_OPEN);
        });
        if let (Some(g), Some(b)) = (g, self.brush(col)) {
            unsafe { self.dc.DrawGeometry(&g, b, width, &self.gfx.shared.round) }
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn ring(&self, x: f32, y: f32, radius: f32, width: f32, value: f32, col: Color, track: Color) {
        self.arc(x, y, radius, width, 0.0, 1.0, track);
        self.arc(x, y, radius, width, 0.0, value.clamp(0.0, 1.0), col);
    }
    /// Material 3 Expressive wavy linear progress indicator:
    /// - Bold sinusoidal active segment (`wavelength = 26 DIP`, `amplitude ~ 3.4 DIP`, `4.6 DIP`
    ///   round-cap stroke) animated cleanly forward by `phase` (`0.0..1.0` cycles),
    /// - Clean `6 DIP` gap between active wave and `4.4 DIP` straight rounded remaining track +
    ///   subtle Material 3 Expressive end-stop dot.
    /// - Passing `value < 0.0` renders a clean M3 Expressive indeterminate traveling wave capsule.
    pub fn wavy_progress(&self, a: Rect, value: f32, active_col: Color, track_col: Color, phase: f32) {
        if a.w <= 4.0 || a.h <= 2.0 || !self.sees(a) {
            return;
        }
        let cy = a.cy();
        let h = a.h.max(13.0);
        let stroke = 4.6f32.min((h * 0.42).max(3.6));
        let track_s = 4.4f32.min(stroke);
        let half_s = stroke * 0.5;
        let x0 = a.x + half_s;
        let x1 = (a.right() - half_s).max(x0);
        let span = (x1 - x0).max(0.0);
        if span <= 0.5 {
            return;
        }
        const WAVELENGTH: f32 = 26.0;
        let max_amp = ((h - stroke) * 0.48).clamp(0.0, 3.4);
        let phase_rad = phase.rem_euclid(1.0) * std::f32::consts::TAU;

        // Indeterminate M3 traveling wavy capsule (`value < 0.0`).
        if value < 0.0 {
            self.line((x0, cy), (x1, cy), track_s, track_col);
            let seg_start = x0 + span * 0.18;
            let seg_end = x0 + span * 0.66;
            let seg_len = (seg_end - seg_start).max(1.0);
            let steps = ((seg_len / 1.8).ceil() as usize).clamp(8, 240);
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let x = seg_start + seg_len * (i as f32 / steps as f32);
                let y = cy + max_amp * ((x - x0) / WAVELENGTH * std::f32::consts::TAU - phase_rad).sin();
                pts.push((x, y));
            }
            self.polyline(&pts, stroke, active_col, false);
            return;
        }

        let v = value.clamp(0.0, 1.0);
        let fill_x = a.x + a.w * v;
        let active_end = (fill_x - half_s).max(x0);
        let gap = if v > 0.004 && v < 0.996 { 6.0 + half_s } else { 0.0 };

        // Remaining straight rounded track + subtle M3 Expressive end-stop dot.
        let track_start = if v > 0.004 { (fill_x + gap).min(x1) } else { x0 };
        if x1 - track_start > 1.0 {
            self.line((track_start, cy), (x1, cy), track_s, track_col);
        }
        if v < 0.992 {
            self.circle(x1, cy, track_s * 0.5, active_col.alpha((active_col.a * 0.90).clamp(0.0, 1.0)));
        }

        // Active sinusoidal wave (flattens cleanly when v == 0 or v == 1; tiny progress draws a rounded droplet).
        if fill_x - a.x <= 1.0 {
            return;
        }
        let active_len = (active_end - x0).max(0.0);
        let amp = if v >= 0.996 { 0.0 } else { max_amp * (v / 0.06).min(1.0) };
        if active_len <= 0.5 {
            let y = cy + amp * (-phase_rad).sin();
            self.circle(x0, y, half_s, active_col);
            return;
        }
        if amp < 0.15 {
            self.line((x0, cy), (active_end, cy), stroke, active_col);
            return;
        }
        let steps = ((active_len / 1.8).ceil() as usize).clamp(6, 260);
        let mut pts = Vec::with_capacity(steps + 1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let x = x0 + active_len * t;
            let y = cy + amp * ((x - x0) / WAVELENGTH * std::f32::consts::TAU - phase_rad).sin();
            pts.push((x, y));
        }
        self.polyline(&pts, stroke, active_col, false);
    }
    /// A smooth line through `values` (0..=1, left to right), optionally with a soft fill below.
    pub fn chart(&self, a: Rect, values: &[f32], width: f32, col: Color, fill: bool) {
        if values.len() < 2 {
            return;
        }
        let step = a.w / (values.len() - 1) as f32;
        let p = |i: usize| (a.x + i as f32 * step, a.bottom() - values[i].clamp(0.0, 1.0) * a.h);
        let curve = |s: &ID2D1GeometrySink| unsafe {
            for i in 1..values.len() {
                let (p0, p1) = (p(i - 1), p(i));
                let mx = (p0.0 + p1.0) / 2.0;
                s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v2(mx, p0.1), point2: v2(mx, p1.1), point3: v2(p1.0, p1.1) });
            }
        };
        if fill {
            let g = self.path(|s| unsafe {
                s.BeginFigure(v2(a.x, a.bottom()), D2D1_FIGURE_BEGIN_FILLED);
                s.AddLine(v2(p(0).0, p(0).1));
                curve(s);
                s.AddLine(v2(a.right(), a.bottom()));
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
            });
            if let (Some(g), Some(b)) = (g, self.gradient(&[(0.0, col.alpha(col.a * 0.35)), (1.0, col.alpha(0.0))], (a.x, a.y), (a.x, a.bottom()))) {
                unsafe { self.dc.FillGeometry(&g, &b, None) }
            }
        }
        let g = self.path(|s| unsafe {
            s.BeginFigure(v2(p(0).0, p(0).1), D2D1_FIGURE_BEGIN_HOLLOW);
            curve(s);
            s.EndFigure(D2D1_FIGURE_END_OPEN);
        });
        if let (Some(g), Some(b)) = (g, self.brush(col)) {
            unsafe { self.dc.DrawGeometry(&g, b, width, &self.gfx.shared.round) }
        }
    }
    /// One line, vertically centred in `a`, ending with an ellipsis when it does not fit.
    pub fn text(&self, s: &str, a: Rect, t: TextStyle) {
        if let Some(cut) = self.gfx.shared.cut.borrow_mut().as_mut() {
            let (w, h) = self.gfx.shared.measure(s, t.size, t.weight, t.wrap.then_some(a.w));
            if a.w > 0.0 && if t.wrap { h > a.h + 0.5 } else { w > a.w + 0.5 } {
                cut.insert(s.to_string());
            }
        }
        if s.is_empty() || a.w <= 0.0 || !self.sees(a) {
            return;
        }
        let Some(b) = self.brush(t.color) else { return };
        unsafe {
            let sh = &self.gfx.shared;
            let Ok(f) = sh.format(t.size, t.weight, t.align, t.wrap, false) else { return };
            let utf: Vec<u16> = s.encode_utf16().collect();
            let Ok(l) = sh.dwrite.CreateTextLayout(&utf, &f, a.w, a.h) else { return };
            let _ = l.SetTypography(&sh.tabular, DWRITE_TEXT_RANGE { startPosition: 0, length: utf.len() as u32 });
            self.dc.DrawTextLayout(v2(a.x, a.y), &l, b, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
    pub fn measure(&self, s: &str, size: f32, weight: u16) -> f32 {
        self.gfx.shared.measure(s, size, weight, None).0
    }
    /// How high the text gets when it is broken into lines of this width.
    pub fn height(&self, s: &str, size: f32, weight: u16, w: f32) -> f32 {
        self.gfx.shared.measure(s, size, weight, Some(w)).1
    }
    /// A crisp geometric Direct2D vector icon centred in `a` (falling back to semi-bold system icon font).
    pub fn icon(&self, glyph: char, a: Rect, size: f32, col: Color) {
        if !self.sees(a) {
            return;
        }
        if crate::icons::draw(self, glyph, a, size, col) {
            return;
        }
        let Some(b) = self.brush(col) else { return };
        unsafe {
            let Ok(f) = self.gfx.shared.format(size, 600, Align::Center, false, true) else { return };
            let mut buf = [0u16; 2];
            let grow = a.inset(-size, -size);
            self.dc.DrawText(glyph.encode_utf16(&mut buf), &f, &r(grow), b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }
    fn upload(&self, b: &Bitmap) -> Option<ID2D1Bitmap1> {
        let gen = self.gfx.generation();
        if let Some((g, x)) = b.gpu.borrow().as_ref() {
            if *g == gen {
                return Some(x.clone());
            }
        }
        let made = unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U { width: b.w, height: b.h },
                Some(b.bgra.as_ptr() as _),
                b.w * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                },
            )
        }
        .ok()?;
        *b.gpu.borrow_mut() = Some((gen, made.clone()));
        Some(made)
    }
    /// The image covering `a` (cropped, never stretched), with rounded corners.
    pub fn image(&self, b: &Bitmap, a: Rect, radius: f32, opacity: f32) {
        if !self.sees(a) {
            return;
        }
        let Some(img) = self.upload(b) else { return };
        let k = (a.w / b.w as f32).max(a.h / b.h as f32);
        let (w, h) = (b.w as f32 * k, b.h as f32 * k);
        let m = Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: a.cx() - w / 2.0, M32: a.cy() - h / 2.0 };
        unsafe {
            let props = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
            let bp = D2D1_BRUSH_PROPERTIES { opacity, transform: m };
            if let Ok(br) = self.dc.CreateBitmapBrush(&img, Some(&props), Some(&bp)) {
                self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r(a), radiusX: radius, radiusY: radius }, &br);
            }
        }
    }
    /// The whole image inside `a`, keeping its shape.
    pub fn image_fit(&self, b: &Bitmap, a: Rect, opacity: f32) {
        if !self.sees(a) {
            return;
        }
        let Some(img) = self.upload(b) else { return };
        let k = (a.w / b.w as f32).min(a.h / b.h as f32);
        let to = r(a.center(b.w as f32 * k, b.h as f32 * k));
        unsafe { self.dc.DrawBitmap(&img, Some(&to), opacity, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None) }
    }
    /// Fit the whole image inside `a` preserving its exact aspect ratio with rounded corners
    /// (for inline/remote Mail images and Clipboard image thumbnails; never crops or distorts).
    /// Returns the actual drawn rectangle.
    pub fn image_fit_rounded(&self, b: &Bitmap, a: Rect, radius: f32, opacity: f32) -> Rect {
        if b.w == 0 || b.h == 0 || a.w <= 0.0 || a.h <= 0.0 {
            return rect(a.x, a.y, 0.0, 0.0);
        }
        let k = (a.w / b.w as f32).min(a.h / b.h as f32).min(1.0);
        let fitted = a.center((b.w as f32 * k).max(1.0), (b.h as f32 * k).max(1.0));
        if self.sees(fitted) {
            self.image(b, fitted, radius.min(fitted.w * 0.5).min(fitted.h * 0.5), opacity);
        }
        fitted
    }
    /// Render a clean, unmistakable toggle switch track + knob with guaranteed contrast across
    /// every theme (dark, light, monochrome, accent, hovered, pressed). Useful for static or
    /// non-sprite switches as well as painting the resting track behind a gliding knob sprite.
    pub fn toggle_switch(&self, track_rect: Rect, on: bool, pal: &lumo_shapes::color::Palette, draw_thumb: bool) {
        let (track_col, thumb_col) = pal.toggle_colors(on);
        let rad = track_rect.h * 0.5;
        self.fill(track_rect, rad, track_col);
        if !on {
            self.stroke(track_rect, rad, 1.0, pal.line);
        }
        if draw_thumb {
            let inset = (track_rect.h * 0.135).clamp(2.5, 4.0);
            let r = (track_rect.h * 0.5 - inset).max(3.0);
            let cx = if on { track_rect.right() - track_rect.h * 0.5 } else { track_rect.x + track_rect.h * 0.5 };
            self.circle(cx, track_rect.cy(), r, thumb_col);
        }
    }
    /// Crisp solid filled rounded-corner play triangle centred optically at `center` with outer
    /// `radius` (used inside the sculptural Home Timer Play/Pause circle).
    pub fn play_triangle(&self, center: (f32, f32), radius: f32, col: Color) {
        if col.a <= 0.0 || radius <= 0.5 {
            return;
        }
        // Optical rightward nudge so a right-pointing triangle looks dead-center inside a circle.
        let s = radius * 2.15;
        let u = s / 24.0;
        let ox = center.0 - s * 0.5 + radius * 0.12;
        let oy = center.1 - s * 0.5;
        self.svg_path(
            "M6.5 4.9C6.5 3.65 7.86 2.88 8.94 3.52L19.9 10.02C20.96 10.65 20.96 12.18 19.9 12.81L8.94 19.31C7.86 19.95 6.5 19.18 6.5 17.93Z",
            ox,
            oy,
            u,
            None,
            Some(col),
        );
    }
    /// Crisp solid filled rounded pause bars centred at `center` with half-height `radius`.
    pub fn pause_bars(&self, center: (f32, f32), radius: f32, col: Color) {
        if col.a <= 0.0 || radius <= 0.5 {
            return;
        }
        let h = (radius * 1.65).max(4.0);
        let w = (radius * 0.46).max(2.0);
        let gap = (radius * 0.42).max(2.0);
        let rad = (w * 0.45).max(1.0);
        let y = center.1 - h * 0.5;
        self.fill(rect(center.0 - gap * 0.5 - w, y, w, h), rad, col);
        self.fill(rect(center.0 + gap * 0.5, y, w, h), rad, col);
    }
    /// Connected Wi-Fi hero emblem: 2 soft concentric ripple rings (`accent.alpha(0.18)` and
    /// `accent.alpha(0.32)`), solid `accent` center badge, and crisp rounded Coolicons Wi-Fi glyph
    /// reflecting signal strength `bars` (`0..=3`).
    pub fn wifi_hero_badge(&self, center: (f32, f32), radius: f32, accent: Color, on_accent: Color, bars: usize) {
        if radius <= 2.0 {
            return;
        }
        let (cx, cy) = center;
        // Soft concentric ripple halo rings outside the solid badge.
        self.arc(cx, cy, radius * 1.56, 1.5, 0.0, 1.0, accent.alpha(0.18));
        self.arc(cx, cy, radius * 1.28, 1.5, 0.0, 1.0, accent.alpha(0.32));
        // Solid accent circle + crisp rounded Coolicons Wi-Fi glyph inside.
        self.circle(cx, cy, radius, accent);
        let glyph = match bars {
            0 => '\u{EB5E}',
            1 => '\u{E872}',
            2 => '\u{E873}',
            _ => '\u{E874}',
        };
        let icon_sz = (radius * 1.08).max(10.0);
        self.icon(glyph, rect(cx - radius, cy - radius, radius * 2.0, radius * 2.0), icon_sz, on_accent);
    }
    /// Draw inside `r` as if it were a painter of its own.
    pub fn inner(&mut self, r: Rect, draw: impl FnOnce(&mut Painter)) {
        let base = Matrix3x2 { M31: self.base.M31 + r.x * self.scale, M32: self.base.M32 + r.y * self.scale, ..self.base };
        let mut p = Painter::new(self.dc, self.gfx, base, self.scale, (r.w, r.h));
        // Things may stick out of `r`, so only the outer limits count.
        p.seen = self.seen.offset(-r.x, -r.y);
        draw(&mut p);
        drop(p);
        unsafe { self.dc.SetTransform(&self.base) }
    }
    pub fn clip(&mut self, a: Rect) {
        unsafe { self.dc.PushAxisAlignedClip(&r(a), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) }
        self.clips.push(self.seen);
        let s = self.seen;
        let (x, y) = (s.x.max(a.x), s.y.max(a.y));
        self.seen = rect(x, y, (s.right().min(a.right()) - x).max(0.0), (s.bottom().min(a.bottom()) - y).max(0.0));
    }
    pub fn unclip(&mut self) {
        if let Some(s) = self.clips.pop() {
            self.seen = s;
            unsafe { self.dc.PopAxisAlignedClip() }
        }
    }
    /// Black pixels of a rounded, blurred box: the shadow texture (zero-copy upload).
    pub(crate) fn raw(&self, w: u32, h: u32, bgra: &[u8]) {
        if bgra.len() < (w * h * 4) as usize {
            return;
        }
        let img = unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U { width: w, height: h },
                Some(bgra.as_ptr() as _),
                w * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                },
            )
        };
        if let Ok(img) = img {
            unsafe { self.dc.DrawBitmap(&img, Some(&r(rect(0.0, 0.0, w as f32 / self.scale, h as f32 / self.scale))), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None) }
        }
    }
}

impl Drop for Painter<'_> {
    fn drop(&mut self) {
        while !self.clips.is_empty() {
            self.unclip();
        }
    }
}

/// Minimal, allocation-free SVG path data parser driving a Direct2D `ID2D1GeometrySink`.
struct SvgCursor<'a> {
    b: &'a [u8],
    i: usize,
}
impl<'a> SvgCursor<'a> {
    fn skip_sep(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\r' | b'\n' | b',') {
            self.i += 1;
        }
    }
    fn next_cmd(&mut self) -> Option<u8> {
        self.skip_sep();
        let ch = *self.b.get(self.i)?;
        if ch.is_ascii_alphabetic() {
            self.i += 1;
            Some(ch)
        } else {
            None
        }
    }
    fn has_num(&mut self) -> bool {
        self.skip_sep();
        self.b.get(self.i).is_some_and(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.'))
    }
    fn num(&mut self) -> Option<f32> {
        self.skip_sep();
        let start = self.i;
        if self.i < self.b.len() && matches!(self.b[self.i], b'+' | b'-') {
            self.i += 1;
        }
        let mut dot = false;
        let mut digits = false;
        while self.i < self.b.len() {
            match self.b[self.i] {
                b'0'..=b'9' => {
                    digits = true;
                    self.i += 1;
                }
                b'.' if !dot => {
                    dot = true;
                    self.i += 1;
                }
                _ => break,
            }
        }
        if !digits {
            self.i = start;
            return None;
        }
        if self.i < self.b.len() && matches!(self.b[self.i], b'e' | b'E') {
            let exp_start = self.i;
            self.i += 1;
            if self.i < self.b.len() && matches!(self.b[self.i], b'+' | b'-') {
                self.i += 1;
            }
            let mut exp_digits = false;
            while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                exp_digits = true;
                self.i += 1;
            }
            if !exp_digits {
                self.i = exp_start;
            }
        }
        std::str::from_utf8(&self.b[start..self.i]).ok()?.parse().ok()
    }
    fn flag(&mut self) -> Option<bool> {
        self.skip_sep();
        match *self.b.get(self.i)? {
            b'0' => {
                self.i += 1;
                Some(false)
            }
            b'1' => {
                self.i += 1;
                Some(true)
            }
            _ => None,
        }
    }
}

fn build_svg_path(s: &ID2D1GeometrySink, d: &str, ox: f32, oy: f32, u: f32, begin_mode: D2D1_FIGURE_BEGIN) {
    let mut c = SvgCursor { b: d.as_bytes(), i: 0 };
    let mut cur = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);
    let mut last_ctrl: Option<(f32, f32)> = None;
    let mut last_cmd = 0u8;
    let mut in_figure = false;
    let pt = |x: f32, y: f32| v2(ox + x * u, oy + y * u);

    while c.i < c.b.len() {
        let cmd = match c.next_cmd() {
            Some(ch) => ch,
            None if last_cmd != 0 && c.has_num() => match last_cmd {
                b'M' => b'L',
                b'm' => b'l',
                other => other,
            },
            None => break,
        };
        let rel = cmd.is_ascii_lowercase();
        let abs = |x: f32, y: f32, cur: (f32, f32)| if rel { (cur.0 + x, cur.1 + y) } else { (x, y) };
        unsafe {
            match cmd {
                b'M' | b'm' => {
                    let (Some(x), Some(y)) = (c.num(), c.num()) else { break };
                    if in_figure {
                        s.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    cur = abs(x, y, cur);
                    start = cur;
                    s.BeginFigure(pt(cur.0, cur.1), begin_mode);
                    in_figure = true;
                    last_ctrl = None;
                }
                b'L' | b'l' => {
                    let (Some(x), Some(y)) = (c.num(), c.num()) else { break };
                    if !in_figure {
                        s.BeginFigure(pt(cur.0, cur.1), begin_mode);
                        in_figure = true;
                    }
                    cur = abs(x, y, cur);
                    s.AddLine(pt(cur.0, cur.1));
                    last_ctrl = None;
                }
                b'H' | b'h' => {
                    let Some(x) = c.num() else { break };
                    if !in_figure {
                        s.BeginFigure(pt(cur.0, cur.1), begin_mode);
                        in_figure = true;
                    }
                    cur.0 = if rel { cur.0 + x } else { x };
                    s.AddLine(pt(cur.0, cur.1));
                    last_ctrl = None;
                }
                b'V' | b'v' => {
                    let Some(y) = c.num() else { break };
                    if !in_figure {
                        s.BeginFigure(pt(cur.0, cur.1), begin_mode);
                        in_figure = true;
                    }
                    cur.1 = if rel { cur.1 + y } else { y };
                    s.AddLine(pt(cur.0, cur.1));
                    last_ctrl = None;
                }
                b'C' | b'c' => {
                    let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (c.num(), c.num(), c.num(), c.num(), c.num(), c.num()) else { break };
                    if !in_figure {
                        s.BeginFigure(pt(cur.0, cur.1), begin_mode);
                        in_figure = true;
                    }
                    let p1 = abs(x1, y1, cur);
                    let p2 = abs(x2, y2, cur);
                    let p3 = abs(x, y, cur);
                    s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(p1.0, p1.1), point2: pt(p2.0, p2.1), point3: pt(p3.0, p3.1) });
                    last_ctrl = Some(p2);
                    cur = p3;
                }
                b'S' | b's' => {
                    let (Some(x2), Some(y2), Some(x), Some(y)) = (c.num(), c.num(), c.num(), c.num()) else { break };
                    if !in_figure {
                        s.BeginFigure(pt(cur.0, cur.1), begin_mode);
                        in_figure = true;
                    }
                    let p1 = match last_ctrl.filter(|_| matches!(last_cmd, b'C' | b'c' | b'S' | b's')) {
                        Some(lc) => (2.0 * cur.0 - lc.0, 2.0 * cur.1 - lc.1),
                        None => cur,
                    };
                    let p2 = abs(x2, y2, cur);
                    let p3 = abs(x, y, cur);
                    s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(p1.0, p1.1), point2: pt(p2.0, p2.1), point3: pt(p3.0, p3.1) });
                    last_ctrl = Some(p2);
                    cur = p3;
                }
                b'Q' | b'q' => {
                    let (Some(x1), Some(y1), Some(x), Some(y)) = (c.num(), c.num(), c.num(), c.num()) else { break };
                    if !in_figure {
                        s.BeginFigure(pt(cur.0, cur.1), begin_mode);
                        in_figure = true;
                    }
                    let p1 = abs(x1, y1, cur);
                    let p2 = abs(x, y, cur);
                    s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: pt(p1.0, p1.1), point2: pt(p2.0, p2.1) });
                    last_ctrl = Some(p1);
                    cur = p2;
                }
                b'T' | b't' => {
                    let (Some(x), Some(y)) = (c.num(), c.num()) else { break };
                    if !in_figure {
                        s.BeginFigure(pt(cur.0, cur.1), begin_mode);
                        in_figure = true;
                    }
                    let p1 = match last_ctrl.filter(|_| matches!(last_cmd, b'Q' | b'q' | b'T' | b't')) {
                        Some(lc) => (2.0 * cur.0 - lc.0, 2.0 * cur.1 - lc.1),
                        None => cur,
                    };
                    let p2 = abs(x, y, cur);
                    s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: pt(p1.0, p1.1), point2: pt(p2.0, p2.1) });
                    last_ctrl = Some(p1);
                    cur = p2;
                }
                b'A' | b'a' => {
                    let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(x), Some(y)) =
                        (c.num(), c.num(), c.num(), c.flag(), c.flag(), c.num(), c.num())
                    else {
                        break;
                    };
                    if !in_figure {
                        s.BeginFigure(pt(cur.0, cur.1), begin_mode);
                        in_figure = true;
                    }
                    let p = abs(x, y, cur);
                    s.AddArc(&D2D1_ARC_SEGMENT {
                        point: pt(p.0, p.1),
                        size: D2D_SIZE_F { width: rx.abs() * u, height: ry.abs() * u },
                        rotationAngle: rot,
                        sweepDirection: if sweep { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                        arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    });
                    cur = p;
                    last_ctrl = None;
                }
                b'Z' | b'z' => {
                    if in_figure {
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                        in_figure = false;
                    }
                    cur = start;
                    last_ctrl = None;
                }
                _ => break,
            }
        }
        last_cmd = cmd;
    }
    if in_figure {
        unsafe { s.EndFigure(D2D1_FIGURE_END_OPEN) };
    }
}
