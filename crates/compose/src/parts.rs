//! Small things that move on top of painted content. The compositor runs all of them; once
//! started they cost the program nothing. Sizes are physical pixels.
use crate::gfx::{Gfx, Layer};
use crate::glass::{fade, go, put, scale, span, ui_color};
use crate::painter::TextStyle;
use lumo_motion::{Motion, Spring};
use lumo_shapes::color::Color;
use lumo_shapes::{rect, Rect};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use windows::core::*;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { X: x, Y: y, Z: 0.0 }
}

/// Move a visual to a place, on a spring or at once.
pub fn glide(v: &impl Interface, x: f32, y: f32, on: Option<Spring>) -> Result<()> {
    let v: Visual = v.cast()?;
    match on {
        Some(s) => {
            go(&v, h!("Offset.X"), None, x, Some(s), Duration::ZERO)?;
            go(&v, h!("Offset.Y"), None, y, Some(s), Duration::ZERO)
        }
        None => {
            v.SetOffset(v3(x, y))?;
            put(&v, h!("Offset.X"), x)?;
            put(&v, h!("Offset.Y"), y)
        }
    }
}

/// A rounded outline or highlight that glides from place to place.
/// Driven by four edge scalars plus target size/radius so leading and trailing edges
/// can run on different springs for a liquid ("venom") stretch.
pub struct Frame {
    pub visual: ShapeVisual,
    props: CompositionPropertySet,
    shape: CompositionSpriteShape,
    line: f32,
    at: Cell<Option<Rect>>,
    /// Remembered rect + timestamp from `hide()` so crossing a small gap between adjacent buttons
    /// or cards glides seamlessly instead of snapping/teleporting on re-entry!
    last: Cell<Option<(Rect, std::time::Instant)>>,
}

impl Frame {
    /// `line`: thickness of the outline; 0 for a filled highlight.
    pub fn new(gfx: &Gfx, area: (f32, f32), line: f32, col: Color) -> Result<Frame> {
        let c = &gfx.compositor;
        let visual = c.CreateShapeVisual()?;
        visual.SetSize(v2(area.0, area.1))?;
        visual.SetOpacity(0.0)?;
        let props = c.CreatePropertySet()?;
        for n in [h!("l"), h!("t"), h!("r"), h!("b"), h!("tw"), h!("th"), h!("q")] {
            props.InsertScalar(n, 0.0)?;
        }
        let expr = |e: &str| -> Result<ExpressionAnimation> {
            let x = c.CreateExpressionAnimationWithExpression(&HSTRING::from(e))?;
            x.SetReferenceParameter(h!("p"), &props)?;
            Ok(x)
        };
        let px = "Min(p.tw * 0.16, Max(0, (p.b - p.t) - p.th) * 0.12)";
        let py = "Min(p.th * 0.16, Max(0, (p.r - p.l) - p.tw) * 0.12)";
        let w = format!("Max(2, (p.r - p.l) - 2 * {px})");
        let h = format!("Max(2, (p.b - p.t) - 2 * {py})");
        let geo = c.CreateRoundedRectangleGeometry()?;
        geo.StartAnimation(h!("Offset"), &expr(&format!("Vector2(p.l + {px}, p.t + {py})"))?)?;
        geo.StartAnimation(h!("Size"), &expr(&format!("Vector2({w}, {h})"))?)?;
        geo.StartAnimation(h!("CornerRadius"), &expr(&format!("Vector2(Min(p.q, Min({w}, {h}) / 2), Min(p.q, Min({w}, {h}) / 2))"))?)?;
        let shape = c.CreateSpriteShapeWithGeometry(&geo)?;
        if line > 0.0 {
            shape.SetStrokeThickness(line)?;
        }
        visual.Shapes()?.Append(&shape)?;
        let f = Frame { visual, props, shape, line, at: Cell::new(None), last: Cell::new(None) };
        f.color(gfx, col)?;
        Ok(f)
    }
    pub fn color(&self, gfx: &Gfx, col: Color) -> Result<()> {
        let b = gfx.compositor.CreateColorBrushWithColor(ui_color(col))?;
        if self.line > 0.0 {
            self.shape.SetStrokeBrush(&b)
        } else {
            self.shape.SetFillBrush(&b)
        }
    }
    pub fn at(&self) -> Option<Rect> {
        self.at.get()
    }
    /// Seed this frame's starting rect (e.g. when handing off hover cleanly between `Chrome` and
    /// `Body` frames) so the very next `go` / `go_venom` glides smoothly from `r` instead of snapping.
    pub fn seed_at(&self, r: Rect) -> Result<()> {
        let i = self.line / 2.0;
        let a = r.inset(i, i);
        self.props.InsertScalar(h!("tw"), a.w.max(2.0))?;
        self.props.InsertScalar(h!("th"), a.h.max(2.0))?;
        for (n, v) in [(h!("l"), a.x), (h!("r"), a.right()), (h!("t"), a.y), (h!("b"), a.bottom())] {
            put(&self.props, n, v)?;
        }
        self.last.set(Some((r, std::time::Instant::now())));
        Ok(())
    }
    /// Alias for `seed_at`.
    pub fn seed(&self, r: Rect) -> Result<()> {
        self.seed_at(r)
    }
    /// Glides when it is already showing (or recently hidden within `260 ms` across a button gap),
    /// otherwise appears cleanly in place.
    pub fn go(&self, r: Rect, radius: f32, on: Option<Spring>, time: Duration) -> Result<()> {
        self.go_venom(r, radius, on, on, time)
    }
    /// Glides with separate leading and trailing springs for elastic stretch and snap.
    pub fn go_venom(&self, r: Rect, radius: f32, lead: Option<Spring>, trail: Option<Spring>, time: Duration) -> Result<()> {
        let was_showing = self.at.replace(Some(r));
        if was_showing == Some(r) {
            return Ok(());
        }
        // Keep gliding smoothly across 1–16px gaps between cards/buttons if pointer re-enters
        // within 260 ms, eliminating abrupt unanimated hover snaps!
        let from = was_showing.or_else(|| {
            self.last
                .get()
                .filter(|(_, t)| t.elapsed() <= Duration::from_millis(260))
                .map(|(old, _)| old)
        });
        self.last.set(Some((r, std::time::Instant::now())));
        let i = self.line / 2.0;
        let a = r.inset(i, i);
        let q = (radius - i).max(0.0).min(a.w / 2.0).min(a.h / 2.0);
        self.props.InsertScalar(h!("tw"), a.w.max(2.0))?;
        self.props.InsertScalar(h!("th"), a.h.max(2.0))?;
        match (from, lead, trail) {
            (Some(old), Some(l_sp), Some(t_sp)) => {
                let old_a = old.inset(i, i);
                let dx = a.cx() - old_a.cx();
                let dy = a.cy() - old_a.cy();
                let (ls, rs) = if dx > 0.5 {
                    (t_sp, l_sp)
                } else if dx < -0.5 {
                    (l_sp, t_sp)
                } else {
                    (l_sp, l_sp)
                };
                let (ts, bs) = if dy > 0.5 {
                    (t_sp, l_sp)
                } else if dy < -0.5 {
                    (l_sp, t_sp)
                } else {
                    (l_sp, l_sp)
                };
                go(&self.props, h!("l"), None, a.x, Some(ls), Duration::ZERO)?;
                go(&self.props, h!("r"), None, a.right(), Some(rs), Duration::ZERO)?;
                go(&self.props, h!("t"), None, a.y, Some(ts), Duration::ZERO)?;
                go(&self.props, h!("b"), None, a.bottom(), Some(bs), Duration::ZERO)?;
                // Smoothly spring corner radius too when hopping between circles, pills, and cards.
                go(&self.props, h!("q"), None, q, Some(l_sp), Duration::ZERO)?;
            }
            _ => {
                for (n, v) in [(h!("l"), a.x), (h!("r"), a.right()), (h!("t"), a.y), (h!("b"), a.bottom()), (h!("q"), q)] {
                    put(&self.props, n, v)?;
                }
            }
        }
        if was_showing.is_none() {
            fade(&self.visual, None, 1.0, time, Duration::ZERO)?;
        }
        Ok(())
    }
    /// Draw in by `by` under a finger, and out again with 0.
    pub fn squeeze(&self, by: f32, on: Option<Spring>) -> Result<()> {
        let i = self.line / 2.0 + by;
        match (self.at.get(), on) {
            (Some(r), Some(s)) => {
                let a = r.inset(i, i);
                self.props.InsertScalar(h!("tw"), a.w.max(2.0))?;
                self.props.InsertScalar(h!("th"), a.h.max(2.0))?;
                for (n, v) in [(h!("l"), a.x), (h!("r"), a.right()), (h!("t"), a.y), (h!("b"), a.bottom())] {
                    go(&self.props, n, None, v, Some(s), Duration::ZERO)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    pub fn hide(&self, time: Duration) -> Result<()> {
        if let Some(old) = self.at.take() {
            self.last.set(Some((old, std::time::Instant::now())));
            fade(&self.visual, None, 0.0, time, Duration::ZERO)?;
        }
        Ok(())
    }
    /// Forget the remembered gap-glide origin (e.g. when a panel closes or changes page completely).
    pub fn reset(&self) {
        self.at.set(None);
        self.last.set(None);
    }
}

/// Dedicated DirectComposition GPU sliding segmented-control active pill (`TabPill`).
///
/// Designed to live in an underlay container BELOW the Direct2D text `Layer` (so every tab label
/// stays 100% razor-sharp on top of the gliding pill and NEVER paints an opaque baked-text copy
/// that smears or doubles during tab switches!).
///
/// - Uses a single `SpriteVisual` whose `Offset` (X/Y), `Size` (W/H), and rounded `GeometricClip`
///   corner radius are driven by DirectComposition expressions bound to one `CompositionPropertySet`.
/// - First `move_to()` snaps cleanly into place (no fly-in from `(0, 0)`).
/// - Every subsequent `move_to()` glides smoothly via `motion.hover()` (calm ~180–220ms spring,
///   zero wobble into adjacent labels, **0% idle GPU/CPU wakeups** once settled).
/// - Supports smooth color updates and crisp instant hide/show.
pub struct TabPill {
    visual: SpriteVisual,
    props: CompositionPropertySet,
    color: Cell<Color>,
    shown: Cell<bool>,
    target: Cell<Option<(Rect, f32)>>,
}

impl TabPill {
    pub fn new(gfx: &Gfx) -> Result<Self> {
        let c = &gfx.compositor;
        let props = c.CreatePropertySet()?;
        for n in [h!("x"), h!("y"), h!("w"), h!("h"), h!("r")] {
            props.InsertScalar(n, 0.0)?;
        }
        let expr = |e: &str| -> Result<ExpressionAnimation> {
            let ex = c.CreateExpressionAnimationWithExpression(&HSTRING::from(e))?;
            ex.SetReferenceParameter(h!("p"), &props)?;
            Ok(ex)
        };

        let visual = c.CreateSpriteVisual()?;
        visual.SetOpacity(0.0)?;
        visual.StartAnimation(h!("Offset"), &expr("Vector3(p.x, p.y, 0)")?)?;
        visual.StartAnimation(h!("Size"), &expr("Vector2(Max(p.w, 1), Max(p.h, 1))")?)?;

        let geo = c.CreateRoundedRectangleGeometry()?;
        geo.StartAnimation(h!("Size"), &expr("Vector2(Max(p.w, 1), Max(p.h, 1))")?)?;
        geo.StartAnimation(
            h!("CornerRadius"),
            &expr("Vector2(Min(p.r, Min(p.w, p.h) * 0.5), Min(p.r, Min(p.w, p.h) * 0.5))")?,
        )?;
        visual.SetClip(&c.CreateGeometricClipWithGeometry(&geo)?)?;

        let initial_col = Color::WHITE.alpha(0.0);
        visual.SetBrush(&c.CreateColorBrushWithColor(ui_color(initial_col))?)?;

        Ok(Self {
            visual,
            props,
            color: Cell::new(initial_col),
            shown: Cell::new(false),
            target: Cell::new(None),
        })
    }

    /// Underlying `SpriteVisual` (insert into an underlay visual container BELOW the D2D text layer
    /// so all segmented tab labels render razor-sharp above the smoothly gliding pill).
    pub fn visual(&self) -> &SpriteVisual {
        &self.visual
    }

    /// Current target rect + radius if visible.
    pub fn target(&self) -> Option<(Rect, f32)> {
        self.target.get()
    }

    pub fn is_shown(&self) -> bool {
        self.shown.get()
    }

    /// Smoothly glide the active segmented-control pill to physical pixel rect `r` with corner
    /// radius `rad` and fill `color` using `motion.hover()`.
    ///
    /// Snaps cleanly on first show (or when `motion.reduced` is true) and spring-glides on every
    /// subsequent tab switch without creating a duplicate pill or waking the CPU/GPU once settled.
    pub fn move_to(&mut self, gfx: &Gfx, r: Rect, rad: f32, color: Color, motion: Motion) {
        let w = r.w.max(2.0);
        let h = r.h.max(2.0);
        let q = rad.max(0.0).min(w * 0.5).min(h * 0.5);
        let target_rect = rect(r.x, r.y, w, h);

        if self.color.replace(color) != color {
            if let Ok(br) = gfx.compositor.CreateColorBrushWithColor(ui_color(color)) {
                let _ = self.visual.SetBrush(&br);
            }
        }

        let was_shown = self.shown.replace(true);
        let prev = self.target.replace(Some((target_rect, q)));
        if was_shown && prev == Some((target_rect, q)) {
            return;
        }

        let spring = if was_shown { motion.hover() } else { None };
        match spring {
            Some(sp) => {
                let _ = go(&self.props, h!("x"), None, target_rect.x, Some(sp), Duration::ZERO);
                let _ = go(&self.props, h!("y"), None, target_rect.y, Some(sp), Duration::ZERO);
                let _ = go(&self.props, h!("w"), None, target_rect.w, Some(sp), Duration::ZERO);
                let _ = go(&self.props, h!("h"), None, target_rect.h, Some(sp), Duration::ZERO);
                let _ = go(&self.props, h!("r"), None, q, Some(sp), Duration::ZERO);
            }
            None => {
                let _ = put(&self.props, h!("x"), target_rect.x);
                let _ = put(&self.props, h!("y"), target_rect.y);
                let _ = put(&self.props, h!("w"), target_rect.w);
                let _ = put(&self.props, h!("h"), target_rect.h);
                let _ = put(&self.props, h!("r"), q);
            }
        }

        if !was_shown {
            let fade_dur = if motion.reduced { Duration::ZERO } else { Duration::from_millis(90) };
            let _ = fade(&self.visual, None, 1.0, fade_dur, Duration::ZERO);
        }
    }

    /// Hide the pill cleanly and reset its state so the next `move_to()` snaps cleanly into place.
    pub fn hide(&mut self) {
        if self.shown.replace(false) {
            let _ = fade(&self.visual, None, 0.0, Duration::from_millis(80), Duration::ZERO);
        }
        self.target.set(None);
    }
}

/// Silky multi-bar capsule equalizer driven entirely inside the compositor (0% CPU between updates).
/// Features a 2-stop vertical luminous gradient, musical center-weighted coupling, fast-attack /
/// smooth-decay asymmetric easing, and optional zero-CPU idle breathing.
pub struct Wave {
    pub visual: ShapeVisual,
    props: CompositionPropertySet,
    shapes: Vec<CompositionSpriteShape>,
    attack: CubicBezierEasingFunction,
    release: CubicBezierEasingFunction,
    prev: Cell<[f32; 5]>,
    breathing: Cell<bool>,
}
const BAR: [&HSTRING; 5] = [h!("a"), h!("b"), h!("c"), h!("d"), h!("e")];
const WAVE_WEIGHT: [f32; 5] = [0.78, 0.94, 1.0, 0.94, 0.78];
const WAVE_FLOOR: [f32; 5] = [0.16, 0.22, 0.26, 0.22, 0.16];

/// Shape 5 raw FFT band levels (0..=1) with gentle musical coupling and center weighting.
pub(crate) fn shape_wave_levels(levels: &[f32; 5]) -> [f32; 5] {
    let raw = levels.map(|v| v.clamp(0.0, 1.0));
    let active = raw.iter().any(|&v| v > 0.008);
    if !active {
        return [0.0; 5];
    }
    std::array::from_fn(|i| {
        let left = raw[i.saturating_sub(1)];
        let right = raw[(i + 1).min(4)];
        let coupled = raw[i] * 0.82 + (left + right) * 0.09;
        // Perceptual lift so mid-volume passages visibly dance without pinning at 1.0.
        let shaped = coupled.powf(0.84) * WAVE_WEIGHT[i];
        (WAVE_FLOOR[i] + shaped * (1.0 - WAVE_FLOOR[i])).clamp(WAVE_FLOOR[i], 1.0)
    })
}

impl Wave {
    pub fn new(gfx: &Gfx, r: Rect, col: Color) -> Result<Wave> {
        let c = &gfx.compositor;
        let visual = c.CreateShapeVisual()?;
        visual.SetSize(v2(r.w, r.h))?;
        visual.SetOffset(v3(r.x, r.y))?;
        let props = c.CreatePropertySet()?;
        let step = r.w / BAR.len() as f32;
        let w = (step * 0.56).round().max(2.0);
        let mut shapes = Vec::with_capacity(BAR.len());
        for (i, n) in BAR.iter().enumerate() {
            props.InsertScalar(n, 0.0)?;
            let geo = c.CreateRoundedRectangleGeometry()?;
            geo.SetCornerRadius(v2(w / 2.0, w / 2.0))?;
            let x = (i as f32 * step + (step - w) / 2.0).round();
            let tall = format!("({w} + ({} - {w}) * p.{n})", r.h);
            for (name, e) in [(h!("Size"), format!("Vector2({w}, {tall})")), (h!("Offset"), format!("Vector2({x}, ({} - {tall}) / 2)", r.h))] {
                let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(e))?;
                e.SetReferenceParameter(h!("p"), &props)?;
                geo.StartAnimation(name, &e)?;
            }
            let s = c.CreateSpriteShapeWithGeometry(&geo)?;
            visual.Shapes()?.Append(&s)?;
            shapes.push(s);
        }
        let attack = c.CreateCubicBezierEasingFunction(v2(0.18, 0.96), v2(0.32, 1.0))?;
        let release = c.CreateCubicBezierEasingFunction(v2(0.25, 0.46), v2(0.45, 0.94))?;
        let wave = Wave { visual, props, shapes, attack, release, prev: Cell::new([0.0; 5]), breathing: Cell::new(false) };
        wave.color(gfx, col)?;
        Ok(wave)
    }
    /// Tint the visualizer with a luminous 2-stop vertical gradient derived from `col`
    /// (bright tips fading into a richer core, matching Smooth's album-tinted equalizer).
    pub fn color(&self, gfx: &Gfx, col: Color) -> Result<()> {
        let top = col.mix(Color::WHITE, 0.28);
        let bottom = col.mix(Color::BLACK, 0.14).alpha(col.a * 0.92);
        self.color_gradient(gfx, top, bottom)
    }
    /// Tint the visualizer with an explicit dual-tone vertical gradient (`top` → `bottom`).
    pub fn color_gradient(&self, gfx: &Gfx, top: Color, bottom: Color) -> Result<()> {
        let c = &gfx.compositor;
        let grad = c.CreateLinearGradientBrush()?;
        grad.SetMappingMode(CompositionMappingMode::Relative)?;
        grad.SetStartPoint(v2(0.5, 0.0))?;
        grad.SetEndPoint(v2(0.5, 1.0))?;
        let stops = grad.ColorStops()?;
        stops.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(top))?)?;
        stops.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.55, ui_color(top.mix(bottom, 0.42)))?)?;
        stops.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(bottom))?)?;
        let brush: CompositionBrush = grad.cast()?;
        self.shapes.iter().try_for_each(|s| s.SetFillBrush(&brush))
    }
    /// Loudness of each bar, 0–1; rising transients snap up swiftly while falling bars glide smoothly.
    pub fn set(&self, levels: &[f32; 5], time: Duration) -> Result<()> {
        self.breathing.set(false);
        let shaped = shape_wave_levels(levels);
        let prev = self.prev.replace(shaped);
        let c = self.props.Compositor()?;
        let base_ms = time.as_secs_f32() * 1000.0;
        let up_dur = span(Duration::from_secs_f32((base_ms.clamp(45.0, 80.0)) / 1000.0));
        let down_dur = span(Duration::from_secs_f32(((base_ms * 2.2).clamp(115.0, 185.0)) / 1000.0));
        for ((i, n), target) in BAR.iter().enumerate().zip(shaped) {
            let rising = target >= prev[i];
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(1.0, target, if rising { &self.attack } else { &self.release })?;
            a.SetDuration(if rising { up_dur } else { down_dur })?;
            self.props.StartAnimation(n, &a)?;
        }
        Ok(())
    }
    /// Convenience helper accepting any slice of band levels (resampled smoothly to the 5 bars).
    pub fn set_bars(&self, levels: &[f32], time: Duration) -> Result<()> {
        if levels.is_empty() {
            return self.set(&[0.0; 5], time);
        }
        let n = levels.len();
        let arr = std::array::from_fn(|i| {
            let pos = i as f32 * (n.saturating_sub(1) as f32) / 4.0;
            let lo = (pos.floor() as usize).min(n - 1);
            let hi = (lo + 1).min(n - 1);
            let frac = pos - lo as f32;
            levels[lo] + (levels[hi] - levels[lo]) * frac
        });
        self.set(&arr, time)
    }
    /// Run a gentle zero-CPU GPU breathing animation (e.g. while playing quiet intros),
    /// or settle smoothly to rest when `active` is `false`.
    pub fn breathe(&self, active: bool) -> Result<()> {
        if self.breathing.replace(active) == active {
            return Ok(());
        }
        if !active {
            return self.set(&[0.0; 5], Duration::from_millis(120));
        }
        let c = self.props.Compositor()?;
        let ease = c.CreateCubicBezierEasingFunction(v2(0.42, 0.0), v2(0.58, 1.0))?;
        const PERIODS_MS: [u64; 5] = [1320, 1080, 960, 1140, 1380];
        const PEAKS: [f32; 5] = [0.34, 0.46, 0.54, 0.44, 0.32];
        for (i, n) in BAR.iter().enumerate() {
            let lo = WAVE_FLOOR[i];
            let hi = PEAKS[i];
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrame(0.0, lo)?;
            a.InsertKeyFrameWithEasingFunction(0.5, hi, &ease)?;
            a.InsertKeyFrameWithEasingFunction(1.0, lo, &ease)?;
            a.SetDuration(span(Duration::from_millis(PERIODS_MS[i])))?;
            a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            self.props.StartAnimation(n, &a)?;
        }
        self.prev.set(WAVE_FLOOR);
        Ok(())
    }
}

/// GPU-driven discrete vertical-capsule audio level meter (`You` / `Others` bars in the Call panel).
/// Updates smoothly in the compositor with zero Direct2D surface repaints.
pub struct Meter {
    pub visual: ShapeVisual,
    shapes: Vec<CompositionSpriteShape>,
    on: std::cell::RefCell<CompositionColorBrush>,
    off: std::cell::RefCell<CompositionColorBrush>,
    lit: Cell<usize>,
    smooth: Cell<f32>,
}

impl Meter {
    pub fn new(gfx: &Gfx, r: Rect, bars: usize, active: Color, inactive: Color) -> Result<Meter> {
        let bars = bars.clamp(4, 48);
        let c = &gfx.compositor;
        let visual = c.CreateShapeVisual()?;
        visual.SetOffset(v3(r.x, r.y))?;
        visual.SetSize(v2(r.w, r.h))?;
        let on = c.CreateColorBrushWithColor(ui_color(active))?;
        let off = c.CreateColorBrushWithColor(ui_color(inactive))?;
        let step = r.w / bars as f32;
        let bw = (step * 0.48).round().max(2.0);
        let rad = bw * 0.5;
        let mut shapes = Vec::with_capacity(bars);
        for i in 0..bars {
            let x = (i as f32 * step + (step - bw) * 0.5).round();
            let geo = c.CreateRoundedRectangleGeometry()?;
            geo.SetOffset(v2(x, 0.0))?;
            geo.SetSize(v2(bw, r.h))?;
            geo.SetCornerRadius(v2(rad, rad))?;
            let s = c.CreateSpriteShapeWithGeometry(&geo)?;
            s.SetFillBrush(&off)?;
            visual.Shapes()?.Append(&s)?;
            shapes.push(s);
        }
        Ok(Meter {
            visual,
            shapes,
            on: std::cell::RefCell::new(on),
            off: std::cell::RefCell::new(off),
            lit: Cell::new(0),
            smooth: Cell::new(0.0),
        })
    }
    pub fn color(&self, gfx: &Gfx, active: Color, inactive: Color) -> Result<()> {
        let c = &gfx.compositor;
        let on = c.CreateColorBrushWithColor(ui_color(active))?;
        let off = c.CreateColorBrushWithColor(ui_color(inactive))?;
        let lit = self.lit.get();
        for (i, s) in self.shapes.iter().enumerate() {
            s.SetFillBrush(if i < lit { &on } else { &off })?;
        }
        *self.on.borrow_mut() = on;
        *self.off.borrow_mut() = off;
        Ok(())
    }
    /// Update meter loudness (`0.0..=1.0`) with fast-attack / smooth-decay inertia.
    pub fn set(&self, level: f32) -> Result<()> {
        let raw = level.clamp(0.0, 1.0);
        let prev = self.smooth.get();
        let next = if raw > prev { prev + (raw - prev) * 0.72 } else { prev * 0.68 + raw * 0.32 };
        let next = if next < 0.008 && raw <= 0.008 { 0.0 } else { next };
        self.smooth.set(next);
        let count = ((next * self.shapes.len() as f32).round() as usize).min(self.shapes.len());
        let old = self.lit.replace(count);
        if old == count {
            return Ok(());
        }
        let on = self.on.borrow();
        let off = self.off.borrow();
        if count > old {
            for s in &self.shapes[old..count] {
                s.SetFillBrush(&*on)?;
            }
        } else {
            for s in &self.shapes[count..old] {
                s.SetFillBrush(&*off)?;
            }
        }
        Ok(())
    }
}

/// A line of text too long for its place, passing by with soft edges.
/// Uses a zero-pixel compositor linear gradient mask to keep memory lean.
pub struct Marquee {
    pub visual: SpriteVisual,
    _text: Layer,
}
impl Marquee {
    pub fn new(gfx: &Rc<Gfx>, r: Rect, scale: f32, text: &str, style: TextStyle) -> Result<Marquee> {
        let c = &gfx.compositor;
        // The edge on the left lies before the text, so its first letter is whole at rest.
        const SOFT: f32 = 8.0;
        let r = rect(r.x - SOFT * scale, r.y, r.w + SOFT * scale, r.h);
        let one = gfx.shared.measure(text, style.size, style.weight, None).0.ceil() + 36.0;
        let (w, h) = (r.w / scale, r.h / scale);
        let line = gfx.layer()?;
        line.paint(one + w, h, scale, |p| {
            p.text(text, rect(SOFT, 0.0, one, h), style);
            p.text(text, rect(SOFT + one, 0.0, one, h), style);
        })?;
        // Zero-pixel GPU gradient mask instead of a second D2D bitmap surface.
        let mask = c.CreateLinearGradientBrush()?;
        mask.SetMappingMode(CompositionMappingMode::Relative)?;
        mask.SetStartPoint(v2(0.0, 0.5))?;
        mask.SetEndPoint(v2(1.0, 0.5))?;
        let left_stop = (SOFT / w.max(1.0)).clamp(0.01, 0.25);
        let stops = mask.ColorStops()?;
        for (at, a) in [(0.0, 0.0), (left_stop, 1.0), (0.90, 1.0), (1.0, 0.0)] {
            stops.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, ui_color(Color::WHITE.alpha(a)))?)?;
        }
        let b = c.CreateMaskBrush()?;
        b.SetSource(line.brush())?;
        b.SetMask(&mask)?;
        let visual = c.CreateSpriteVisual()?;
        visual.SetSize(v2(r.w, r.h))?;
        visual.SetOffset(v3(r.x, r.y))?;
        visual.SetBrush(&b)?;
        // Rest, pass by, rest again.
        let a = c.CreateScalarKeyFrameAnimation()?;
        let linear = c.CreateLinearEasingFunction()?;
        let (rest, go) = (3.0, one / 32.0);
        a.InsertKeyFrame(0.0, 0.0)?;
        a.InsertKeyFrame(rest / (rest + go), 0.0)?;
        a.InsertKeyFrameWithEasingFunction(1.0, -(one * scale).round(), &linear)?;
        a.SetDuration(span(Duration::from_secs_f32(rest + go)))?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        line.brush().StartAnimation(h!("Offset.X"), &a)?;
        Ok(Marquee { visual, _text: line })
    }
}

/// Let a strip of scrolled content fade out at the edges of its view instead of being cut off.
/// `scroller` moves the strips, `y` is the strip's place on it, `view` and `total` are heights.
pub fn soft_edges(gfx: &Gfx, strip: &Layer, scroller: &Visual, y: f32, view: f32, total: f32, soft: f32) -> Result<()> {
    let c = &gfx.compositor;
    let g = c.CreateLinearGradientBrush()?;
    g.SetMappingMode(CompositionMappingMode::Absolute)?;
    g.SetStartPoint(v2(0.0, 0.0))?;
    g.SetEndPoint(v2(0.0, view))?;
    let expr = |e: String| -> Result<ExpressionAnimation> {
        let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(e))?;
        e.SetReferenceParameter(h!("s"), scroller)?;
        Ok(e)
    };
    // Nothing fades at an end that has been reached.
    let top = format!("Clamp(-s.Offset.Y, 0, {soft}) / {view}");
    let bottom = format!("1 - Clamp({total} - {view} + s.Offset.Y, 0, {soft}) / {view}");
    for (a, at) in [(0.0, None), (1.0, Some(top)), (1.0, Some(bottom)), (0.0, None)] {
        let last = g.ColorStops()?.Size()? == 3;
        let s = c.CreateColorGradientStopWithOffsetAndColor(last as u8 as f32, ui_color(Color::WHITE.alpha(a)))?;
        if let Some(e) = at {
            s.StartAnimation(h!("Offset"), &expr(e)?)?;
        }
        g.ColorStops()?.Append(&s)?;
    }
    g.StartAnimation(h!("Offset"), &expr(format!("Vector2(0, -s.Offset.Y - {y})"))?)?;
    let b = c.CreateMaskBrush()?;
    b.SetSource(strip.brush())?;
    b.SetMask(&g)?;
    strip.visual.SetBrush(&b)
}

/// The blinking line in a text field.
pub struct Caret {
    pub visual: SpriteVisual,
}
impl Caret {
    pub fn new(gfx: &Gfx, col: Color) -> Result<Caret> {
        let visual = gfx.compositor.CreateSpriteVisual()?;
        visual.SetBrush(&gfx.compositor.CreateColorBrushWithColor(ui_color(col))?)?;
        Ok(Caret { visual })
    }
    /// Every move starts the blink over, so it is always visible while typing.
    pub fn place(&self, r: Rect) -> Result<()> {
        self.visual.SetOffset(v3(r.x.round(), r.y.round()))?;
        self.visual.SetSize(v2(r.w.max(1.0).round(), r.h.round()))?;
        let c = self.visual.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        let step = c.CreateStepEasingFunctionWithStepCount(1)?;
        a.InsertKeyFrame(0.0, 1.0)?;
        a.InsertKeyFrameWithEasingFunction(0.5, 0.0, &step)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 1.0, &step)?;
        a.SetDuration(span(Duration::from_millis(1060)))?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        self.visual.StartAnimation(h!("Opacity"), &a)
    }
}

/// A circular radial countdown ring animated entirely inside the compositor (0% CPU).
/// Drains clockwise from 12 o'clock, matching Smooth notifications.
pub struct Countdown {
    pub visual: ShapeVisual,
    arc: CompositionEllipseGeometry,
    shape: CompositionSpriteShape,
    track: CompositionSpriteShape,
    stroke: f32,
}
impl Countdown {
    pub fn new(gfx: &Gfx, r: Rect, stroke: f32, col: Color, track_col: Color) -> Result<Countdown> {
        let c = &gfx.compositor;
        let visual = c.CreateShapeVisual()?;
        visual.SetOffset(v3(r.x, r.y))?;
        visual.SetSize(v2(r.w, r.h))?;
        let rad = (r.w.min(r.h) / 2.0 - stroke).max(1.0);
        let center = v2(r.w / 2.0, r.h / 2.0);

        let bg = c.CreateEllipseGeometry()?;
        bg.SetCenter(center)?;
        bg.SetRadius(v2(rad, rad))?;
        let track = c.CreateSpriteShapeWithGeometry(&bg)?;
        track.SetStrokeThickness(stroke)?;
        track.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(track_col))?)?;

        let arc = c.CreateEllipseGeometry()?;
        arc.SetCenter(center)?;
        arc.SetRadius(v2(rad, rad))?;
        arc.SetTrimStart(0.0)?;
        arc.SetTrimEnd(1.0)?;
        let shape = c.CreateSpriteShapeWithGeometry(&arc)?;
        shape.SetStrokeThickness(stroke)?;
        shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
        shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
        shape.SetCenterPoint(center)?;
        // Ellipse geometry starts at 3 o'clock and sweeps clockwise; -90° puts start at 12 o'clock.
        shape.SetRotationAngleInDegrees(-90.0)?;
        shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(col))?)?;

        visual.Shapes()?.Append(&track)?;
        visual.Shapes()?.Append(&shape)?;
        Ok(Countdown { visual, arc, shape, track, stroke })
    }
    pub fn color(&self, gfx: &Gfx, col: Color, track_col: Color) -> Result<()> {
        let c = &gfx.compositor;
        self.shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(col))?)?;
        self.track.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(track_col))?)
    }
    /// Drain clockwise from 12 o'clock: arc starts at 12 o'clock (`TrimStart = 0`) and unwinds
    /// `TrimEnd` smoothly from `from` (0..=1 remaining) down to 0 over `time`, matching Smooth.
    pub fn run(&self, from: f32, time: Duration) -> Result<()> {
        let from = from.clamp(0.0, 1.0);
        if time.is_zero() || from <= 0.001 {
            return self.hold(from);
        }
        self.shape.SetStrokeThickness(self.stroke)?;
        put(&self.arc, h!("TrimStart"), 0.0)?;
        let c = self.arc.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, from)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 0.0, &c.CreateLinearEasingFunction()?)?;
        a.SetDuration(span(time))?;
        self.arc.StartAnimation(h!("TrimEnd"), &a)
    }
    /// Freeze at `fraction` remaining (e.g. while hovered or with reduced motion).
    pub fn hold(&self, fraction: f32) -> Result<()> {
        let frac = fraction.clamp(0.0, 1.0);
        if frac <= 0.001 {
            self.shape.SetStrokeThickness(0.0)?;
            put(&self.arc, h!("TrimStart"), 0.0)?;
            return put(&self.arc, h!("TrimEnd"), 0.0);
        }
        self.shape.SetStrokeThickness(self.stroke)?;
        put(&self.arc, h!("TrimStart"), 0.0)?;
        put(&self.arc, h!("TrimEnd"), frac)
    }
    /// Smoothly sweep the ring arc from `from` to `to` (e.g. `0.0 -> 0.71` on Home open for
    /// Memory & Disk gauges) entirely inside the compositor (0% CPU).
    pub fn sweep(&self, from: f32, to: f32, spring: Option<Spring>, fallback_time: Duration) -> Result<()> {
        let (from, to) = (from.clamp(0.0, 1.0), to.clamp(0.0, 1.0));
        if to <= 0.001 && from <= 0.001 {
            return self.hold(0.0);
        }
        self.shape.SetStrokeThickness(self.stroke)?;
        put(&self.arc, h!("TrimStart"), 0.0)?;
        if spring.is_some() {
            return go(&self.arc, h!("TrimEnd"), Some(from), to, spring, Duration::ZERO);
        }
        if fallback_time.is_zero() {
            return put(&self.arc, h!("TrimEnd"), to);
        }
        let c = self.arc.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, from)?;
        a.InsertKeyFrameWithEasingFunction(1.0, to, &crate::glass::ease(&c)?)?;
        a.SetDuration(span(fallback_time))?;
        self.arc.StartAnimation(h!("TrimEnd"), &a)
    }
}

/// Declarative staggered entrance choreography descriptor for sprites, Home cards, Start app
/// tiles, Start search bar, and Settings cards. Passed to `enter_visual` (0% CPU GPU springs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entrance {
    /// Stagger delay before this element begins its bounce-in (ms).
    pub stagger_ms: u16,
    /// Vertical rise distance in logical DIPs (positive = bounces UP from below, e.g. 14..22).
    pub rise_px: f32,
    /// Starting uniform scale before springing to `1.0` (e.g. `0.94` for cards, `0.88` for tiles).
    pub from_scale: f32,
}

impl Entrance {
    pub const NONE: Entrance = Entrance { stagger_ms: 0, rise_px: 0.0, from_scale: 1.0 };

    /// Custom bottom-up staggered entrance (`stagger_ms`, `rise_px` in DIPs, `from_scale`).
    pub const fn new(stagger_ms: u16, rise_px: f32, from_scale: f32) -> Entrance {
        Entrance { stagger_ms, rise_px, from_scale }
    }

    /// Island header block (clock, greeting, date, title row) bouncing up smoothly (`dy = 12 DIP`, `scale 0.96 -> 1.0`).
    pub const fn header() -> Entrance {
        Entrance { stagger_ms: 18, rise_px: 12.0, from_scale: 0.96 }
    }

    /// Individual text line / greeting / date / section heading bouncing smoothly (`dy = 11 DIP`, `scale 0.96 -> 1.0`).
    pub const fn text_line(index: usize) -> Entrance {
        let ms = index.saturating_mul(20);
        Entrance { stagger_ms: if ms > 180 { 180 } else { ms as u16 }, rise_px: 11.0, from_scale: 0.96 }
    }

    /// Home & Settings card bouncing smoothly up from bottom (`dy = 16 DIP`, `scale 0.95 -> 1.0`).
    pub const fn card(index: usize) -> Entrance {
        let ms = index.saturating_mul(22);
        Entrance { stagger_ms: if ms > 220 { 220 } else { ms as u16 }, rise_px: 16.0, from_scale: 0.95 }
    }

    /// Start menu app tile / square popping up with crisp wave stagger (`dy = 14 DIP`, `scale 0.90 -> 1.0`).
    pub const fn tile(index: usize) -> Entrance {
        let ms = index.saturating_mul(18);
        Entrance { stagger_ms: if ms > 200 { 200 } else { ms as u16 }, rise_px: 14.0, from_scale: 0.90 }
    }

    /// Start search bar & prompt bouncing gently up from the main center pill.
    pub const fn search_bar() -> Entrance {
        Entrance { stagger_ms: 16, rise_px: 13.0, from_scale: 0.96 }
    }

    /// Heading / prompt label gently rising with slight scale bloom.
    pub const fn label(index: usize) -> Entrance {
        Self::text_line(index)
    }

    pub const fn is_active(&self) -> bool {
        self.stagger_ms > 0 || self.rise_px > 0.01 || self.rise_px < -0.01 || self.from_scale < 0.999
    }
}

impl Default for Entrance {
    fn default() -> Self {
        Entrance::NONE
    }
}

/// GPU-composited capsule slider bar (`SliderBar`) for butter-smooth immediate Volume & Brightness
/// controls (both 1:1 pointer dragging AND keyboard / Fn-key steps glide at 60–120Hz on GPU with
/// zero blocky redraws and zero extra CPU ticks).
pub struct SliderBar {
    pub visual: ShapeVisual,
    props: CompositionPropertySet,
    track_geo: CompositionRoundedRectangleGeometry,
    fill_geo: CompositionRoundedRectangleGeometry,
    track_shape: CompositionSpriteShape,
    fill_shape: CompositionSpriteShape,
    width: Cell<f32>,
    height: Cell<f32>,
    value: Cell<f32>,
}

impl SliderBar {
    pub fn new(gfx: &Gfx, r: Rect, value: f32, fill_col: Color, track_col: Color) -> Result<SliderBar> {
        let c = &gfx.compositor;
        let visual = c.CreateShapeVisual()?;
        visual.SetOffset(v3(r.x, r.y))?;
        visual.SetSize(v2(r.w, r.h))?;

        let val = value.clamp(0.0, 1.0);
        let rad = (r.h * 0.5).max(1.0);
        let min_fill = r.h.min(r.w);
        let fill_w = Self::fill_width(r.w, r.h, val);

        let track_geo = c.CreateRoundedRectangleGeometry()?;
        track_geo.SetOffset(v2(0.0, 0.0))?;
        track_geo.SetSize(v2(r.w, r.h))?;
        track_geo.SetCornerRadius(v2(rad, rad))?;
        let track_shape = c.CreateSpriteShapeWithGeometry(&track_geo)?;
        track_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(track_col))?)?;

        let props = c.CreatePropertySet()?;
        props.InsertScalar(h!("w"), fill_w)?;
        props.InsertScalar(h!("h"), r.h)?;
        props.InsertScalar(h!("min_w"), min_fill)?;

        let fill_geo = c.CreateRoundedRectangleGeometry()?;
        fill_geo.SetOffset(v2(0.0, 0.0))?;
        fill_geo.SetCornerRadius(v2(rad, rad))?;
        let sz_expr = c.CreateExpressionAnimationWithExpression(h!("Vector2(Clamp(p.w, 0, 10000), p.h)"))?;
        sz_expr.SetReferenceParameter(h!("p"), &props)?;
        fill_geo.StartAnimation(h!("Size"), &sz_expr)?;
        let rad_expr = c.CreateExpressionAnimationWithExpression(h!("Vector2(Min(p.h * 0.5, p.w * 0.5), Min(p.h * 0.5, p.w * 0.5))"))?;
        rad_expr.SetReferenceParameter(h!("p"), &props)?;
        fill_geo.StartAnimation(h!("CornerRadius"), &rad_expr)?;

        let fill_shape = c.CreateSpriteShapeWithGeometry(&fill_geo)?;
        fill_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(fill_col))?)?;

        // Clip inside the rounded track pill so low values near 0% stay crisply tucked inside the capsule.
        let clip_geo = c.CreateRoundedRectangleGeometry()?;
        clip_geo.SetSize(v2(r.w, r.h))?;
        clip_geo.SetCornerRadius(v2(rad, rad))?;
        visual.SetClip(&c.CreateGeometricClipWithGeometry(&clip_geo)?)?;

        visual.Shapes()?.Append(&track_shape)?;
        visual.Shapes()?.Append(&fill_shape)?;
        Ok(SliderBar {
            visual,
            props,
            track_geo,
            fill_geo,
            track_shape,
            fill_shape,
            width: Cell::new(r.w),
            height: Cell::new(r.h),
            value: Cell::new(val),
        })
    }

    fn fill_width(w: f32, h: f32, value: f32) -> f32 {
        let v = value.clamp(0.0, 1.0);
        if v <= 0.001 {
            0.0
        } else {
            let min_w = h.min(w);
            (min_w + (w - min_w).max(0.0) * v).min(w)
        }
    }

    pub fn value(&self) -> f32 {
        self.value.get()
    }

    pub fn color(&self, gfx: &Gfx, fill_col: Color, track_col: Color) -> Result<()> {
        let c = &gfx.compositor;
        self.fill_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(fill_col))?)?;
        self.track_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(track_col))?)
    }

    /// Reposition/resize the slider capsule in place without resetting its live animated fill.
    pub fn set_rect(&self, r: Rect) -> Result<()> {
        self.width.set(r.w);
        self.height.set(r.h);
        let rad = (r.h * 0.5).max(1.0);
        self.visual.SetOffset(v3(r.x, r.y))?;
        self.visual.SetSize(v2(r.w, r.h))?;
        self.track_geo.SetSize(v2(r.w, r.h))?;
        self.track_geo.SetCornerRadius(v2(rad, rad))?;
        let c = self.visual.Compositor()?;
        let clip_geo = c.CreateRoundedRectangleGeometry()?;
        clip_geo.SetSize(v2(r.w, r.h))?;
        clip_geo.SetCornerRadius(v2(rad, rad))?;
        self.visual.SetClip(&c.CreateGeometricClipWithGeometry(&clip_geo)?)?;
        self.props.InsertScalar(h!("h"), r.h)?;
        self.props.InsertScalar(h!("min_w"), r.h.min(r.w))?;
        let target_w = Self::fill_width(r.w, r.h, self.value.get());
        put(&self.props, h!("w"), target_w)
    }

    /// Smoothly glide the slider fill to `value` (`0.0..=1.0`) on `spring` (use `Motion::slider_glide()`
    /// for silky immediate drags and keyboard steps, or `None` to snap instantly).
    pub fn set(&self, value: f32, spring: Option<Spring>) -> Result<()> {
        let v = value.clamp(0.0, 1.0);
        let prev = self.value.replace(v);
        if (prev - v).abs() < 0.0005 && spring.is_some() {
            return Ok(());
        }
        let target_w = Self::fill_width(self.width.get(), self.height.get(), v);
        go(&self.props, h!("w"), None, target_w, spring, Duration::ZERO)?;
        let _ = &self.fill_geo;
        Ok(())
    }
}

/// Run a declarative `Entrance` bounce on `v` (100% DirectComposition GPU threads, 0% CPU).
/// `scale_dpi` converts logical `rise_px` DIPs to physical pixels.
pub fn enter_visual(v: &Visual, entrance: Entrance, scale_dpi: f32, spring: Option<Spring>, fade_time: Duration) -> Result<()> {
    if !entrance.is_active() {
        return Ok(());
    }
    let delay = Duration::from_millis(entrance.stagger_ms as u64);
    crate::play::card_enter(v, entrance.rise_px * scale_dpi, entrance.from_scale, spring, fade_time, delay)
}

/// Compositor-animated circular progress gauge (e.g. Memory & Storage rings in Home).
/// Sweeps smoothly from `0% -> target` on panel open with zero CPU frame ticks, and smoothly
/// glides to updated live telemetry values without resetting back to 0.
pub struct RingGauge {
    pub visual: ShapeVisual,
    bg: CompositionEllipseGeometry,
    arc: CompositionEllipseGeometry,
    shape: CompositionSpriteShape,
    track: CompositionSpriteShape,
    stroke: Cell<f32>,
    value: Cell<f32>,
}

impl RingGauge {
    /// Extra transparent gutter around `ShapeVisual` bounds so rounded stroke caps and AA fringes
    /// NEVER slice or clip on any DPI scale (`1.0×`, `1.25×`, `1.5×`, `2.0×`).
    const PAD: f32 = 2.0;

    fn geometry_metrics(r: Rect, stroke: f32) -> (Vector3, Vector2, Vector2, Vector2) {
        let off = v3(r.x - Self::PAD, r.y - Self::PAD);
        let size = v2(r.w + Self::PAD * 2.0, r.h + Self::PAD * 2.0);
        let center = v2(size.X * 0.5, size.Y * 0.5);
        // Full half-stroke + AA margin inside the logical `r` bounds (never collides with edge).
        let inset = stroke * 0.5 + 1.5;
        let rx = (r.w * 0.5 - inset).max(2.0);
        let ry = (r.h * 0.5 - inset).max(2.0);
        (off, size, center, v2(rx, ry))
    }

    pub fn new(gfx: &Gfx, r: Rect, stroke: f32, col: Color, track_col: Color) -> Result<RingGauge> {
        let c = &gfx.compositor;
        let visual = c.CreateShapeVisual()?;
        let (off, size, center, rad) = Self::geometry_metrics(r, stroke);
        visual.SetOffset(off)?;
        visual.SetSize(size)?;

        let bg = c.CreateEllipseGeometry()?;
        bg.SetCenter(center)?;
        bg.SetRadius(rad)?;
        let track = c.CreateSpriteShapeWithGeometry(&bg)?;
        track.SetStrokeThickness(stroke)?;
        track.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(track_col))?)?;

        let arc = c.CreateEllipseGeometry()?;
        arc.SetCenter(center)?;
        arc.SetRadius(rad)?;
        arc.SetTrimStart(0.0)?;
        arc.SetTrimEnd(0.0)?;
        let shape = c.CreateSpriteShapeWithGeometry(&arc)?;
        shape.SetStrokeThickness(stroke)?;
        shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
        shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
        shape.SetCenterPoint(center)?;
        shape.SetRotationAngleInDegrees(-90.0)?;
        shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(col))?)?;

        visual.Shapes()?.Append(&track)?;
        visual.Shapes()?.Append(&shape)?;
        Ok(RingGauge { visual, bg, arc, shape, track, stroke: Cell::new(stroke), value: Cell::new(0.0) })
    }

    pub fn color(&self, gfx: &Gfx, col: Color, track_col: Color) -> Result<()> {
        let c = &gfx.compositor;
        self.shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(col))?)?;
        self.track.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(track_col))?)
    }

    /// Update placement & thickness in place (e.g. on card resize) without restarting the sweep.
    pub fn set_rect(&self, r: Rect, stroke: f32) -> Result<()> {
        self.stroke.set(stroke);
        let (off, size, center, rad) = Self::geometry_metrics(r, stroke);
        self.visual.SetOffset(off)?;
        self.visual.SetSize(size)?;
        self.bg.SetCenter(center)?;
        self.bg.SetRadius(rad)?;
        self.arc.SetCenter(center)?;
        self.arc.SetRadius(rad)?;
        self.shape.SetCenterPoint(center)?;
        self.track.SetStrokeThickness(stroke)?;
        if self.value.get() > 0.001 {
            self.shape.SetStrokeThickness(stroke)?;
        }
        Ok(())
    }

    pub fn value(&self) -> f32 {
        self.value.get()
    }

    /// Sweep smoothly from `0.0 -> target` on panel open (e.g. `Motion::ring_load()` `460 ms`)
    /// with optional stagger `delay` (waits cleanly at 0% until its card bounces in!).
    pub fn load(&self, target: f32, time: Duration, delay: Duration) -> Result<()> {
        let to = target.clamp(0.0, 1.0);
        self.value.set(to);
        put(&self.arc, h!("TrimStart"), 0.0)?;
        if to <= 0.001 {
            self.shape.SetStrokeThickness(0.0)?;
            return put(&self.arc, h!("TrimEnd"), 0.0);
        }
        self.shape.SetStrokeThickness(self.stroke.get())?;
        if time.is_zero() {
            return put(&self.arc, h!("TrimEnd"), to);
        }
        let c = self.arc.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, 0.0)?;
        a.InsertKeyFrameWithEasingFunction(1.0, to, &crate::glass::ease(&c)?)?;
        a.SetDuration(span(time))?;
        if !delay.is_zero() {
            a.SetDelayTime(span(delay))?;
            a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
        }
        self.arc.StartAnimation(h!("TrimEnd"), &a)
    }

    /// Smoothly glide from the live value to a fresh live telemetry reading without resetting to 0.
    pub fn update(&self, target: f32, spring: Option<Spring>, fallback_time: Duration) -> Result<()> {
        let to = target.clamp(0.0, 1.0);
        let prev = self.value.replace(to);
        if (prev - to).abs() < 0.002 {
            return Ok(());
        }
        put(&self.arc, h!("TrimStart"), 0.0)?;
        if to <= 0.001 {
            self.shape.SetStrokeThickness(0.0)?;
            return put(&self.arc, h!("TrimEnd"), 0.0);
        }
        self.shape.SetStrokeThickness(self.stroke.get())?;
        if spring.is_some() {
            return go(&self.arc, h!("TrimEnd"), None, to, spring, Duration::ZERO);
        }
        if fallback_time.is_zero() {
            return put(&self.arc, h!("TrimEnd"), to);
        }
        let c = self.arc.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1.0, to, &crate::glass::ease(&c)?)?;
        a.SetDuration(span(fallback_time))?;
        self.arc.StartAnimation(h!("TrimEnd"), &a)
    }
}

/// Material 3 Expressive wavy linear progress bar animated 100% on Windows DirectComposition GPU
/// (0% CPU frame loops, single tiny repeating wave tile, stops immediately when hidden/paused/complete).
///
/// Supports BOTH:
/// - **Determinate mode (`value` in `0.0..=1.0`, `indeterminate == false`)**: bold sinusoidal active
///   wave (`wavelength = 26 DIP`, `amplitude ~ 3.4 DIP`, `4.6 DIP` stroke) smoothly flowing forward
///   left-to-right (`-wl -> 0.0` linear forever, uninterrupted across progress updates) inside a
///   spring-animated `InsetClip` `[0..progress]`, separated by a crisp `6 DIP` gap from the
///   `4.4 DIP` rounded remaining track + M3 end-stop dot.
/// - **Indeterminate mode (`value < 0.0` or `set_indeterminate(true)`)**: pure-GPU Material 3
///   Expressive traveling wavy capsule sweeping continuously left-to-right across the full bar
///   (expanding & contracting smoothly via `LeftInset`/`RightInset` keyframes, 0% CPU, stops
///   immediately when hidden or `moving == false`).
pub struct WavyBar {
    pub visual: ContainerVisual,
    props: CompositionPropertySet,
    wave_clip: ContainerVisual,
    clip: InsetClip,
    caps_vis: ShapeVisual,
    start_cap_shape: CompositionSpriteShape,
    end_cap_shape: CompositionSpriteShape,
    wave_tile: Layer,
    wave_flat: ShapeVisual,
    wave_flat_shape: CompositionSpriteShape,
    track_vis: ShapeVisual,
    track_shape: CompositionSpriteShape,
    dot_shape: CompositionSpriteShape,
    scale_dpi: Cell<f32>,
    width: Cell<f32>,
    height: Cell<f32>,
    value: Cell<f32>,
    indeterminate: Cell<bool>,
    active_col: Cell<Color>,
    moving: Cell<bool>,
    wave_running: Cell<bool>,
    indet_running: Cell<bool>,
}

impl WavyBar {
    const WAVELENGTH_DIP: f32 = 26.0;
    const STROKE_DIP: f32 = 4.6;
    const TRACK_STROKE_DIP: f32 = 4.4;
    const AMP_DIP: f32 = 3.4;
    const GAP_DIP: f32 = 6.0;

    fn metrics(h: f32, scale_dpi: f32) -> (f32, f32, f32, f32, f32) {
        let wl = (Self::WAVELENGTH_DIP * scale_dpi).round().max(14.0);
        let stroke = (Self::STROKE_DIP * scale_dpi).min((h * 0.42).max(3.6 * scale_dpi));
        let track_s = (Self::TRACK_STROKE_DIP * scale_dpi).min(stroke);
        let max_amp = ((h - stroke) * 0.48).max(0.0);
        let amp = (Self::AMP_DIP * scale_dpi).min(max_amp).max((1.5 * scale_dpi).min(max_amp));
        let gap = Self::GAP_DIP * scale_dpi + stroke * 0.5;
        (wl, stroke, track_s, amp, gap)
    }

    fn paint_wave_tile(tile: &Layer, width_px: f32, h_px: f32, scale_dpi: f32, col: Color) -> Result<f32> {
        let (wl, stroke, _, amp, _) = Self::metrics(h_px, scale_dpi);
        // Paint enough seamless wavelengths to cover the visible width + 2 full extra cycles so
        // forward rightward travel (`-wl -> 0.0`) always covers `[0..width_px]` with zero seam!
        let cycles = ((width_px / wl).ceil() as usize + 3).clamp(4, 48);
        let tile_w = wl * cycles as f32;
        let cy = h_px * 0.5;
        tile.paint(tile_w, h_px, 1.0, |p| {
            let steps = cycles * 20;
            let mut pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let x = tile_w * (i as f32 / steps as f32);
                let y = cy + amp * (x / wl * std::f32::consts::TAU).sin();
                pts.push((x, y));
            }
            p.polyline(&pts, stroke, col, false);
        })?;
        Ok(wl)
    }

    fn bind_determinate_clip(&self) -> Result<()> {
        let c = self.clip.Compositor()?;
        self.clip.StopAnimation(h!("LeftInset"))?;
        self.clip.StopAnimation(h!("RightInset"))?;
        self.props.StopAnimation(h!("il"))?;
        self.props.StopAnimation(h!("ir"))?;
        put(&self.props, h!("il"), 0.0)?;
        put(&self.props, h!("ir"), 0.0)?;
        let left = c.CreateExpressionAnimationWithExpression(h!("p.r"))?;
        left.SetReferenceParameter(h!("p"), &self.props)?;
        let right = c.CreateExpressionAnimationWithExpression(h!("Max(p.r, p.w - Max(p.r, p.w * p.v - p.r))"))?;
        right.SetReferenceParameter(h!("p"), &self.props)?;
        self.clip.StartAnimation(h!("LeftInset"), &left)?;
        self.clip.StartAnimation(h!("RightInset"), &right)
    }

    fn bind_indeterminate_clip(&self) -> Result<()> {
        let c = self.clip.Compositor()?;
        self.clip.StopAnimation(h!("LeftInset"))?;
        self.clip.StopAnimation(h!("RightInset"))?;
        let left = c.CreateExpressionAnimationWithExpression(h!("Min(p.w - p.r, p.il + p.r)"))?;
        left.SetReferenceParameter(h!("p"), &self.props)?;
        let right = c.CreateExpressionAnimationWithExpression(h!("Max(p.r, p.w - Max(p.il + p.r, p.ir - p.r))"))?;
        right.SetReferenceParameter(h!("p"), &self.props)?;
        self.clip.StartAnimation(h!("LeftInset"), &left)?;
        self.clip.StartAnimation(h!("RightInset"), &right)
    }

    fn start_wave_flow(&self) -> Result<()> {
        if self.wave_running.replace(true) {
            return Ok(());
        }
        let (wl, _, _, _, _) = Self::metrics(self.height.get(), self.scale_dpi.get());
        let c = self.wave_tile.visual.Compositor()?;
        let linear = c.CreateLinearEasingFunction()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        // Forward rightward flow (`-wl -> 0.0`): crests visibly advance left-to-right!
        a.InsertKeyFrame(0.0, -wl)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 0.0, &linear)?;
        a.SetDuration(span(Duration::from_millis(820)))?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        self.wave_tile.visual.StartAnimation(h!("Offset.X"), &a)
    }

    fn stop_wave_flow(&self) -> Result<()> {
        if !self.wave_running.replace(false) {
            return Ok(());
        }
        self.wave_tile.visual.StopAnimation(h!("Offset.X"))?;
        put(&self.wave_tile.visual, h!("Offset.X"), 0.0)
    }

    fn start_indeterminate_sweep(&self) -> Result<()> {
        if self.indet_running.replace(true) {
            return Ok(());
        }
        let w = self.width.get();
        let c = self.props.Compositor()?;
        let dur = span(Duration::from_millis(1450));
        // Classic Material 3 Expressive asymmetric sweep: head (`ir`) accelerates ahead while tail
        // (`il`) catches up, producing a living traveling wavy capsule with rounded caps at 0% CPU.
        let head_ease = c.CreateCubicBezierEasingFunction(v2(0.20, 0.0), v2(0.38, 0.90))?;
        let tail_ease = c.CreateCubicBezierEasingFunction(v2(0.45, 0.0), v2(0.20, 1.0))?;

        let ir = c.CreateScalarKeyFrameAnimation()?;
        ir.InsertKeyFrame(0.0, 0.0)?;
        ir.InsertKeyFrameWithEasingFunction(0.55, w, &head_ease)?;
        ir.InsertKeyFrame(1.0, w)?;
        ir.SetDuration(dur)?;
        ir.SetIterationBehavior(AnimationIterationBehavior::Forever)?;

        let il = c.CreateScalarKeyFrameAnimation()?;
        il.InsertKeyFrame(0.0, 0.0)?;
        il.InsertKeyFrame(0.22, 0.0)?;
        il.InsertKeyFrameWithEasingFunction(0.92, w, &tail_ease)?;
        il.InsertKeyFrame(1.0, w)?;
        il.SetDuration(dur)?;
        il.SetIterationBehavior(AnimationIterationBehavior::Forever)?;

        // Show full subtle background track behind the traveling wavy capsule (`indet = 1.0`).
        put(&self.props, h!("indet"), 1.0)?;
        self.bind_indeterminate_clip()?;
        self.props.StartAnimation(h!("ir"), &ir)?;
        self.props.StartAnimation(h!("il"), &il)
    }

    fn stop_indeterminate_sweep(&self) -> Result<()> {
        if !self.indet_running.replace(false) {
            return Ok(());
        }
        put(&self.props, h!("indet"), 0.0)?;
        self.bind_determinate_clip()
    }

    fn sync_motion(&self) -> Result<()> {
        let indet = self.indeterminate.get();
        let v = self.value.get();
        let moving = self.moving.get();
        if indet {
            if moving {
                self.wave_flat.SetIsVisible(false)?;
                self.wave_clip.SetIsVisible(true)?;
                self.caps_vis.SetIsVisible(true)?;
                self.start_wave_flow()?;
                self.start_indeterminate_sweep()
            } else {
                self.stop_indeterminate_sweep()?;
                self.stop_wave_flow()?;
                // Calm resting bar when indeterminate is paused or reduced motion is active.
                put(&self.props, h!("indet"), 1.0)?;
                self.wave_flat.SetIsVisible(false)?;
                self.wave_clip.SetIsVisible(false)?;
                self.caps_vis.SetIsVisible(false)
            }
        } else {
            self.stop_indeterminate_sweep()?;
            let should_wave = moving && v > 0.004 && v < 0.996;
            self.wave_flat.SetIsVisible(!should_wave)?;
            self.wave_clip.SetIsVisible(should_wave)?;
            self.caps_vis.SetIsVisible(should_wave)?;
            if should_wave {
                self.start_wave_flow()
            } else {
                self.stop_wave_flow()
            }
        }
    }

    /// Create a new GPU-animated Material 3 Expressive wavy progress bar at physical pixel rect `r`.
    /// Pass `value < 0.0` (or call `set_indeterminate(true)`) for true M3 indeterminate traveling
    /// wave mode; pass `0.0..=1.0` for determinate progress. Call `set_active(false)` whenever the
    /// bar is hidden, paused, or reduced motion is enabled (0% GPU/CPU wakeups).
    pub fn new(gfx: &Rc<Gfx>, r: Rect, scale_dpi: f32, value: f32, active_col: Color, track_col: Color) -> Result<WavyBar> {
        let c = &gfx.compositor;
        let k = scale_dpi.clamp(1.0, 3.0);
        let w = r.w.max(8.0);
        // Ensure tall enough visual bounds for the bold 4.6 DIP stroke + 3.4 DIP wave amplitude
        // (~12.4 DIP total wave height), centered cleanly over `r` without vertical clipping!
        let min_h = (13.0 * k).ceil();
        let h = r.h.max(min_h);
        let y_off = r.y - (h - r.h) * 0.5;
        let indet = value < 0.0;
        let v = if indet { 0.0 } else { value.clamp(0.0, 1.0) };
        let (wl, stroke, track_s, amp, gap) = Self::metrics(h, k);
        let r_cap = stroke * 0.5;

        let visual = c.CreateContainerVisual()?;
        visual.SetOffset(v3(r.x, y_off))?;
        visual.SetSize(v2(w, h))?;

        let props = c.CreatePropertySet()?;
        props.InsertScalar(h!("v"), v)?;
        props.InsertScalar(h!("w"), w)?;
        props.InsertScalar(h!("h"), h)?;
        props.InsertScalar(h!("s"), stroke)?;
        props.InsertScalar(h!("ts"), track_s)?;
        props.InsertScalar(h!("gap"), gap)?;
        props.InsertScalar(h!("wl"), wl)?;
        props.InsertScalar(h!("amp"), amp)?;
        props.InsertScalar(h!("r"), r_cap)?;
        props.InsertScalar(h!("il"), 0.0)?;
        props.InsertScalar(h!("ir"), 0.0)?;
        props.InsertScalar(h!("indet"), if indet { 1.0 } else { 0.0 })?;

        let expr = |e: &str| -> Result<ExpressionAnimation> {
            let ex = c.CreateExpressionAnimationWithExpression(&HSTRING::from(e))?;
            ex.SetReferenceParameter(h!("p"), &props)?;
            Ok(ex)
        };

        // Remaining straight rounded track + subtle M3 end-stop dot (expression-driven).
        let track_vis = c.CreateShapeVisual()?;
        track_vis.SetSize(v2(w, h))?;

        let track_geo = c.CreateRoundedRectangleGeometry()?;
        track_geo.StartAnimation(h!("CornerRadius"), &expr("Vector2(p.ts * 0.5, p.ts * 0.5)")?)?;
        let tx = "(p.indet > 0.5 || p.v <= 0.004) ? 0 : Min(p.w, p.w * p.v + p.gap)";
        track_geo.StartAnimation(h!("Offset"), &expr(&format!("Vector2({tx}, (p.h - p.ts) * 0.5)"))?)?;
        track_geo.StartAnimation(h!("Size"), &expr(&format!("Vector2(Max(0, p.w - ({tx})), p.ts)"))?)?;
        let track_shape = c.CreateSpriteShapeWithGeometry(&track_geo)?;
        track_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(track_col))?)?;

        let dot_geo = c.CreateEllipseGeometry()?;
        dot_geo.StartAnimation(h!("Center"), &expr("Vector2(Max(p.ts * 0.5, p.w - p.ts * 0.5), p.h * 0.5)")?)?;
        dot_geo.StartAnimation(h!("Radius"), &expr("(p.indet < 0.5 && p.v < 0.992) ? Vector2(p.ts * 0.5, p.ts * 0.5) : Vector2(0, 0)")?)?;
        let dot_shape = c.CreateSpriteShapeWithGeometry(&dot_geo)?;
        dot_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(active_col.alpha(active_col.a * 0.9)))?)?;

        track_vis.Shapes()?.Append(&track_shape)?;
        track_vis.Shapes()?.Append(&dot_shape)?;
        visual.Children()?.InsertAtTop(&track_vis)?;

        // Flat straight fallback active bar (shown when paused / 100% / reduced motion).
        let wave_flat = c.CreateShapeVisual()?;
        wave_flat.SetSize(v2(w, h))?;
        let flat_geo = c.CreateRoundedRectangleGeometry()?;
        flat_geo.StartAnimation(h!("CornerRadius"), &expr("Vector2(p.s * 0.5, p.s * 0.5)")?)?;
        flat_geo.StartAnimation(h!("Offset"), &expr("Vector2(0, (p.h - p.s) * 0.5)")?)?;
        flat_geo.StartAnimation(h!("Size"), &expr("Vector2(Clamp(p.w * p.v, 0, p.w), p.s)")?)?;
        let wave_flat_shape = c.CreateSpriteShapeWithGeometry(&flat_geo)?;
        wave_flat_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(active_col))?)?;
        wave_flat.Shapes()?.Append(&wave_flat_shape)?;
        wave_flat.SetIsVisible(!indet)?;
        visual.Children()?.InsertAtTop(&wave_flat)?;

        // Clipped wavy active container (`InsetClip` dynamically masks `[0..p.w * p.v]` in determinate
        // mode, or sweeps left-to-right in indeterminate mode).
        let wave_clip = c.CreateContainerVisual()?;
        wave_clip.SetSize(v2(w, h))?;
        let clip = c.CreateInsetClip()?;
        wave_clip.SetClip(&clip)?;
        wave_clip.SetIsVisible(false)?;

        let wave_tile = gfx.layer()?;
        let _ = Self::paint_wave_tile(&wave_tile, w, h, k, active_col)?;
        put(&wave_tile.visual, h!("Offset.X"), 0.0)?;
        wave_clip.Children()?.InsertAtTop(&wave_tile.visual)?;
        visual.Children()?.InsertAtTop(&wave_clip)?;

        // Rounded start & end caps locked strictly to `wave_tile.visual.Offset.X` via `Sin(...)`
        // so clipped sine wave tails are always crisp rounded capsules, never flat vertical chops.
        let caps_vis = c.CreateShapeVisual()?;
        caps_vis.SetSize(v2(w, h))?;
        caps_vis.SetIsVisible(false)?;
        let active_brush = c.CreateColorBrushWithColor(ui_color(active_col))?;
        let cap_expr = |e: &str| -> Result<ExpressionAnimation> {
            let ex = c.CreateExpressionAnimationWithExpression(&HSTRING::from(e))?;
            ex.SetReferenceParameter(h!("p"), &props)?;
            ex.SetReferenceParameter(h!("tile"), &wave_tile.visual)?;
            Ok(ex)
        };
        let cap_rad = "((p.indet > 0.5) ? (p.ir - p.il > 1.5) : (p.w * p.v > 1.0)) ? Vector2(p.r, p.r) : Vector2(0, 0)";
        let sx = "(p.indet > 0.5) ? Min(p.w - p.r, p.il + p.r) : p.r";
        let ex = "(p.indet > 0.5) ? Min(p.w - p.r, Max(p.il + p.r, p.ir - p.r)) : Max(p.r, Min(p.w - p.r, p.w * p.v - p.r))";

        let start_cap_geo = c.CreateEllipseGeometry()?;
        start_cap_geo.StartAnimation(
            h!("Center"),
            &cap_expr(&format!("Vector2({sx}, p.h * 0.5 + p.amp * Sin((({sx} - tile.Offset.X) / p.wl) * 6.2831853))"))?,
        )?;
        start_cap_geo.StartAnimation(h!("Radius"), &expr(cap_rad)?)?;
        let start_cap_shape = c.CreateSpriteShapeWithGeometry(&start_cap_geo)?;
        start_cap_shape.SetFillBrush(&active_brush)?;

        let end_cap_geo = c.CreateEllipseGeometry()?;
        end_cap_geo.StartAnimation(
            h!("Center"),
            &cap_expr(&format!("Vector2({ex}, p.h * 0.5 + p.amp * Sin((({ex} - tile.Offset.X) / p.wl) * 6.2831853))"))?,
        )?;
        end_cap_geo.StartAnimation(h!("Radius"), &expr(cap_rad)?)?;
        let end_cap_shape = c.CreateSpriteShapeWithGeometry(&end_cap_geo)?;
        end_cap_shape.SetFillBrush(&active_brush)?;

        caps_vis.Shapes()?.Append(&start_cap_shape)?;
        caps_vis.Shapes()?.Append(&end_cap_shape)?;
        visual.Children()?.InsertAtTop(&caps_vis)?;

        let bar = WavyBar {
            visual,
            props,
            wave_clip,
            clip,
            caps_vis,
            start_cap_shape,
            end_cap_shape,
            wave_tile,
            wave_flat,
            wave_flat_shape,
            track_vis,
            track_shape,
            dot_shape,
            scale_dpi: Cell::new(k),
            width: Cell::new(w),
            height: Cell::new(h),
            value: Cell::new(v),
            indeterminate: Cell::new(indet),
            active_col: Cell::new(active_col),
            moving: Cell::new(false),
            wave_running: Cell::new(false),
            indet_running: Cell::new(false),
        };
        bar.bind_determinate_clip()?;
        Ok(bar)
    }

    pub fn value(&self) -> f32 {
        self.value.get()
    }

    pub fn is_indeterminate(&self) -> bool {
        self.indeterminate.get()
    }

    pub fn is_moving(&self) -> bool {
        self.wave_running.get()
    }

    /// Update active & track colours (re-paints the tiny wave tile only if `active_col` changed).
    pub fn color(&self, gfx: &Gfx, active_col: Color, track_col: Color) -> Result<()> {
        let c = &gfx.compositor;
        let active_brush = c.CreateColorBrushWithColor(ui_color(active_col))?;
        self.track_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(track_col))?)?;
        self.dot_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(active_col.alpha(active_col.a * 0.9)))?)?;
        self.wave_flat_shape.SetFillBrush(&active_brush)?;
        self.start_cap_shape.SetFillBrush(&active_brush)?;
        self.end_cap_shape.SetFillBrush(&active_brush)?;
        if self.active_col.replace(active_col) != active_col {
            let _ = Self::paint_wave_tile(&self.wave_tile, self.width.get(), self.height.get(), self.scale_dpi.get(), active_col)?;
        }
        Ok(())
    }

    /// Reposition/resize in place without interrupting the running wave flow unless dimensions
    /// actually changed significantly.
    pub fn set_rect(&self, r: Rect, scale_dpi: f32) -> Result<()> {
        let k = scale_dpi.clamp(1.0, 3.0);
        let w = r.w.max(8.0);
        let min_h = (13.0 * k).ceil();
        let h = r.h.max(min_h);
        let y_off = r.y - (h - r.h) * 0.5;
        let (wl, stroke, track_s, amp, gap) = Self::metrics(h, k);
        let r_cap = stroke * 0.5;
        let need_repaint = (self.width.get() - w).abs() > 8.0 || (self.height.get() - h).abs() > 0.5 || (self.scale_dpi.get() - k).abs() > 0.01;
        let width_changed = (self.width.get() - w).abs() > 1.0;
        self.width.set(w);
        self.height.set(h);
        self.scale_dpi.set(k);
        self.visual.SetOffset(v3(r.x, y_off))?;
        self.visual.SetSize(v2(w, h))?;
        self.track_vis.SetSize(v2(w, h))?;
        self.wave_flat.SetSize(v2(w, h))?;
        self.wave_clip.SetSize(v2(w, h))?;
        self.caps_vis.SetSize(v2(w, h))?;
        self.props.InsertScalar(h!("w"), w)?;
        self.props.InsertScalar(h!("h"), h)?;
        self.props.InsertScalar(h!("s"), stroke)?;
        self.props.InsertScalar(h!("ts"), track_s)?;
        self.props.InsertScalar(h!("gap"), gap)?;
        self.props.InsertScalar(h!("wl"), wl)?;
        self.props.InsertScalar(h!("amp"), amp)?;
        self.props.InsertScalar(h!("r"), r_cap)?;
        if need_repaint {
            let _ = Self::paint_wave_tile(&self.wave_tile, w, h, k, self.active_col.get())?;
            if self.wave_running.get() {
                self.stop_wave_flow()?;
                self.start_wave_flow()?;
            }
        }
        if width_changed && self.indet_running.get() {
            self.indet_running.set(false);
            self.start_indeterminate_sweep()?;
        }
        Ok(())
    }

    /// Switch between determinate (`false`) and true M3 Expressive indeterminate traveling wave
    /// (`true`) without interrupting forward wave travel.
    pub fn set_indeterminate(&self, indeterminate: bool) -> Result<()> {
        if self.indeterminate.replace(indeterminate) == indeterminate {
            return Ok(());
        }
        self.sync_motion()
    }

    /// Smoothly glide determinate progress (`0.0..=1.0`) on `spring` (or enter indeterminate mode
    /// automatically when `value < 0.0`) WITHOUT ever restarting or jittering the running wave!
    pub fn set(&self, value: f32, spring: Option<Spring>) -> Result<()> {
        if value < 0.0 {
            self.indeterminate.set(true);
            return self.sync_motion();
        }
        let was_indet = self.indeterminate.replace(false);
        let v = value.clamp(0.0, 1.0);
        let prev = self.value.replace(v);
        if was_indet || (prev - v).abs() > 0.0005 || spring.is_none() {
            go(&self.props, h!("v"), None, v, spring, Duration::ZERO)?;
        }
        self.sync_motion()
    }

    /// Enable or pause the zero-CPU GPU wave motion.
    /// Pass `moving = false` whenever the progress bar is hidden, paused, or reduced motion is on —
    /// stops all repeating DirectComposition keyframes immediately (0% resource use) and flattens
    /// cleanly to a crisp rounded straight progress bar!
    pub fn set_active(&self, moving: bool) -> Result<()> {
        self.moving.set(moving);
        self.sync_motion()
    }

    /// Release the tiny Direct2D wave tile and stop all GPU animations immediately.
    pub fn release(&self) {
        let _ = self.wave_tile.visual.StopAnimation(h!("Offset.X"));
        let _ = self.clip.StopAnimation(h!("LeftInset"));
        let _ = self.clip.StopAnimation(h!("RightInset"));
        let _ = self.props.StopAnimation(h!("il"));
        let _ = self.props.StopAnimation(h!("ir"));
        self.moving.set(false);
        self.wave_running.set(false);
        self.indet_running.set(false);
        self.wave_tile.release();
    }
}

impl Drop for WavyBar {
    fn drop(&mut self) {
        self.release();
    }
}

/// A proportional colored category slice inside `draw_storage_dot_matrix`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MatrixSegment {
    /// Share of the full storage capacity in `0.0..=1.0`.
    pub frac: f32,
    /// Category accent color.
    pub color: Color,
}

#[inline]
fn matrix_hash(col: u32, row: u32, seg: u32) -> f32 {
    let mut x = col
        .wrapping_mul(0x9e37_79b9)
        ^ row.wrapping_mul(0x85eb_ca6b)
        ^ seg.wrapping_mul(0xc2b2_ae35);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    (x & 0x00ff_ffff) as f32 / 16_777_216.0
}

/// Render a glowing dot-matrix storage division bar inside `r`:
/// - Deep rounded obsidian (or porcelain in Light mode) capsule (`rx = 12 DIP`, hairline border).
/// - Proportional horizontal bands separated by crisp `2 DIP` channels, each painted with a subtle
///   color-tinted ambient glow and an 8-row grid of crisp `3×3 DIP` micro-squares (`2 DIP` gaps)
///   with deterministic pseudo-random luminance density (bright illuminated, mid-lit, and dimmed).
/// - Remaining free space tail rendered as faint dimmed neutral dots.
/// - `reveal` in `0.0..=1.0` sweeps cleanly left-to-right with per-column wave easing and a subtle
///   sparkle bloom right along the advancing illumination wave front!
pub fn draw_storage_dot_matrix(
    p: &crate::painter::Painter,
    r: Rect,
    segments: &[MatrixSegment],
    reveal: f32,
    dark: bool,
) {
    use lumo_shapes::color::rgb;
    if r.w <= 12.0 || r.h <= 12.0 || !p.sees(r) {
        return;
    }
    let rad = 12.0f32.min(r.h * 0.5).min(r.w * 0.5);
    let shell_bg = if dark { rgb(0x06070a) } else { rgb(0xe8edf5) };
    let shell_rim = if dark { Color::WHITE.alpha(0.085) } else { Color::BLACK.alpha(0.09) };
    p.fill(r, rad, shell_bg);
    p.stroke(r, rad, 1.0, shell_rim);

    let inner = r.inset(6.0, 5.0);
    if inner.w <= 6.0 || inner.h <= 6.0 {
        return;
    }

    // Clip cleanly inside the rounded inner well so edge bands respect the capsule contour.
    let inner_rad = (rad - 4.0).max(4.0);
    let reveal = reveal.clamp(0.0, 1.0);

    // Build proportional horizontal bands with crisp 2 DIP dark channels between categories.
    const CHAN_GAP: f32 = 2.0;
    const MIN_BAND_W: f32 = 7.0;
    let valid: Vec<MatrixSegment> = segments
        .iter()
        .copied()
        .filter(|s| s.frac.is_finite() && s.frac > 0.001)
        .collect();
    let total_used: f32 = valid.iter().map(|s| s.frac).sum::<f32>().min(1.0);
    let total_gaps = if valid.is_empty() { 0.0 } else { valid.len() as f32 * CHAN_GAP };
    let avail_w = (inner.w - total_gaps).max(0.0);

    let mut bands: Vec<(f32, f32, Color, bool, u32)> = Vec::with_capacity(valid.len() + 1);
    let mut cursor = inner.x;
    let used_budget = avail_w * total_used;
    let scale_down = if total_used > 0.001 {
        let raw_sum: f32 = valid.iter().map(|s| (avail_w * s.frac).max(MIN_BAND_W)).sum();
        if raw_sum > used_budget && raw_sum > 0.0 {
            used_budget / raw_sum
        } else {
            1.0
        }
    } else {
        1.0
    };

    for (i, seg) in valid.iter().enumerate() {
        let w = ((avail_w * seg.frac).max(MIN_BAND_W) * scale_down).max(4.0);
        let x1 = (cursor + w).min(inner.right());
        if x1 > cursor + 1.0 {
            bands.push((cursor, x1, seg.color, true, i as u32 + 1));
            cursor = x1 + CHAN_GAP;
        }
    }

    // Remaining free-space tail rendered as calm dimmed neutral dots.
    if cursor < inner.right() - 2.0 {
        let free_col = if dark { rgb(0x6e7382) } else { rgb(0x7c8698) };
        bands.push((cursor, inner.right(), free_col, false, 0));
    }

    // Dot-matrix geometry: 8 rows (scales gracefully if height is compact), crisp 3x3 DIP micro-squares with 2 DIP gaps.
    let rows = if inner.h >= 38.0 {
        8usize
    } else {
        ((inner.h / 5.0).floor() as usize).clamp(3, 8)
    };
    let pitch_y = inner.h / rows as f32;
    let dot_h = (pitch_y - 2.0).clamp(2.0, 3.4);
    let dot_w = 3.0f32.min(dot_h.max(2.6));
    let pitch_x = dot_w + 2.0; // 5.0 DIP column pitch (3 DIP square + 2 DIP gap)
    let dot_rad = 0.75;

    for (x0, x1, col, is_used, seg_id) in bands {
        let bw = x1 - x0;
        if bw <= 1.0 {
            continue;
        }
        let band_r = rect(x0, inner.y, bw, inner.h);
        // First & last bands adopt a subtle corner radius; interior bands stay razor-crisp rectangular channels.
        let band_rad = if (x0 - inner.x).abs() < 1.0 && (x1 - inner.right()).abs() < 1.0 {
            inner_rad
        } else {
            2.0
        };

        // Subtle ambient bottom-left color-tinted gradient glow behind used category bands
        if is_used && reveal > 0.001 {
            let band_center_u = (((x0 + x1) * 0.5 - inner.x) / inner.w).clamp(0.0, 1.0);
            let glow_vis = ((reveal * 1.18 - band_center_u * 0.92) / 0.24).clamp(0.0, 1.0);
            if glow_vis > 0.005 {
                let top_a = (if dark { 0.08 } else { 0.06 }) * glow_vis;
                let bot_a = (if dark { 0.26 } else { 0.17 }) * glow_vis;
                p.fill_gradient(
                    band_r,
                    band_rad,
                    &[(0.0, col.alpha(top_a)), (1.0, col.alpha(bot_a))],
                    false,
                );
            }
        }

        // Paint crisp 3x3 DIP micro-squares inside this band
        let pad_x = 1.5;
        let usable_w = (bw - pad_x * 2.0).max(dot_w);
        let cols = ((usable_w + 2.0) / pitch_x).floor().max(1.0) as usize;
        let span_x = (cols as f32 - 1.0) * pitch_x + dot_w;
        let start_x = x0 + (bw - span_x) * 0.5;

        for c in 0..cols {
            let dx = start_x + c as f32 * pitch_x;
            let global_col = ((dx - inner.x) / pitch_x).round().max(0.0) as u32;
            let norm_x = ((dx - inner.x) / inner.w).clamp(0.0, 1.0);

            // Smooth left-to-right wave reveal with subtle leading-edge sparkle bloom
            let wave_head = reveal * 1.18;
            let col_t = if reveal >= 0.999 {
                1.0
            } else {
                let raw = ((wave_head - norm_x) / 0.18).clamp(0.0, 1.0);
                // Silky cubic ease-out per column so 60–120Hz sweeps look liquid
                let inv = 1.0 - raw;
                1.0 - inv * inv * inv
            };
            if col_t <= 0.004 {
                continue;
            }
            // Crisp luminous sparkle crest gliding right along the sweep front (`0.0 < reveal < 0.999`)
            let bloom = if reveal > 0.002 && reveal < 0.999 {
                let dist = (wave_head - 0.065 - norm_x).abs();
                let env = (1.0 - (dist / 0.095).min(1.0)).powi(2);
                // Fade the bloom out smoothly as reveal approaches 1.0 so the final settle has zero pop!
                let settle_fade = ((1.0 - reveal) / 0.10).clamp(0.0, 1.0);
                env * 0.48 * settle_fade
            } else {
                0.0
            };

            for row in 0..rows {
                let dy = inner.y + row as f32 * pitch_y + (pitch_y - dot_h) * 0.5;
                let h = matrix_hash(global_col, row as u32, seg_id);
                let (alpha, boost) = if is_used {
                    // Authentic 3-tier digital density (matches reference: bright sparks, mid-lit, faint sleepers)
                    if h > 0.72 {
                        (if dark { 0.98 } else { 0.94 }, 0.26)
                    } else if h > 0.36 {
                        (if dark { 0.48 } else { 0.42 }, 0.05)
                    } else {
                        (if dark { 0.16 } else { 0.13 }, 0.0)
                    }
                } else {
                    // Free space tail: calm faint neutral grid dots
                    if h > 0.68 {
                        (if dark { 0.20 } else { 0.22 }, 0.0)
                    } else if h > 0.32 {
                        (if dark { 0.10 } else { 0.12 }, 0.0)
                    } else {
                        (if dark { 0.05 } else { 0.06 }, 0.0)
                    }
                };
                let dot_col = col.mix(Color::WHITE, (boost + bloom).clamp(0.0, 0.68));
                let final_a = (alpha * col_t + bloom * 0.32 * col_t).clamp(0.0, 1.0);
                p.fill(rect(dx, dy, dot_w, dot_h), dot_rad, dot_col.alpha(final_a));
            }
        }
    }
}

/// Render a serene, expanding concentric glass halo ring around an incoming notification card
/// (Direct2D phase helper for `--render` previews and frame-driven accents).
///
/// - `r` is the notification card rect in DIPs, `rad` its corner radius, `phase` in `0.0..=1.0`
///   (where `0.0` starts flush against the card and `1.0` finishes expanded ~26 DIP outward and
///   faded to `0.0`).
/// - Draws two calm, whisper-thin concentric rounded-rectangle rings staggered by `0.28` phase
///   so incoming notifications feel refined and architectural (zero harsh neon flash).
pub fn draw_soft_pulse_ring(p: &crate::painter::Painter, r: Rect, rad: f32, phase: f32, accent: Color) {
    if r.w <= 4.0 || r.h <= 4.0 || accent.a <= 0.0 {
        return;
    }
    let t0 = phase.clamp(0.0, 1.0);
    // Two calm staggered glass rings expanding concentrically around the card silhouette
    for (delay, peak_alpha, stroke_w) in [(0.0f32, 0.34f32, 1.35f32), (0.28, 0.22, 1.05)] {
        let local = ((t0 - delay) / (1.0 - delay).max(0.01)).clamp(0.0, 1.0);
        if local <= 0.002 || local >= 0.998 {
            continue;
        }
        // Silky cubic ease-out expansion (0 -> 26 DIP outward), smooth fade-in then dissolve
        let eased = 1.0 - (1.0 - local).powi(3);
        let spread = eased * 26.0;
        let fade_in = (local / 0.14).min(1.0);
        let fade_out = (1.0 - local).powf(1.55);
        let alpha = (accent.a * peak_alpha * fade_in * fade_out).clamp(0.0, 1.0);
        if alpha <= 0.004 {
            continue;
        }
        let ring_r = rect(r.x - spread, r.y - spread, r.w + spread * 2.0, r.h + spread * 2.0);
        let ring_rad = (rad + spread * 0.72).min(ring_r.w * 0.5).min(ring_r.h * 0.5);
        p.stroke(ring_r, ring_rad, stroke_w, accent.alpha(alpha));
    }
}

/// Zero-CPU DirectComposition GPU soft expanding concentric glass halo (`SoftPulse`) for incoming
/// notification cards. Fires once per arrival (`trigger`) using compositor-only `Scale` + `Opacity`
/// keyframes on two staggered rounded-rectangle `ShapeVisual`s and stops completely when finished
/// (**0% idle GPU/CPU wakeups**).
pub struct SoftPulse {
    pub visual: ContainerVisual,
    rings: [ShapeVisual; 2],
    geos: [CompositionRoundedRectangleGeometry; 2],
    shapes: [CompositionSpriteShape; 2],
}

impl SoftPulse {
    /// Maximum outward halo spread in DIPs (visual bounds include this margin around the card).
    pub const PAD_DIP: f32 = 28.0;

    pub fn new(gfx: &Gfx) -> Result<Self> {
        let c = &gfx.compositor;
        let visual = c.CreateContainerVisual()?;
        let mut rings_v = Vec::with_capacity(2);
        let mut geos_v = Vec::with_capacity(2);
        let mut shapes_v = Vec::with_capacity(2);
        for _ in 0..2 {
            let sv = c.CreateShapeVisual()?;
            sv.SetOpacity(0.0)?;
            let geo = c.CreateRoundedRectangleGeometry()?;
            let sh = c.CreateSpriteShapeWithGeometry(&geo)?;
            sh.SetStrokeThickness(1.3)?;
            sv.Shapes()?.Append(&sh)?;
            visual.Children()?.InsertAtTop(&sv)?;
            rings_v.push(sv);
            geos_v.push(geo);
            shapes_v.push(sh);
        }
        Ok(Self {
            visual,
            rings: rings_v.try_into().expect("2 rings"),
            geos: geos_v.try_into().expect("2 geos"),
            shapes: shapes_v.try_into().expect("2 shapes"),
        })
    }

    /// Fire a serene, one-shot concentric expanding glass halo around card rect `card_px`
    /// (in physical pixels) with corner radius `rad_px` and DPI `scale`.
    /// Does nothing (0% GPU/CPU) if `reduced` is `true`.
    pub fn trigger(&self, gfx: &Gfx, card_px: Rect, rad_px: f32, scale_dpi: f32, accent: Color, reduced: bool) -> Result<()> {
        if reduced || card_px.w <= 4.0 || card_px.h <= 4.0 {
            return self.stop();
        }
        let k = scale_dpi.clamp(1.0, 3.0);
        let pad = (Self::PAD_DIP * k).round();
        let box_w = card_px.w + pad * 2.0;
        let box_h = card_px.h + pad * 2.0;
        self.visual.SetOffset(v3(card_px.x - pad, card_px.y - pad))?;
        self.visual.SetSize(v2(box_w, box_h))?;

        let c = &gfx.compositor;
        let ease = c.CreateCubicBezierEasingFunction(v2(0.16, 0.88), v2(0.32, 1.0))?;
        let target_sx = ((card_px.w + pad * 1.85) / card_px.w).clamp(1.06, 1.38);
        let target_sy = ((card_px.h + pad * 1.85) / card_px.h).clamp(1.12, 1.72);
        let corner = rad_px.clamp(0.0, card_px.w.min(card_px.h) * 0.5);

        let configs = [(0u64, 980u64, 0.36f32, 1.35 * k), (190, 1020, 0.24, 1.05 * k)];
        for (i, &(delay_ms, dur_ms, peak_a, stroke_px)) in configs.iter().enumerate() {
            let sv = &self.rings[i];
            let geo = &self.geos[i];
            let sh = &self.shapes[i];
            sv.SetSize(v2(box_w, box_h))?;
            sv.SetCenterPoint(v3(box_w * 0.5, box_h * 0.5))?;
            geo.SetOffset(v2(pad, pad))?;
            geo.SetSize(v2(card_px.w, card_px.h))?;
            geo.SetCornerRadius(v2(corner, corner))?;
            sh.SetStrokeThickness(stroke_px.max(1.0))?;
            sh.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(accent))?)?;

            let dur = span(Duration::from_millis(dur_ms));
            let delay = span(Duration::from_millis(delay_ms));

            for (prop, end_s) in [(h!("Scale.X"), target_sx), (h!("Scale.Y"), target_sy)] {
                let sc = c.CreateScalarKeyFrameAnimation()?;
                sc.InsertKeyFrame(0.0, 1.0)?;
                sc.InsertKeyFrameWithEasingFunction(1.0, end_s, &ease)?;
                sc.SetDuration(dur)?;
                if delay_ms > 0 {
                    sc.SetDelayTime(delay)?;
                    sc.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
                }
                sv.StartAnimation(prop, &sc)?;
            }

            let op = c.CreateScalarKeyFrameAnimation()?;
            op.InsertKeyFrame(0.0, 0.0)?;
            op.InsertKeyFrame(0.14, (accent.a * peak_a).clamp(0.0, 1.0))?;
            op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &ease)?;
            op.SetDuration(dur)?;
            if delay_ms > 0 {
                op.SetDelayTime(delay)?;
                op.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
            }
            sv.StartAnimation(h!("Opacity"), &op)?;
        }
        Ok(())
    }

    /// Stop both halo animations immediately and hide (`0%` GPU/CPU wakeups).
    pub fn stop(&self) -> Result<()> {
        for sv in &self.rings {
            let _ = sv.StopAnimation(h!("Scale.X"));
            let _ = sv.StopAnimation(h!("Scale.Y"));
            let _ = sv.StopAnimation(h!("Opacity"));
            put(sv, h!("Opacity"), 0.0)?;
        }
        Ok(())
    }
}

/// Dramatic GPU-composited 3-ring AirDrop shockwave + luminous card bloom ripple.
///
/// Zero idle CPU/GPU when stopped; fires entirely on the Windows Composition thread:
/// - Luminous interior + edge flash over the exact receiving surface (`0 -> 0.34 -> 0` over 560 ms).
/// - 3 staggered concentric expanding rounded-rect shockwave rings radiating outward across 54 DIP.
pub struct DropShockwave {
    pub visual: ContainerVisual,
    flash: ShapeVisual,
    flash_geo: CompositionRoundedRectangleGeometry,
    flash_shape: CompositionSpriteShape,
    rings: [ShapeVisual; 3],
    geos: [CompositionRoundedRectangleGeometry; 3],
    shapes: [CompositionSpriteShape; 3],
}

impl DropShockwave {
    pub const PAD_DIP: f32 = 54.0;

    pub fn new(gfx: &Gfx) -> Result<Self> {
        let c = &gfx.compositor;
        let visual = c.CreateContainerVisual()?;

        let flash = c.CreateShapeVisual()?;
        flash.SetOpacity(0.0)?;
        let flash_geo = c.CreateRoundedRectangleGeometry()?;
        let flash_shape = c.CreateSpriteShapeWithGeometry(&flash_geo)?;
        flash.Shapes()?.Append(&flash_shape)?;
        visual.Children()?.InsertAtTop(&flash)?;

        let mut rings_v = Vec::with_capacity(3);
        let mut geos_v = Vec::with_capacity(3);
        let mut shapes_v = Vec::with_capacity(3);
        for _ in 0..3 {
            let sv = c.CreateShapeVisual()?;
            sv.SetOpacity(0.0)?;
            let geo = c.CreateRoundedRectangleGeometry()?;
            let sh = c.CreateSpriteShapeWithGeometry(&geo)?;
            sv.Shapes()?.Append(&sh)?;
            visual.Children()?.InsertAtTop(&sv)?;
            rings_v.push(sv);
            geos_v.push(geo);
            shapes_v.push(sh);
        }
        Ok(Self {
            visual,
            flash,
            flash_geo,
            flash_shape,
            rings: rings_v.try_into().expect("3 rings"),
            geos: geos_v.try_into().expect("3 geos"),
            shapes: shapes_v.try_into().expect("3 shapes"),
        })
    }

    pub fn trigger(&self, gfx: &Gfx, card_px: Rect, rad_px: f32, scale_dpi: f32, accent: Color, reduced: bool) -> Result<()> {
        if reduced || card_px.w <= 8.0 || card_px.h <= 8.0 {
            return self.stop();
        }
        let k = scale_dpi.clamp(1.0, 3.0);
        let pad = (Self::PAD_DIP * k).round();
        let box_w = card_px.w + pad * 2.0;
        let box_h = card_px.h + pad * 2.0;
        self.visual.SetOffset(v3(card_px.x - pad, card_px.y - pad))?;
        self.visual.SetSize(v2(box_w, box_h))?;

        let c = &gfx.compositor;
        let ease = c.CreateCubicBezierEasingFunction(v2(0.12, 0.94), v2(0.24, 1.0))?;
        let corner = rad_px.clamp(0.0, card_px.w.min(card_px.h) * 0.5);

        // Luminous interior + edge flash over the receiving File Shelf / Center Pill.
        self.flash.SetSize(v2(box_w, box_h))?;
        self.flash.SetCenterPoint(v3(box_w * 0.5, box_h * 0.5))?;
        self.flash_geo.SetOffset(v2(pad, pad))?;
        self.flash_geo.SetSize(v2(card_px.w, card_px.h))?;
        self.flash_geo.SetCornerRadius(v2(corner, corner))?;
        self.flash_shape.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(accent.alpha(0.32)))?)?;
        self.flash_shape.SetStrokeThickness((2.4 * k).max(1.5))?;
        self.flash_shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(accent.alpha(0.92)))?)?;

        let f_op = c.CreateScalarKeyFrameAnimation()?;
        f_op.InsertKeyFrame(0.0, 0.0)?;
        f_op.InsertKeyFrame(0.12, 1.0)?;
        f_op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &ease)?;
        f_op.SetDuration(span(Duration::from_millis(560)))?;
        self.flash.StartAnimation(h!("Opacity"), &f_op)?;

        // 3 staggered concentric expanding shockwave rings radiating outward across the desktop.
        let aspect_boost = (card_px.w / card_px.h.max(1.0)).clamp(1.0, 2.6);
        let configs: [(u64, u64, f32, f32, f32, f32); 3] = [
            (0, 720, 0.85, 2.6 * k, 0.97, 1.32),
            (110, 860, 0.56, 1.8 * k, 0.99, 1.46),
            (220, 1020, 0.32, 1.2 * k, 1.00, 1.60),
        ];
        for (i, &(delay_ms, dur_ms, peak_a, stroke_px, start_s, end_s)) in configs.iter().enumerate() {
            let sv = &self.rings[i];
            let geo = &self.geos[i];
            let sh = &self.shapes[i];
            sv.SetSize(v2(box_w, box_h))?;
            sv.SetCenterPoint(v3(box_w * 0.5, box_h * 0.5))?;
            geo.SetOffset(v2(pad, pad))?;
            geo.SetSize(v2(card_px.w, card_px.h))?;
            geo.SetCornerRadius(v2(corner, corner))?;
            sh.SetStrokeThickness(stroke_px.max(1.0))?;
            sh.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(accent))?)?;

            let dur = span(Duration::from_millis(dur_ms));
            let delay = span(Duration::from_millis(delay_ms));
            // Keep outward ring expansion balanced around wide pills vs square panels.
            let end_sx = (1.0 + (end_s - 1.0) / aspect_boost.sqrt()).min(end_s);
            let end_sy = (1.0 + (end_s - 1.0) * aspect_boost.sqrt().min(1.55)).min(2.15);

            for (prop, target_s) in [(h!("Scale.X"), end_sx), (h!("Scale.Y"), end_sy)] {
                let sc = c.CreateScalarKeyFrameAnimation()?;
                sc.InsertKeyFrame(0.0, start_s)?;
                sc.InsertKeyFrameWithEasingFunction(1.0, target_s, &ease)?;
                sc.SetDuration(dur)?;
                if delay_ms > 0 {
                    sc.SetDelayTime(delay)?;
                    sc.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
                }
                sv.StartAnimation(prop, &sc)?;
            }

            let op = c.CreateScalarKeyFrameAnimation()?;
            op.InsertKeyFrame(0.0, 0.0)?;
            op.InsertKeyFrame(0.11, peak_a.clamp(0.0, 1.0))?;
            op.InsertKeyFrameWithEasingFunction(1.0, 0.0, &ease)?;
            op.SetDuration(dur)?;
            if delay_ms > 0 {
                op.SetDelayTime(delay)?;
                op.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
            }
            sv.StartAnimation(h!("Opacity"), &op)?;
        }
        Ok(())
    }

    pub fn stop(&self) -> Result<()> {
        let _ = self.flash.StopAnimation(h!("Opacity"));
        put(&self.flash, h!("Opacity"), 0.0)?;
        for sv in &self.rings {
            let _ = sv.StopAnimation(h!("Scale.X"));
            let _ = sv.StopAnimation(h!("Scale.Y"));
            let _ = sv.StopAnimation(h!("Opacity"));
            put(sv, h!("Opacity"), 0.0)?;
        }
        Ok(())
    }
}

/// Zero-CPU GPU-composited Do Not Disturb Moon button with smooth interior crescent fill/empty
/// animation and gentle tilt + bounce — **ZERO white background circle**.
///
/// Renders an outline crescent (`line/round/moon.svg`) paired with an interior solid crescent
/// (`fill/round/moon.svg`) clipped by a GPU `InsetClip` (`TopInset`) that sweeps smoothly upward
/// on `false -> true` (liquid crescent fill) or downward on `true -> false` (liquid drain),
/// paired with a crisp `-14° -> 0°` spring tilt and `0.88 -> 1.08 -> 1.0` micro-pop.
/// Consumes 0% idle CPU and deterministically releases both tiny `Layer`s on `Drop`.
pub struct MoonFill {
    pub visual: ContainerVisual,
    outline: Layer,
    fill: Layer,
    fill_clip: InsetClip,
    size_dip: Cell<f32>,
    scale_dpi: Cell<f32>,
    dim_col: Cell<Color>,
    active_col: Cell<Color>,
    on: Cell<bool>,
    initialized: Cell<bool>,
}

impl MoonFill {
    pub fn new(gfx: &Rc<Gfx>, size_dip: f32, scale_dpi: f32, dim_col: Color, active_col: Color, on: bool) -> Result<MoonFill> {
        let c = &gfx.compositor;
        let visual = c.CreateContainerVisual()?;
        let outline = gfx.layer()?;
        let fill = gfx.layer()?;
        let fill_clip = c.CreateInsetClip()?;
        fill.visual.SetClip(&fill_clip)?;
        visual.Children()?.InsertAtTop(&outline.visual)?;
        visual.Children()?.InsertAtTop(&fill.visual)?;

        let m = MoonFill {
            visual,
            outline,
            fill,
            fill_clip,
            size_dip: Cell::new(0.0),
            scale_dpi: Cell::new(0.0),
            dim_col: Cell::new(dim_col),
            active_col: Cell::new(active_col),
            on: Cell::new(on),
            initialized: Cell::new(false),
        };
        m.set(on, size_dip, scale_dpi, dim_col, active_col, Motion { reduced: true, ..Default::default() })?;
        Ok(m)
    }

    pub fn is_on(&self) -> bool {
        self.on.get()
    }

    /// Update state, geometry, or theme colors. When `on` flips, smoothly animates the interior
    /// crescent fill sweep (`TopInset: px <-> 0`), gentle `-14° -> 0°` spring tilt, and micro-pop.
    pub fn set(&self, on: bool, size_dip: f32, scale_dpi: f32, dim_col: Color, active_col: Color, motion: Motion) -> Result<()> {
        let s = size_dip.clamp(10.0, 64.0);
        let k = scale_dpi.clamp(1.0, 3.0);
        let px = (s * k).ceil().max(8.0);
        let first = !self.initialized.replace(true);
        let need_paint = first
            || (self.size_dip.get() - s).abs() > 0.2
            || (self.scale_dpi.get() - k).abs() > 0.01
            || self.dim_col.get() != dim_col
            || self.active_col.get() != active_col
            || self.outline.stale()
            || self.fill.stale();
        if need_paint {
            self.size_dip.set(s);
            self.scale_dpi.set(k);
            self.dim_col.set(dim_col);
            self.active_col.set(active_col);
            let icon_sz = (s * 0.62).clamp(12.0, s);
            self.outline.paint(s, s, k, |p| {
                p.icon('\u{E708}', p.area(), icon_sz, dim_col);
            })?;
            self.fill.paint(s, s, k, |p| {
                p.icon(crate::icons::glyph::MOON_FILLED, p.area(), icon_sz, active_col);
            })?;
            self.visual.SetSize(v2(px, px))?;
            self.visual.SetCenterPoint(v3(px * 0.5, px * 0.5))?;
        }
        let prev = self.on.replace(on);
        if first || motion.reduced {
            put(&self.fill_clip, h!("TopInset"), if on { 0.0 } else { px })?;
            fade(&self.fill.visual, None, if on { 1.0 } else { 0.0 }, Duration::ZERO, Duration::ZERO)?;
            fade(&self.outline.visual, None, if on { 0.0 } else { 1.0 }, Duration::ZERO, Duration::ZERO)?;
            put(&self.visual, h!("RotationAngleInDegrees"), 0.0)?;
            return scale(&self.visual, None, 1.0, None, Duration::ZERO);
        }
        if prev == on {
            if need_paint {
                put(&self.fill_clip, h!("TopInset"), if on { 0.0 } else { px })?;
            }
            return Ok(());
        }
        let sp = motion.bounce();
        let dur = motion.content_in().max(Duration::from_millis(160));
        if on {
            // Liquid crescent fill sweeps upward from bottom (TopInset: px -> 0), gentle tilt & pop!
            go(&self.fill_clip, h!("TopInset"), Some(px), 0.0, sp, Duration::ZERO)?;
            fade(&self.fill.visual, Some(0.35), 1.0, dur.mul_f32(0.75), Duration::ZERO)?;
            fade(&self.outline.visual, None, 0.0, dur, Duration::ZERO)?;
            go(&self.visual, h!("RotationAngleInDegrees"), Some(-14.0), 0.0, sp, Duration::ZERO)?;
            scale(&self.visual, Some(0.88), 1.0, sp, Duration::ZERO)?;
        } else {
            // Liquid drain downward (TopInset: 0 -> px), gentle counter-tilt back to outline!
            go(&self.fill_clip, h!("TopInset"), Some(0.0), px, motion.retreat(), Duration::ZERO)?;
            fade(&self.fill.visual, None, 0.0, dur.mul_f32(0.9), Duration::ZERO)?;
            fade(&self.outline.visual, None, 1.0, dur.mul_f32(0.75), Duration::ZERO)?;
            go(&self.visual, h!("RotationAngleInDegrees"), Some(10.0), 0.0, sp, Duration::ZERO)?;
            scale(&self.visual, Some(0.92), 1.0, sp, Duration::ZERO)?;
        }
        Ok(())
    }

    /// Release both tiny Direct2D crescent surfaces immediately.
    pub fn release(&self) {
        self.outline.release();
        self.fill.release();
    }
}

impl Drop for MoonFill {
    fn drop(&mut self) {
        self.release();
    }
}

/// Zero-CPU GPU-composited orbiting comet halo for an actively working AI icon on the AI Island.
///
/// Renders a luminous comet arc (`TrimStart = 0.0`, `TrimEnd = 0.34`, rounded caps) spinning
/// continuously (`RotationAngleInDegrees: 0 -> 360` every `1.35 s`) paired with a calm outer
/// breathing ring. Calling `set_active(false)` stops every DirectComposition animation immediately
/// (**0% idle GPU/CPU wakeups**).
pub struct AiOrbitRing {
    pub visual: ContainerVisual,
    spinner: ShapeVisual,
    halo: ShapeVisual,
    track_shape: CompositionSpriteShape,
    comet_shape: CompositionSpriteShape,
    halo_shape: CompositionSpriteShape,
    active: Cell<bool>,
}

impl AiOrbitRing {
    pub fn new(gfx: &Gfx, r: Rect, accent: Color) -> Result<AiOrbitRing> {
        let c = &gfx.compositor;
        let side = r.w.min(r.h).max(12.0);
        let pad = 3.0;
        let box_s = side + pad * 2.0;
        let center = v2(box_s * 0.5, box_s * 0.5);
        let stroke = (side * 0.095).clamp(1.7, 3.0);
        let rad = (side * 0.5 - stroke * 0.5).max(3.0);

        let visual = c.CreateContainerVisual()?;
        visual.SetOffset(v3(r.cx() - box_s * 0.5, r.cy() - box_s * 0.5))?;
        visual.SetSize(v2(box_s, box_s))?;

        // Subtle outer breathing aura ring
        let halo = c.CreateShapeVisual()?;
        halo.SetSize(v2(box_s, box_s))?;
        halo.SetCenterPoint(v3(box_s * 0.5, box_s * 0.5))?;
        halo.SetOpacity(0.0)?;
        let halo_geo = c.CreateEllipseGeometry()?;
        halo_geo.SetCenter(center)?;
        halo_geo.SetRadius(v2(rad + 1.5, rad + 1.5))?;
        let halo_shape = c.CreateSpriteShapeWithGeometry(&halo_geo)?;
        halo_shape.SetStrokeThickness(1.2)?;
        halo_shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(accent.alpha(0.32)))?)?;
        halo.Shapes()?.Append(&halo_shape)?;
        visual.Children()?.InsertAtTop(&halo)?;

        // Spinning luminous comet arc + faint full track
        let spinner = c.CreateShapeVisual()?;
        spinner.SetSize(v2(box_s, box_s))?;
        spinner.SetCenterPoint(v3(box_s * 0.5, box_s * 0.5))?;
        spinner.SetOpacity(0.0)?;

        let track_geo = c.CreateEllipseGeometry()?;
        track_geo.SetCenter(center)?;
        track_geo.SetRadius(v2(rad, rad))?;
        let track_shape = c.CreateSpriteShapeWithGeometry(&track_geo)?;
        track_shape.SetStrokeThickness(stroke * 0.78)?;
        track_shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(accent.alpha(0.18)))?)?;
        spinner.Shapes()?.Append(&track_shape)?;

        let comet_geo = c.CreateEllipseGeometry()?;
        comet_geo.SetCenter(center)?;
        comet_geo.SetRadius(v2(rad, rad))?;
        comet_geo.SetTrimStart(0.0)?;
        comet_geo.SetTrimEnd(0.34)?;
        let comet_shape = c.CreateSpriteShapeWithGeometry(&comet_geo)?;
        comet_shape.SetStrokeThickness(stroke)?;
        comet_shape.SetStrokeStartCap(CompositionStrokeCap::Round)?;
        comet_shape.SetStrokeEndCap(CompositionStrokeCap::Round)?;
        comet_shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(accent.mix(Color::WHITE, 0.22)))?)?;
        spinner.Shapes()?.Append(&comet_shape)?;

        visual.Children()?.InsertAtTop(&spinner)?;
        Ok(AiOrbitRing {
            visual,
            spinner,
            halo,
            track_shape,
            comet_shape,
            halo_shape,
            active: Cell::new(false),
        })
    }

    pub fn is_active(&self) -> bool {
        self.active.get()
    }

    pub fn color(&self, gfx: &Gfx, accent: Color) -> Result<()> {
        let c = &gfx.compositor;
        self.track_shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(accent.alpha(0.18)))?)?;
        self.comet_shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(accent.mix(Color::WHITE, 0.22)))?)?;
        self.halo_shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(accent.alpha(0.32)))?)
    }

    /// Start or stop the zero-CPU GPU comet orbit + breathing aura (`active = false` stops all
    /// animations immediately and fades out cleanly so idle CPU/GPU stays 0%).
    pub fn set_active(&self, active: bool) -> Result<()> {
        if self.active.replace(active) == active {
            return Ok(());
        }
        let c = self.spinner.Compositor()?;
        if !active {
            let _ = self.spinner.StopAnimation(h!("RotationAngleInDegrees"));
            let _ = self.halo.StopAnimation(h!("Scale.X"));
            let _ = self.halo.StopAnimation(h!("Scale.Y"));
            let _ = self.halo.StopAnimation(h!("Opacity"));
            fade(&self.spinner, None, 0.0, Duration::from_millis(140), Duration::ZERO)?;
            return fade(&self.halo, None, 0.0, Duration::from_millis(140), Duration::ZERO);
        }

        let linear = c.CreateLinearEasingFunction()?;
        let rot = c.CreateScalarKeyFrameAnimation()?;
        rot.InsertKeyFrame(0.0, 0.0)?;
        rot.InsertKeyFrameWithEasingFunction(1.0, 360.0, &linear)?;
        rot.SetDuration(span(Duration::from_millis(1350)))?;
        rot.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        self.spinner.StartAnimation(h!("RotationAngleInDegrees"), &rot)?;
        fade(&self.spinner, None, 1.0, Duration::from_millis(160), Duration::ZERO)?;

        let sine = c.CreateCubicBezierEasingFunction(v2(0.42, 0.0), v2(0.58, 1.0))?;
        let breathe_dur = span(Duration::from_millis(1500));
        for prop in [h!("Scale.X"), h!("Scale.Y")] {
            let sc = c.CreateScalarKeyFrameAnimation()?;
            sc.InsertKeyFrame(0.0, 0.96)?;
            sc.InsertKeyFrameWithEasingFunction(0.5, 1.12, &sine)?;
            sc.InsertKeyFrameWithEasingFunction(1.0, 0.96, &sine)?;
            sc.SetDuration(breathe_dur)?;
            sc.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            self.halo.StartAnimation(prop, &sc)?;
        }
        let op = c.CreateScalarKeyFrameAnimation()?;
        op.InsertKeyFrame(0.0, 0.25)?;
        op.InsertKeyFrameWithEasingFunction(0.5, 0.88, &sine)?;
        op.InsertKeyFrameWithEasingFunction(1.0, 0.25, &sine)?;
        op.SetDuration(breathe_dur)?;
        op.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        self.halo.StartAnimation(h!("Opacity"), &op)
    }
}

/// Zero-CPU GPU-composited 3-dot organic wave bounce indicator for actively thinking AI sessions.
/// Passing `set_active(false)` stops all repeating animations immediately (0% idle GPU/CPU).
pub struct AiThinkingDots {
    pub visual: ContainerVisual,
    dots: [ShapeVisual; 3],
    shapes: [CompositionSpriteShape; 3],
    base_y: f32,
    lift_px: f32,
    active: Cell<bool>,
}

impl AiThinkingDots {
    pub fn new(gfx: &Gfx, area: Rect, color: Color) -> Result<AiThinkingDots> {
        let c = &gfx.compositor;
        let visual = c.CreateContainerVisual()?;
        visual.SetOffset(v3(area.x, area.y))?;
        visual.SetSize(v2(area.w.max(12.0), area.h.max(6.0)))?;

        let r = (area.h * 0.20).min(area.w * 0.13).clamp(1.8, 4.0);
        let d = (r * 2.0).ceil();
        let spacing = (r * 3.1).min(area.w / 3.2);
        let start_x = area.w * 0.5 - spacing - d * 0.5;
        let base_y = area.h * 0.5 - d * 0.5;
        let lift_px = (area.h * 0.24).clamp(2.0, 5.0);

        let brush = c.CreateColorBrushWithColor(ui_color(color))?;
        let mut dots_v = Vec::with_capacity(3);
        let mut shapes_v = Vec::with_capacity(3);
        for i in 0..3 {
            let sv = c.CreateShapeVisual()?;
            sv.SetOffset(v3(start_x + i as f32 * spacing, base_y))?;
            sv.SetSize(v2(d, d))?;
            sv.SetCenterPoint(v3(d * 0.5, d * 0.5))?;
            sv.SetOpacity(0.55)?;
            let geo = c.CreateEllipseGeometry()?;
            geo.SetCenter(v2(d * 0.5, d * 0.5))?;
            geo.SetRadius(v2(r, r))?;
            let sh = c.CreateSpriteShapeWithGeometry(&geo)?;
            sh.SetFillBrush(&brush)?;
            sv.Shapes()?.Append(&sh)?;
            visual.Children()?.InsertAtTop(&sv)?;
            dots_v.push(sv);
            shapes_v.push(sh);
        }
        let dots: [ShapeVisual; 3] = dots_v.try_into().expect("3 dots");
        let shapes: [CompositionSpriteShape; 3] = shapes_v.try_into().expect("3 shapes");
        Ok(AiThinkingDots {
            visual,
            dots,
            shapes,
            base_y,
            lift_px,
            active: Cell::new(false),
        })
    }

    pub fn is_active(&self) -> bool {
        self.active.get()
    }

    pub fn color(&self, gfx: &Gfx, color: Color) -> Result<()> {
        let brush = gfx.compositor.CreateColorBrushWithColor(ui_color(color))?;
        for sh in &self.shapes {
            sh.SetFillBrush(&brush)?;
        }
        Ok(())
    }

    pub fn set_active(&self, active: bool) -> Result<()> {
        if self.active.replace(active) == active {
            return Ok(());
        }
        let c = self.visual.Compositor()?;
        if !active {
            for dot in &self.dots {
                let _ = dot.StopAnimation(h!("Offset.Y"));
                let _ = dot.StopAnimation(h!("Scale.X"));
                let _ = dot.StopAnimation(h!("Scale.Y"));
                let _ = dot.StopAnimation(h!("Opacity"));
                put(dot, h!("Offset.Y"), self.base_y)?;
                put(dot, h!("Scale.X"), 1.0)?;
                put(dot, h!("Scale.Y"), 1.0)?;
                fade(dot, None, 0.55, Duration::from_millis(120), Duration::ZERO)?;
            }
            return Ok(());
        }

        let ease = c.CreateCubicBezierEasingFunction(v2(0.42, 0.0), v2(0.58, 1.0))?;
        let dur = span(Duration::from_millis(960));
        for (i, dot) in self.dots.iter().enumerate() {
            let delay = span(Duration::from_millis(i as u64 * 150));

            let ay = c.CreateScalarKeyFrameAnimation()?;
            ay.InsertKeyFrame(0.0, self.base_y)?;
            ay.InsertKeyFrameWithEasingFunction(0.32, self.base_y - self.lift_px, &ease)?;
            ay.InsertKeyFrameWithEasingFunction(0.68, self.base_y, &ease)?;
            ay.InsertKeyFrame(1.0, self.base_y)?;
            ay.SetDuration(dur)?;
            if i > 0 {
                ay.SetDelayTime(delay)?;
            }
            ay.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            dot.StartAnimation(h!("Offset.Y"), &ay)?;

            for prop in [h!("Scale.X"), h!("Scale.Y")] {
                let sc = c.CreateScalarKeyFrameAnimation()?;
                sc.InsertKeyFrame(0.0, 0.84)?;
                sc.InsertKeyFrameWithEasingFunction(0.32, 1.18, &ease)?;
                sc.InsertKeyFrameWithEasingFunction(0.68, 0.84, &ease)?;
                sc.InsertKeyFrame(1.0, 0.84)?;
                sc.SetDuration(dur)?;
                if i > 0 {
                    sc.SetDelayTime(delay)?;
                }
                sc.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
                dot.StartAnimation(prop, &sc)?;
            }

            let op = c.CreateScalarKeyFrameAnimation()?;
            op.InsertKeyFrame(0.0, 0.44)?;
            op.InsertKeyFrameWithEasingFunction(0.32, 1.0, &ease)?;
            op.InsertKeyFrameWithEasingFunction(0.68, 0.44, &ease)?;
            op.InsertKeyFrame(1.0, 0.44)?;
            op.SetDuration(dur)?;
            if i > 0 {
                op.SetDelayTime(delay)?;
            }
            op.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            dot.StartAnimation(h!("Opacity"), &op)?;
        }
        Ok(())
    }
}

/// Calibrate raw configured magnification scale (`1.04..=1.45`) into Smooth's poised hover feel:
/// linear up to `0.12`, smoothly damped above so icons rise crisply without colliding or looking wild.
pub(crate) fn calm_mag(magnify: bool, magnify_scale: f32) -> f32 {
    if !magnify {
        return 0.0;
    }
    let raw = (magnify_scale - 1.0).max(0.0);
    if raw <= 0.12 {
        raw
    } else {
        (0.12 + (raw - 0.12) * 0.42).min(0.26)
    }
}

/// How far the pointer reaches: icons near it get a silky, hyper-responsive parabolic rise & subtle
/// neighbor wave driven entirely on Windows DirectComposition expressions. One per bar.
pub struct Lens {
    pub props: CompositionPropertySet,
    active: Cell<bool>,
}
impl Lens {
    pub fn new(gfx: &Gfx) -> Result<Lens> {
        let props = gfx.compositor.CreatePropertySet()?;
        props.InsertScalar(h!("x"), 0.0)?;
        props.InsertScalar(h!("k"), 0.0)?;
        props.InsertScalar(h!("reach"), 88.0)?;
        props.InsertScalar(h!("mag"), 0.11)?;
        props.InsertScalar(h!("lift"), 4.2)?;
        props.InsertScalar(h!("spread"), 2.4)?;
        props.InsertScalar(h!("tilt"), 0.0)?;
        props.InsertScalar(h!("dir"), -1.0)?;
        Ok(Lens { props, active: Cell::new(false) })
    }
    pub fn configure(&self, scale: f32, magnify: bool, magnify_scale: f32, wave: bool, _venom: bool, bottom: bool) -> Result<()> {
        let mag = calm_mag(magnify, magnify_scale);
        self.props.InsertScalar(h!("reach"), 88.0 * scale)?;
        self.props.InsertScalar(h!("mag"), mag)?;
        // Silky macOS-like vertical rise proportional to hover strength (~4.2 DIP at normal wave,
        // scaling gracefully up to ~5.6 DIP with higher magnification).
        let lift = if wave { (4.2 + mag * 8.0).min(6.0) * scale } else if magnify { 2.6 * scale } else { 0.0 };
        let spread = if wave { (2.4 + mag * 5.0).min(4.0) * scale } else { 0.0 };
        self.props.InsertScalar(h!("lift"), lift)?;
        self.props.InsertScalar(h!("spread"), spread)?;
        // Never tilt taskbar icons sideways — keeps Smooth icons razor-sharp and upright.
        self.props.InsertScalar(h!("tilt"), 0.0)?;
        self.props.InsertScalar(h!("dir"), if bottom { -1.0 } else { 1.0 })
    }
    /// Attach silky parabolic wave/magnification expressions to `wave`, driven by `holder`'s X position.
    /// Returns the per-icon property set, which the caller keeps alive alongside the visual.
    pub fn attach(&self, holder: &Visual, wave: &Visual, half_w: f32) -> Result<CompositionPropertySet> {
        let c = wave.Compositor()?;
        let p = c.CreatePropertySet()?;
        p.InsertScalar(h!("d"), 0.0)?;

        let d_expr = c.CreateExpressionAnimationWithExpression(h!("Clamp((h.Offset.X + hw - l.x) / l.reach, -1, 1)"))?;
        d_expr.SetReferenceParameter(h!("h"), holder)?;
        d_expr.SetReferenceParameter(h!("l"), &self.props)?;
        d_expr.SetScalarParameter(h!("hw"), half_w)?;
        p.StartAnimation(h!("d"), &d_expr)?;

        let make = |e: &HSTRING| -> Result<ExpressionAnimation> {
            let ex = c.CreateExpressionAnimationWithExpression(e)?;
            ex.SetReferenceParameter(h!("l"), &self.props)?;
            ex.SetReferenceParameter(h!("p"), &p)?;
            Ok(ex)
        };
        // Smooth C² raised-quartic bell `(1 - d²)²` (zero slope at peak and edges -> zero snap!).
        let bell = "(1 - p.d * p.d) * (1 - p.d * p.d)";
        let sc = format!("Vector3(1 + l.k * l.mag * {bell}, 1 + l.k * l.mag * {bell}, 1)");
        wave.StartAnimation(h!("Scale"), &make(&HSTRING::from(sc))?)?;
        let off = format!("Vector3(l.k * l.spread * p.d * (1 - p.d * p.d), l.dir * l.k * l.lift * {bell}, 0)");
        wave.StartAnimation(h!("Offset"), &make(&HSTRING::from(off))?)?;
        Ok(p)
    }
    /// Track pointer X along the apps island. Uses `spring` when already active, snapping
    /// immediately to the exact entry X on first hover so icons NEVER sweep in from a stale icon!
    pub fn follow(&self, x: f32, spring: Option<Spring>) -> Result<()> {
        if self.active.get() && spring.is_some() {
            go(&self.props, h!("x"), None, x, spring, Duration::ZERO)
        } else {
            put(&self.props, h!("x"), x)
        }
    }
    /// Combined single-call pointer aim: snaps X cleanly on initial entry, glides on `follow_spring`
    /// while scrubbing across icons, and smoothly raises/lowers strength `k` on `strength_spring`.
    pub fn aim(
        &self,
        x: Option<f32>,
        follow_spring: Option<Spring>,
        strength_spring: Option<Spring>,
        fallback_time: Duration,
    ) -> Result<()> {
        if let Some(px) = x {
            self.follow(px, follow_spring)?;
            self.strength(1.0, strength_spring, fallback_time)
        } else {
            self.strength(0.0, strength_spring, fallback_time)
        }
    }
    /// 1 while the pointer is over the bar, 0 otherwise.
    pub fn strength(&self, k: f32, spring: Option<Spring>, fallback_time: Duration) -> Result<()> {
        self.active.set(k > 0.5);
        if spring.is_some() {
            return go(&self.props, h!("k"), None, k, spring, Duration::ZERO);
        }
        let c = self.props.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(1.0, k)?;
        a.SetDuration(span(fallback_time.max(Duration::from_millis(1))))?;
        self.props.StartAnimation(h!("k"), &a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wave_shaping_is_musical_and_quiet_settles_to_zero() {
        assert_eq!(shape_wave_levels(&[0.0; 5]), [0.0; 5]);
        assert_eq!(shape_wave_levels(&[0.005; 5]), [0.0; 5]);
        let active = shape_wave_levels(&[0.5, 0.5, 0.5, 0.5, 0.5]);
        // Center bar leads outer bars organically, and quiet passages stay above floor.
        assert!(active[2] > active[0] && active[2] > active[4]);
        assert!(active.iter().all(|&v| (0.15..=1.0).contains(&v)));
    }

    #[test]
    fn lens_magnification_stays_poised_and_bounded() {
        assert_eq!(calm_mag(false, 1.30), 0.0);
        assert!((calm_mag(true, 1.11) - 0.11).abs() < 1e-4);
        let from_old_default = calm_mag(true, 1.18);
        assert!(from_old_default > 0.11 && from_old_default <= 0.16, "old 1.18 stays poised: {from_old_default}");
        assert!(calm_mag(true, 1.45) <= 0.26);
    }

    #[test]
    fn compositor_primitives_and_memory_release_work_end_to_end() {
        use crate::glass::{Backdrop, Glass, GlassStyle, Shape};
        use crate::painter::{Align, Bitmap, TextStyle};
        use crate::play;
        use lumo_motion::Motion;
        use lumo_shapes::color::{rgb, Palette};
        use windows::Win32::System::WinRT::*;

        let queue = DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_STA,
        };
        let _queue = unsafe { CreateDispatcherQueueController(queue) }.unwrap();
        let gfx = Gfx::new().unwrap();
        let m = Motion::default();
        let pal = Palette::new(true, rgb(0x38bdf8), 0.62);
        let style = GlassStyle::new(&gfx, Backdrop::Solid, 1.0, 1.0).unwrap();

        // Layer allocation, shrink-recreate, explicit release, and Bitmap GPU eviction.
        let layer = gfx.layer().unwrap();
        assert!(!layer.is_allocated());
        layer.paint(400.0, 400.0, 1.0, |p| {
            p.fill(p.area(), 16.0, pal.solid);
            p.level_meter(rect(16.0, 16.0, 200.0, 12.0), 26, 0.55, pal.good, pal.track);
        }).unwrap();
        assert!(layer.is_allocated() && layer.pixel_bytes() >= 400 * 400 * 4);
        // Shrinking by >4x recreates a smaller backing surface.
        layer.paint(100.0, 40.0, 1.0, |p| p.fill(p.area(), 10.0, pal.solid)).unwrap();
        assert_eq!(layer.pixel_bytes(), 100 * 40 * 4);
        layer.release();
        assert!(!layer.is_allocated() && layer.pixel_bytes() == 0);

        let bmp = Bitmap::new(4, 4, vec![255; 64]);
        assert_eq!(bmp.byte_len(), 64);
        bmp.evict_gpu();
        gfx.trim();

        // Glass: zero glossy outline in dark matte mode + morph/revive/collapse/emerge/absorb.
        let g = Glass::new(&gfx, (1920.0, 1080.0)).unwrap();
        g.style(&style, &pal).unwrap();
        g.set_anchor(0.5, 1.0).unwrap();
        let pill = Shape { rect: rect(800.0, 1020.0, 220.0, 44.0), radius: 22.0 };
        let card = Shape { rect: rect(760.0, 930.0, 360.0, 134.0), radius: 26.0 };
        let edge = Shape { rect: rect(1020.0, 1020.0, 4.0, 44.0), radius: 2.0 };
        g.morph_from(pill, card, m.panel(), m.morph_lag(), m.content_in()).unwrap();
        assert!(g.visible());
        g.morph_to(card, m.notify(), None, 0.985).unwrap();
        assert!(g.visible());
        g.collapse_to(pill, m.collapse(), m.popover()).unwrap();
        assert!(!g.visible() && g.leaving());
        // Interrupting collapse mid-flight revives smoothly.
        g.revive(m.panel(), m.content_in()).unwrap();
        assert!(g.visible() && !g.leaving());
        g.emerge_from_pill(edge, pill, m.panel(), m.content_in()).unwrap();
        assert!(g.visible());
        g.absorb_into_pill(edge, m.collapse(), m.popover()).unwrap();
        assert!(!g.visible() && g.leaving());

        // Touch produces zero blue hover glow (hidden visual).
        let touch = play::Touch::new(&gfx, (620.0, 150.0), pal.accent.alpha(0.55)).unwrap();
        assert!(!touch.visual.IsVisible().unwrap());
        touch.at(400.0, 1080.0, m.bloom()).unwrap();

        // Wave, Meter, Countdown, Marquee, Lens & play helpers all run cleanly.
        let wave = Wave::new(&gfx, rect(0.0, 0.0, 26.0, 16.0), pal.accent).unwrap();
        wave.set(&[0.2, 0.6, 0.9, 0.5, 0.3], Duration::from_millis(40)).unwrap();
        wave.set_bars(&[0.4, 0.8, 0.2], Duration::from_millis(40)).unwrap();
        wave.breathe(true).unwrap();
        wave.breathe(false).unwrap();
        wave.color_gradient(&gfx, pal.accent, pal.good).unwrap();

        let meter = Meter::new(&gfx, rect(0.0, 0.0, 200.0, 12.0), 26, pal.good, pal.track).unwrap();
        meter.set(0.65).unwrap();
        meter.set(0.0).unwrap();
        meter.color(&gfx, pal.accent, pal.track).unwrap();

        let cd = Countdown::new(&gfx, rect(0.0, 0.0, 32.0, 32.0), 2.0, Color::WHITE, pal.track).unwrap();
        cd.run(1.0, Duration::from_secs(6)).unwrap();
        cd.sweep(0.0, 0.71, m.panel(), Duration::from_millis(280)).unwrap();
        cd.hold(0.5).unwrap();
        cd.hold(0.0).unwrap();

        let _mq = Marquee::new(
            &gfx,
            rect(0.0, 0.0, 140.0, 20.0),
            1.0,
            "A remarkably long track title for testing gradient mask marquee",
            TextStyle { size: 12.5, weight: 600, align: Align::Left, color: pal.text, wrap: false },
        ).unwrap();

        let lens = Lens::new(&gfx).unwrap();
        lens.configure(1.0, true, 1.07, true, true, true).unwrap();
        let holder = gfx.compositor.CreateContainerVisual().unwrap();
        let wv = gfx.compositor.CreateContainerVisual().unwrap();
        let _p = lens.attach(&holder.cast().unwrap(), &wv.cast().unwrap(), 18.0).unwrap();
        lens.strength(1.0, m.follow(), m.popover()).unwrap();
        lens.follow(60.0, m.lens_follow()).unwrap();
        lens.aim(Some(96.0), m.lens_follow(), m.follow(), m.popover()).unwrap();
        lens.aim(None, m.lens_follow(), m.retreat(), m.popover()).unwrap();

        let hover_frame = Frame::new(&gfx, (400.0, 400.0), 0.0, pal.glow).unwrap();
        hover_frame.go(rect(8.0, 8.0, 120.0, 36.0), 12.0, m.hover_glide(), m.content_in()).unwrap();
        // Hide briefly across a gap and re-enter -> still glides smoothly via 260ms grace memory!
        hover_frame.hide(m.content_out()).unwrap();
        hover_frame.go(rect(140.0, 12.0, 36.0, 36.0), 18.0, m.hover_glide(), m.content_in()).unwrap();
        hover_frame.seed_at(rect(20.0, 60.0, 160.0, 44.0)).unwrap();
        hover_frame.go(rect(20.0, 112.0, 160.0, 44.0), 14.0, m.hover_glide(), m.content_in()).unwrap();
        hover_frame.reset();
        assert_eq!(hover_frame.at(), None);

        // Dedicated GPU sliding segmented-control TabPill (snaps on first show, spring-glides on switches, hides cleanly).
        let mut tab_pill = TabPill::new(&gfx).unwrap();
        assert!(!tab_pill.is_shown());
        let _vis: &SpriteVisual = tab_pill.visual();
        tab_pill.move_to(&gfx, rect(12.0, 10.0, 96.0, 32.0), 10.0, pal.raised, m);
        assert!(tab_pill.is_shown());
        assert_eq!(tab_pill.target(), Some((rect(12.0, 10.0, 96.0, 32.0), 10.0)));
        tab_pill.move_to(&gfx, rect(116.0, 10.0, 104.0, 32.0), 10.0, pal.raised, m);
        assert_eq!(tab_pill.target(), Some((rect(116.0, 10.0, 104.0, 32.0), 10.0)));
        tab_pill.move_to(&gfx, rect(228.0, 10.0, 98.0, 32.0), 10.0, pal.accent, Motion { reduced: true, ..Default::default() });
        tab_pill.hide();
        assert!(!tab_pill.is_shown() && tab_pill.target().is_none());

        let v1: Visual = gfx.compositor.CreateContainerVisual().unwrap().cast().unwrap();
        let v2: Visual = gfx.compositor.CreateContainerVisual().unwrap().cast().unwrap();
        play::crossfade_slide(&v1, Some(&v2), 0.0, 8.0, m.follow(), m.content_in(), m.content_out()).unwrap();
        play::swipe_deck_transition(&v1, &v2, 1, 360.0, m.page_swipe(), m.content_in()).unwrap();
        play::swipe_deck_transition(&v2, &v1, -1, 360.0, None, m.content_in()).unwrap();
        play::working_pulse(&v1, true).unwrap();
        play::working_pulse(&v1, false).unwrap();
        let vanish_d = play::card_vanish(&v1, 22, m).unwrap();
        assert!(vanish_d >= Duration::from_millis(212));
        assert!(play::card_vanish(&v2, 22, Motion { reduced: true, ..Default::default() }).unwrap().is_zero());

        // v9: Stacked notification deploy/collapse, in-place Timer preset pop, and Glass elevation + OTP pop.
        play::stack_deploy(&v1, -28.0, 2, m.stack_deploy(), m.content_in()).unwrap();
        play::stack_deploy(&v2, -28.0, 0, None, m.content_in()).unwrap();
        let col_d = play::stack_collapse(&v1, -28.0, 2, m).unwrap();
        assert!(col_d >= Duration::from_millis(197));
        assert!(play::stack_collapse(&v2, -28.0, 2, Motion { reduced: true, ..Default::default() }).unwrap().is_zero());
        play::preset_pop_in(&v1, 1, m.bounce(), m.content_in()).unwrap();
        play::preset_pop_in(&v2, 3, None, m.content_in()).unwrap();

        // v10: GPU Thanos pixel-dust disintegration sharing the departing card's own Layer surface.
        let dust_layer = gfx.layer().unwrap();
        dust_layer.paint(320.0, 84.0, 1.5, |p| {
            p.tinted_card(p.area(), 18.0, pal.card, Some(pal.accent), true);
            p.fill(rect(14.0, 18.0, 44.0, 44.0), 12.0, pal.accent);
        }).unwrap();
        assert!(dust_layer.surface().is_some());
        assert_eq!(dust_layer.pixel_size(), (480, 126));
        let (mut dust, dust_dur) = play::thanos_vanish(&gfx, dust_layer, rect(0.0, 0.0, 480.0, 126.0), 1.5, 55, 54, m).unwrap();
        assert!(dust.particle_count() >= 36 && dust.particle_count() <= 96);
        assert!(dust_dur >= Duration::from_millis(450) && dust_dur <= Duration::from_millis(800));
        dust.release();
        // Reduced motion skips particles and returns Duration::ZERO immediately.
        let dust_layer_red = gfx.layer().unwrap();
        dust_layer_red.paint(100.0, 40.0, 1.0, |p| p.fill(p.area(), 10.0, pal.card)).unwrap();
        let (dust_red, red_dur) = play::thanos_vanish(
            &gfx,
            dust_layer_red,
            rect(0.0, 0.0, 100.0, 40.0),
            1.0,
            0,
            54,
            Motion { reduced: true, ..Default::default() },
        ).unwrap();
        assert_eq!(dust_red.particle_count(), 0);
        assert!(red_dur.is_zero());

        g.set_elevation(-7.5, m.notify()).unwrap();
        assert!((g.elevation() - (-7.5)).abs() < 1e-4);
        g.hover_lift(-2.0, 1.02, m.follow()).unwrap();
        g.hover_lift(0.0, 1.0, m.follow()).unwrap();
        // Hover/unhover MUST preserve active OTP elevation!
        assert!((g.elevation() - (-7.5)).abs() < 1e-4);
        g.otp_pop(m.bounce()).unwrap();
        g.set_elevation(0.0, m.retreat()).unwrap();
        assert_eq!(g.elevation(), 0.0);

        // Zero-CPU DND MoonFill transition (outline <-> filled crescent, zero background circle).
        let moon = MoonFill::new(&gfx, 32.0, 1.5, pal.dim, pal.accent, false).unwrap();
        assert!(!moon.is_on());
        moon.set(true, 32.0, 1.5, pal.dim, pal.accent, m).unwrap();
        assert!(moon.is_on());
        moon.set(false, 32.0, 1.5, pal.dim, pal.accent, m).unwrap();
        assert!(!moon.is_on());
        moon.release();

        // Material 3 Expressive GPU wavy progress bar (determinate + indeterminate + 10% compact
        // pill rounded caps, uninterrupted forward flow, stops cleanly when paused/complete, releases tile).
        let wb = WavyBar::new(&gfx, rect(12.0, 20.0, 220.0, 14.0), 1.5, 0.55, pal.accent, pal.track).unwrap();
        assert!(!wb.is_moving() && !wb.is_indeterminate());
        wb.set(0.10, None).unwrap();
        wb.set_active(true).unwrap();
        assert!(wb.is_moving());
        wb.set(0.72, m.slider_glide()).unwrap();
        assert!((wb.value() - 0.72).abs() < 1e-4 && wb.is_moving());
        // Reaching 100% pauses wave; dropping back to 45% resumes cleanly without needing re-creation.
        wb.set(1.0, m.slider_glide()).unwrap();
        assert!(!wb.is_moving());
        wb.set(0.45, m.slider_glide()).unwrap();
        assert!(wb.is_moving());
        // True M3 Expressive indeterminate traveling wave mode (`value < 0.0` or `set_indeterminate`).
        wb.set(-1.0, None).unwrap();
        assert!(wb.is_indeterminate() && wb.is_moving());
        wb.set_indeterminate(true).unwrap();
        wb.set_rect(rect(12.0, 24.0, 260.0, 16.0), 1.5).unwrap();
        wb.set_indeterminate(false).unwrap();
        assert!(!wb.is_indeterminate() && wb.is_moving());
        wb.color(&gfx, pal.good, pal.track).unwrap();
        wb.set_active(false).unwrap();
        assert!(!wb.is_moving());
        wb.release();

        // Compact pill at 10% progress (rounded start/end caps join into a clean droplet).
        let wb_small = WavyBar::new(&gfx, rect(0.0, 0.0, 48.0, 14.0), 1.0, 0.10, pal.accent, pal.track).unwrap();
        wb_small.set_active(true).unwrap();
        wb_small.set(0.10, None).unwrap();
        wb_small.set_indeterminate(true).unwrap();
        wb_small.set_rect(rect(0.0, 0.0, 96.0, 16.0), 1.25).unwrap();
        wb_small.release();

        // Uninstall success green check celebration pop.
        play::success_check_pop(&v1, m.bounce()).unwrap();
        play::success_check_pop(&v2, None).unwrap();

        let px_wavy = gfx.offscreen(220, 20, 1.0, |p| {
            p.wavy_progress(rect(4.0, 2.0, 212.0, 16.0), 0.62, pal.accent, pal.track, 0.25);
            p.wavy_progress(rect(4.0, 2.0, 212.0, 16.0), -1.0, pal.accent, pal.track, 0.35);
        }).unwrap();
        assert!(px_wavy.as_chunks::<4>().0.iter().any(|b| b[3] > 20), "wavy_progress produced empty output");
        play::row_enter(&v1, -8.0, m.follow(), m.content_in(), Duration::ZERO).unwrap();
        play::row_pulse(&v1, m.bounce()).unwrap();
        play::row_exit(&v1, -6.0, m.retreat(), m.content_out()).unwrap();
        play::expand_chip(&v1, -14.0, m.follow(), m.content_in(), Duration::from_millis(20)).unwrap();
        play::pop_in_place(&v1, m.notify(), m.content_in(), Duration::from_millis(20)).unwrap();
        play::icon_bounce(&v1, true, m.bounce()).unwrap();
        play::icon_bounce(&v2, false, m.bounce()).unwrap();
        play::card_enter(&v1, 18.0, 0.94, m.card_enter(), m.content_in(), m.card_stagger(2)).unwrap();
        play::hover_scale(&v2, true, 1.03, m.hover_grow()).unwrap();
        play::hover_scale(&v2, false, 1.03, m.hover_grow()).unwrap();
        play::group_target_bloom(&v1, true, m.group_target()).unwrap();
        play::group_target_bloom(&v1, false, m.group_target()).unwrap();
        play::group_merge_pop(&v2, m.group_pop()).unwrap();
        play::scroll_to(&v1, -180.0, m.wheel_scroll()).unwrap();
        play::slider_to(&v2, 160.0, m.slider_glide()).unwrap();
        play::island_absorb_pulse(&v1, m.bounce()).unwrap();
        play::page_swipe_in(&v2, 1, 420.0, m.page_swipe()).unwrap();
        play::page_swipe_in(&v2, -1, 420.0, m.page_swipe()).unwrap();
        play::band_cascade(&v1, 0, 0.0, 320.0, 64.0, 1.5, false).unwrap();
        play::stop_band_cascade(&v1, 48.0).unwrap();
        play::band_cascade(&v1, 1, 64.0, 320.0, 64.0, 1.5, true).unwrap();
        let spr = SoftPulse::new(&gfx).unwrap();
        spr.trigger(&gfx, rect(10.0, 10.0, 64.0, 64.0), 16.0, 1.5, pal.accent, false).unwrap();
        spr.stop().unwrap();
        let sw = DropShockwave::new(&gfx).unwrap();
        sw.trigger(&gfx, rect(10.0, 10.0, 200.0, 120.0), 16.0, 1.5, pal.accent, false).unwrap();
        sw.stop().unwrap();
        enter_visual(&v1, Entrance::header(), 1.25, m.text_enter(), m.content_in()).unwrap();
        enter_visual(&v2, Entrance::text_line(2), 1.25, m.text_enter(), m.content_in()).unwrap();
        enter_visual(&v1, Entrance::card(1), 1.25, m.card_enter(), m.content_in()).unwrap();
        enter_visual(&v2, Entrance::tile(3), 1.25, m.card_enter(), m.content_in()).unwrap();
        enter_visual(&v1, Entrance::search_bar(), 1.25, m.text_enter(), m.content_in()).unwrap();
        enter_visual(&v2, Entrance::NONE, 1.25, m.card_enter(), m.content_in()).unwrap();

        let sb = SliderBar::new(&gfx, rect(12.0, 20.0, 220.0, 34.0), 0.45, Color::WHITE, pal.track).unwrap();
        assert!((sb.value() - 0.45).abs() < 1e-4);
        sb.set(0.82, m.slider_glide()).unwrap();
        assert!((sb.value() - 0.82).abs() < 1e-4);
        sb.set(0.0, None).unwrap();
        assert_eq!(sb.value(), 0.0);
        sb.set_rect(rect(16.0, 24.0, 240.0, 36.0)).unwrap();
        sb.color(&gfx, pal.accent, pal.track).unwrap();

        let mut drop_txt = play::ClipDrop::new(
            &gfx, (420.0, 310.0), (960.0, 1040.0), 1.5,
            pal.solid, pal.text, pal.accent, play::ClipDropKind::Text,
            m.follow(), m.clip_drop(),
        ).unwrap();
        drop_txt.release();
        let mut drop_img = play::ClipDrop::new(
            &gfx, (500.0, 320.0), (960.0, 1040.0), 1.0,
            pal.solid, pal.text, pal.accent, play::ClipDropKind::Image(&bmp),
            m.follow(), m.clip_drop(),
        ).unwrap();
        drop_img.release();
        let mut drop_sw = play::ClipDrop::new(
            &gfx, (500.0, 320.0), (960.0, 40.0), 1.0,
            pal.solid, pal.text, pal.accent, play::ClipDropKind::Swatch(pal.good),
            None, m.clip_drop(),
        ).unwrap();
        drop_sw.release();
        let rg = RingGauge::new(&gfx, rect(10.0, 12.0, 56.0, 56.0), 6.0, pal.accent, pal.track).unwrap();
        // Verify outer visual bounds include anti-clip padding so rounded stroke caps never clip.
        let rg_size = rg.visual.Size().unwrap();
        let rg_off = rg.visual.Offset().unwrap();
        assert!((rg_size.X - 60.0).abs() < 0.01 && (rg_size.Y - 60.0).abs() < 0.01);
        assert!((rg_off.X - 8.0).abs() < 0.01 && (rg_off.Y - 10.0).abs() < 0.01);
        let rg_rad = rg.arc.Radius().unwrap();
        assert!(rg_rad.X + 3.0 < rg_size.X * 0.5 && rg_rad.Y + 3.0 < rg_size.Y * 0.5);
        rg.load(0.68, m.ring_load(), m.card_stagger(1)).unwrap();
        assert!((rg.value() - 0.68).abs() < 1e-4);
        rg.update(0.74, m.follow(), m.content_in()).unwrap();
        assert!((rg.value() - 0.74).abs() < 1e-4);
        rg.set_rect(rect(4.0, 4.0, 60.0, 60.0), 7.5).unwrap();
        let rg_size2 = rg.visual.Size().unwrap();
        assert!((rg_size2.X - 64.0).abs() < 0.01 && (rg_size2.Y - 64.0).abs() < 0.01);
        rg.color(&gfx, pal.good, pal.track).unwrap();
        play::reveal_x(&v1, 120.0, true, m.follow(), m.content_in(), Duration::ZERO).unwrap();
        play::reveal_y(&v2, 48.0, false, m.retreat(), m.content_out(), Duration::ZERO).unwrap();

        // Bouncy corner-origin notification pop-in, reverse corner collapse, and mid-collapse revive.
        g.set_anchor(1.0, 1.0).unwrap();
        g.corner_pop_in(30.0, 24.0, m.notify(), m.popover()).unwrap();
        assert!(g.visible() && !g.leaving());
        g.corner_collapse_out(30.0, 24.0, m.notify_out()).unwrap();
        assert!(!g.visible() && g.leaving());
        g.revive(m.notify(), m.content_in()).unwrap();
        assert!(g.visible() && !g.leaving());
        // Compatibility aliases forward cleanly to corner pop/collapse.
        g.slide_in_bouncy(-30.0, -24.0, m.notify(), m.popover()).unwrap();
        assert!(g.visible() && !g.leaving());
        g.slide_out_bouncy(-30.0, -24.0, m.notify_out()).unwrap();
        assert!(!g.visible() && g.leaving());
        g.revive(m.notify(), m.content_in()).unwrap();
        assert!(g.visible() && !g.leaving());

        let win_r = rect(220.0, 140.0, 960.0, 620.0);
        let icon_r = rect(860.0, 1020.0, 32.0, 32.0);
        let _collapse = play::window_flight(&gfx, None, None, pal.solid, 1.0, win_r, icon_r, false, m.window_anim()).unwrap();
        let _open = play::window_flight(&gfx, None, None, pal.solid, 1.0, icon_r, win_r, true, m.window_anim()).unwrap();
        let _morph_open = play::apple_morph(&gfx, Some(&bmp), Some(&bmp), pal.solid, 1.5, icon_r, win_r, true, m.window_morph(), m.window_anim()).unwrap();
        let _morph_close = play::apple_morph(&gfx, Some(&bmp), Some(&bmp), pal.solid, 1.5, win_r, icon_r, false, m.window_morph(), m.window_anim()).unwrap();
        let mut owned_morph = play::WindowMorph::new(&gfx, Some(&bmp), Some(&bmp), pal.solid, 1.5, icon_r, win_r, true, m.window_morph(), m.window_anim()).unwrap();
        owned_morph.release();

        // RGBA -> premultiplied BGRA bitmap + dominant_color + tinted_card + aspect-fit rounded image + toggle_switch.
        let rgba_bmp = Bitmap::from_rgba(4, 2, &[235, 95, 45, 255].repeat(8));
        assert_eq!(rgba_bmp.byte_len(), 32);
        let dom_tint = rgba_bmp.dominant_color();
        assert!(dom_tint.is_some(), "warm terracotta icon must yield dominant tint");
        let px_img = gfx.offscreen(180, 64, 1.0, |p| {
            p.tinted_card(rect(2.0, 2.0, 176.0, 60.0), 16.0, pal.card, dom_tint, true);
            p.tinted_card(rect(2.0, 2.0, 176.0, 60.0), 16.0, pal.card, None, false);
            let fitted = p.image_fit_rounded(&rgba_bmp, rect(8.0, 8.0, 48.0, 40.0), 6.0, 1.0);
            assert!(fitted.w > 0.0 && fitted.h > 0.0);
            p.toggle_switch(rect(80.0, 18.0, 46.0, 26.0), true, &pal, true);
        }).unwrap();
        assert!(px_img.as_chunks::<4>().0.iter().any(|b| b[3] > 20));
        rgba_bmp.evict_gpu();

        // Crisp filled Timer play/pause symbols & Wi-Fi ripple hero badge render non-empty pixels.
        let px_play = gfx.offscreen(36, 36, 1.0, |p| {
            p.play_triangle((18.0, 18.0), 8.0, Color::WHITE);
        }).unwrap();
        assert!(px_play.as_chunks::<4>().0.iter().any(|b| b[3] > 20), "play_triangle produced empty output");
        let px_pause = gfx.offscreen(36, 36, 1.0, |p| {
            p.pause_bars((18.0, 18.0), 8.0, Color::WHITE);
        }).unwrap();
        assert!(px_pause.as_chunks::<4>().0.iter().any(|b| b[3] > 20), "pause_bars produced empty output");
        let px_wifi = gfx.offscreen(96, 96, 1.0, |p| {
            p.wifi_hero_badge((48.0, 48.0), 22.0, pal.accent, pal.on_accent, 3);
        }).unwrap();
        assert!(px_wifi.as_chunks::<4>().0.iter().any(|b| b[3] > 20), "wifi_hero_badge produced empty output");

        // Calm-bouncy menu_open and smooth reverse-morph menu_close (remembered origin + fallback anchor).
        g.menu_open(Some(pill), card, (860.0, 1020.0), 12.0, m.menu_open(), m.morph_lag(), m.menu_in()).unwrap();
        assert_eq!(g.origin(), Some(pill));
        g.menu_close((860.0, 1020.0), 12.0, m.menu_close(), m.morph_lag(), m.menu_out()).unwrap();
        assert!(!g.visible() && g.leaving());
        g.menu_open(None, card, (500.0, 400.0), 12.0, m.menu_open(), m.morph_lag(), m.menu_in()).unwrap();
        assert_eq!(g.origin(), None);
        g.menu_close((500.0, 400.0), 12.0, m.menu_close(), m.morph_lag(), m.menu_out()).unwrap();
        assert!(!g.visible() && g.leaving());

        // Gooey taskbar app group morph (elastic stretch out of icon rect + reverse pull back into icon).
        let grp_icon = rect(910.0, 1026.0, 38.0, 38.0);
        let grp_card = rect(820.0, 860.0, 220.0, 148.0);
        play::group_morph_in(&g, grp_icon, grp_card, 1.5, false).unwrap();
        assert!(g.visible() && !g.leaving());
        play::group_morph_out(&g, grp_card, grp_icon, 1.5, false).unwrap();
        assert!(!g.visible() && g.leaving());
        play::group_morph_in(&g, grp_icon, grp_card, 1.5, true).unwrap();
        assert!(g.visible());
        play::group_morph_out(&g, grp_card, grp_icon, 1.5, true).unwrap();
        assert!(!g.visible() && g.leaving());

        // Authentic multi-color vector Mail provider logos & hero stack all render non-empty crisp pixels.
        for &brand in crate::icons::MailBrand::ALL {
            let px = gfx.offscreen(48, 48, 1.0, |p| {
                crate::icons::draw_provider_badge(p, brand, rect(0.0, 0.0, 48.0, 48.0), true);
            }).unwrap();
            assert!(px.as_chunks::<4>().0.iter().any(|b| b[3] > 20), "MailBrand::{brand:?} produced empty output");
        }
        let px_hero = gfx.offscreen(160, 72, 1.0, |p| {
            crate::icons::draw_mail_hero_stack(p, (80.0, 36.0), pal.solid);
        }).unwrap();
        assert!(px_hero.as_chunks::<4>().0.iter().any(|b| b[3] > 20), "draw_mail_hero_stack produced empty output");

        // Relaxed blur ceiling stays calm across standard and HiDPI scales.
        assert!(crate::effect::relaxed_sigma(1.0) <= crate::effect::RELAXED_BLUR_MAX_SIGMA);
        assert!(crate::effect::relaxed_sigma(2.0) <= crate::effect::RELAXED_BLUR_MAX_SIGMA);
        const { assert!(crate::glass::WALLPAPER_BLUR_RADIUS <= 5) };

        // Bundled Material 3 Expressive Google Sans Flex font loads cleanly in DirectWrite and
        // measures/renders across weights 500..=800 plus CJK/Cyrillic system fallback.
        assert!(gfx.shared.has_bundled(), "bundled Google Sans Flex font collection must load");
        let (w_reg, h_reg) = gfx.shared.measure("Lumo 12:34", 18.0, 500, None);
        let (w_bold, h_bold) = gfx.shared.measure("Lumo 12:34", 18.0, 800, None);
        assert!(w_reg > 40.0 && h_reg > 14.0 && w_bold >= w_reg && h_bold > 14.0);
        let px_txt = gfx.offscreen(180, 40, 1.0, |p| {
            p.text("Lumo 日本語 Русский", rect(4.0, 4.0, 172.0, 32.0), TextStyle { size: 15.0, weight: 700, align: Align::Left, color: Color::WHITE, wrap: false });
        }).unwrap();
        assert!(px_txt.as_chunks::<4>().0.iter().any(|b| b[3] > 20), "Google Sans Flex + fallback text produced empty output");

        // Authentic multi-color vector Brand icons (AI, Vault & Mail) render crisp non-empty
        // pixels at both tiny bar-island scale (14 DIP) and full panel-card scale (32 DIP).
        assert_eq!(crate::brands::Brand::ALL.len(), 17);
        assert_eq!(crate::brands::Brand::from_name("Proton Mail"), crate::brands::Brand::ProtonMail);
        assert_eq!(crate::brands::Brand::from_name("Proton Bridge"), crate::brands::Brand::ProtonMail);
        assert_eq!(crate::brands::Brand::from_name("Proton Pass"), crate::brands::Brand::ProtonPass);
        for &brand in crate::brands::Brand::ALL {
            assert_eq!(crate::brands::Brand::from_name(brand.name()), brand);
            let _accent = crate::brands::brand_color(brand);
            for sz in [14u32, 32u32] {
                let px = gfx.offscreen(sz, sz, 1.5, |p| {
                    crate::brands::draw_brand(p, rect(0.0, 0.0, sz as f32 / 1.5, sz as f32 / 1.5), brand);
                }).unwrap();
                assert!(
                    px.as_chunks::<4>().0.iter().any(|b| b[3] > 20),
                    "Brand::{brand:?} produced empty output at {sz}px"
                );
            }
        }

        // Notification SoftPulse (both D2D phase helper & zero-CPU GPU SpriteVisual halo).
        let px_pulse = gfx.offscreen(440, 150, 1.5, |p| {
            draw_soft_pulse_ring(p, rect(36.0, 32.0, 220.0, 52.0), 18.0, 0.42, pal.accent);
        }).unwrap();
        assert!(px_pulse.as_chunks::<4>().0.iter().any(|b| b[3] > 10), "draw_soft_pulse_ring produced empty output");
        let pulse = SoftPulse::new(&gfx).unwrap();
        pulse.trigger(&gfx, rect(40.0, 40.0, 320.0, 82.0), 20.0, 1.5, pal.accent, false).unwrap();
        pulse.trigger(&gfx, rect(40.0, 40.0, 320.0, 82.0), 20.0, 1.5, pal.accent, true).unwrap();
        pulse.stop().unwrap();

        // AI working comet arc + thinking dots (both D2D phase helpers & zero-CPU GPU visuals).
        let px_ai_fx = gfx.offscreen(140, 48, 1.5, |p| {
            crate::brands::draw_ai_working_ring(p, 24.0, 16.0, 12.0, 0.32, crate::brands::brand_color(crate::brands::Brand::Claude));
            crate::brands::draw_ai_thinking_dots(p, rect(50.0, 8.0, 36.0, 16.0), 0.25, crate::brands::brand_color(crate::brands::Brand::Antigravity));
        }).unwrap();
        assert!(px_ai_fx.as_chunks::<4>().0.iter().any(|b| b[3] > 20), "AI working ring/dots produced empty output");

        let orbit = AiOrbitRing::new(&gfx, rect(8.0, 8.0, 28.0, 28.0), crate::brands::brand_color(crate::brands::Brand::Gemini)).unwrap();
        assert!(!orbit.is_active());
        orbit.set_active(true).unwrap();
        assert!(orbit.is_active());
        orbit.color(&gfx, crate::brands::brand_color(crate::brands::Brand::Claude)).unwrap();
        orbit.set_active(false).unwrap();
        assert!(!orbit.is_active());

        let dots = AiThinkingDots::new(&gfx, rect(48.0, 12.0, 32.0, 16.0), pal.accent).unwrap();
        assert!(!dots.is_active());
        dots.set_active(true).unwrap();
        assert!(dots.is_active());
        dots.color(&gfx, pal.good).unwrap();
        dots.set_active(false).unwrap();
        assert!(!dots.is_active());

        // Glowing Dot-Matrix Storage Division Bar renders crisp non-empty pixels across Dark & Light
        // and across mid-reveal (`0.65`) and full (`1.0`) sweep states.
        let segs = [
            MatrixSegment { frac: 0.22, color: lumo_shapes::color::rgb(0x3b82f6) },
            MatrixSegment { frac: 0.20, color: lumo_shapes::color::rgb(0x06b6d4) },
            MatrixSegment { frac: 0.18, color: lumo_shapes::color::rgb(0x9ca3af) },
            MatrixSegment { frac: 0.12, color: lumo_shapes::color::rgb(0x22c55e) },
            MatrixSegment { frac: 0.08, color: lumo_shapes::color::rgb(0xf97316) },
            MatrixSegment { frac: 0.06, color: lumo_shapes::color::rgb(0xef4444) },
            MatrixSegment { frac: 0.04, color: lumo_shapes::color::rgb(0xeab308) },
            MatrixSegment { frac: 0.03, color: lumo_shapes::color::rgb(0xa855f7) },
        ];
        for (dark, rev) in [(true, 0.65f32), (true, 1.0), (false, 0.65), (false, 1.0)] {
            let px_dm = gfx.offscreen(440, 68, 1.5, |p| {
                draw_storage_dot_matrix(p, rect(6.0, 6.0, 280.0, 34.0), &segs, rev, dark);
            }).unwrap();
            assert!(
                px_dm.as_chunks::<4>().0.iter().any(|b| b[3] > 20),
                "draw_storage_dot_matrix empty for dark={dark} reveal={rev}"
            );
        }

        // Optional preview PNG export when `LUMO_DOT_MATRIX_OUT` is set for visual inspection.
        if let Ok(out_path) = std::env::var("LUMO_DOT_MATRIX_OUT") {
            let scale = 1.5f32;
            let (wd, hd) = (460.0f32, 310.0f32);
            let (pw, ph) = ((wd * scale).round() as u32, (hd * scale).round() as u32);
            let bgra = gfx.offscreen(pw, ph, scale, |p| {
                let ts = |col: Color| TextStyle { size: 11.5, weight: 600, align: crate::Align::Left, color: col, wrap: false };
                // Dark half
                p.fill(rect(0.0, 0.0, wd, 155.0), 0.0, lumo_shapes::color::rgb(0x0b0d12));
                p.text("Dark — Reveal 0.65 (animated sweep + bloom)", rect(18.0, 12.0, 420.0, 16.0), ts(Color::WHITE.alpha(0.76)));
                draw_storage_dot_matrix(p, rect(18.0, 32.0, 424.0, 46.0), &segs, 0.65, true);
                p.text("Dark — Reveal 1.00 (full breakdown)", rect(18.0, 84.0, 420.0, 16.0), ts(Color::WHITE.alpha(0.76)));
                draw_storage_dot_matrix(p, rect(18.0, 102.0, 424.0, 46.0), &segs, 1.0, true);

                // Light half
                p.fill(rect(0.0, 155.0, wd, 155.0), 0.0, lumo_shapes::color::rgb(0xf2f5fa));
                p.text("Light — Reveal 0.65 (animated sweep + bloom)", rect(18.0, 166.0, 420.0, 16.0), ts(Color::BLACK.alpha(0.72)));
                draw_storage_dot_matrix(p, rect(18.0, 186.0, 424.0, 46.0), &segs, 0.65, false);
                p.text("Light — Reveal 1.00 (full breakdown)", rect(18.0, 238.0, 420.0, 16.0), ts(Color::BLACK.alpha(0.72)));
                draw_storage_dot_matrix(p, rect(18.0, 256.0, 424.0, 46.0), &segs, 1.0, false);
            }).unwrap();
            unsafe {
                use windows::Win32::Foundation::GENERIC_WRITE;
                use windows::Win32::Graphics::Imaging::*;
                use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
                let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
                let bmp = f.CreateBitmapFromMemory(pw, ph, &GUID_WICPixelFormat32bppPBGRA, pw * 4, &bgra).unwrap();
                let conv = f.CreateFormatConverter().unwrap();
                conv.Initialize(&bmp, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).unwrap();
                let s = f.CreateStream().unwrap();
                s.InitializeFromFilename(&HSTRING::from(out_path.as_str()), GENERIC_WRITE.0).unwrap();
                let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).unwrap();
                enc.Initialize(&s, WICBitmapEncoderNoCache).unwrap();
                let mut fr = None;
                enc.CreateNewFrame(&mut fr, std::ptr::null_mut()).unwrap();
                let fr = fr.unwrap();
                fr.Initialize(None).unwrap();
                fr.SetSize(pw, ph).unwrap();
                let mut fmt = GUID_WICPixelFormat32bppBGRA;
                fr.SetPixelFormat(&mut fmt).unwrap();
                let src: IWICBitmapSource = conv.cast().unwrap();
                fr.WriteSource(&src, std::ptr::null()).unwrap();
                fr.Commit().unwrap();
                enc.Commit().unwrap();
            }
        }

        // EVERY rounded Coolicons vector icon in the entire catalog renders crisp non-empty pixels.
        assert!(crate::icons::ALL_GLYPHS.len() >= 221);
        for &ch in crate::icons::ALL_GLYPHS {
            let px = gfx.offscreen(32, 32, 1.0, |p| {
                assert!(crate::icons::draw(p, ch, rect(0.0, 0.0, 32.0, 32.0), 20.0, Color::WHITE), "glyph U+{:04X}", ch as u32);
            }).unwrap();
            assert!(px.as_chunks::<4>().0.iter().any(|b| b[3] > 20), "Coolicons glyph U+{:04X} produced empty output", ch as u32);
        }
    }
}
